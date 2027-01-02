<div align="center">

[English](README.md) · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · **한국어** · [Español](README.es.md) · [Deutsch](README.de.md) · [Français](README.fr.md)

<a href="https://wnzai.github.io/magpie-rust/?lang=ko">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/brand/mark-dark.svg" />
  <img src="assets/brand/mark.svg" width="88" height="88" alt="Magpie-Rust" />
</picture>
</a>

<h1>Magpie-Rust</h1>

**코딩 에이전트를 위한 Rust 안전벨트.**

<a href="https://wnzai.github.io/magpie-rust/?lang=ko#live-demo">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/banner-dark.svg" />
  <img src="assets/banner-light.svg" width="100%" alt="Magpie-Rust · 코딩 에이전트를 위한 Rust 안전벨트. 429 → 200 · MCP" />
</picture>
</a>

### **새벽 2시, Claude Code는 `429`로 멈추고 다른 에이전트는 계속 재시도합니다.**

구독을 우선하고 예비 API 키를 지정하세요. 한도에 도달하면 모델을 전환하고 작업별 요청 수를 제한하며 휴대폰으로 새 요청을 멈출 수 있습니다.

**CLI** `7.78 MiB` · **대기 메모리**&nbsp;`5.4 MiB` · **JSON**&nbsp;`+62 µs p50`

<p><sub>로컬 측정 · macOS arm64 · <a href="docs/benchmarks.json">v0.14.11 ↗</a></sub></p>

[![Stars](https://img.shields.io/github/stars/wnzai/magpie-rust?style=flat-square&labelColor=24292f&color=2563eb)](https://github.com/wnzai/magpie-rust) [![Release](https://img.shields.io/github/v/release/wnzai/magpie-rust?style=flat-square&labelColor=24292f&color=2563eb)](https://github.com/wnzai/magpie-rust/releases/latest) [![CI](https://img.shields.io/github/actions/workflow/status/wnzai/magpie-rust/ci.yml?style=flat-square&labelColor=24292f&color=16825d)](https://github.com/wnzai/magpie-rust/actions/workflows/ci.yml) [![Downloads](https://img.shields.io/github/downloads/wnzai/magpie-rust/total?style=flat-square&labelColor=24292f&color=485567)](https://github.com/wnzai/magpie-rust/releases) [![License MIT](https://img.shields.io/badge/license-MIT-0B0B0E?style=flat-square&labelColor=24292f)](LICENSE)

**[▶ 429 시뮬레이션](https://wnzai.github.io/magpie-rust/?lang=ko#live-demo)** · **[🌐 웹사이트](https://wnzai.github.io/magpie-rust/?lang=ko)** · **[macOS](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-macos-arm64.dmg)** · **[Windows](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-windows-x64.msi)** · **[Linux](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-linux-x64.AppImage)** · **[Android](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-android-v0.14.22-vc69-release.apk)**

**[Calc로 MCP 체험하기](docs/calc-quickstart.md) · [첫 실행 및 보안 경고](docs/first-run.md)**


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

<a href="https://wnzai.github.io/magpie-rust/?lang=ko#live-demo">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/demo-dark.gif" />
  <img src="docs/screenshots/demo-light.gif" width="900" alt="Magpie-Rust 인터랙티브 무대(시뮬레이션): 에이전트 provider/model 연결, 429 페일오버, 프로파일 전환, 할당량 막대, 루프 차단, 휴대폰 PAUSE 버튼." />
</picture>
</a>


<p>웹사이트 무대의 시뮬레이션 데모(로컬 연결·유료 호출 없음) — <a href="https://wnzai.github.io/magpie-rust/?lang=ko#live-demo">브라우저에서 직접 체험하기 ↗</a></p>

<p>Magpie-Rust는 독립적인 Rust 프로젝트입니다. <a href="https://github.com/yetone/magpie">yetone/magpie</a>의 공식 프로젝트가 아니며 제휴나 승인을 받은 바 없습니다.</p>

</div>

### 왜 Magpie-Rust인가요

Claude Code, Codex, OpenCode 및 Gemini CLI에서 API 키, 로컬 모델 또는 지원되는 OAuth 계정을 사용하세요.

| 사용 상황 | 🦀 **Magpie-Rust** | 사용해 보기 |
| :--- | :--- | :--- |
| **공급자 하나만 편집** | 다른 공급자 설정을 그대로 두고 한 곳만 수정합니다. | [`provider update`](docs/provider-edit.md) |
| **기존 플러그인** | 소스와 해시를 확인하고 검토한 버전만 승인합니다. | [`plugin host inspect`](docs/plugin-host.md) |
| **MCP 클라이언트 6종** | 연결 전에 프로젝트 변경 사항을 미리 봅니다. | [`mcp-client preview`](docs/mcp-client.md) |
| **구독 요청 제한** | 지원되는 구독 계정을 우선으로 설정하고 API 키를 예비로 지정하세요. 유료 서비스로 전환하면 요금이 발생할 수 있습니다. | [429 → 200](https://wnzai.github.io/magpie-rust/?lang=ko#live-demo) |
| **에이전트가 같은 작업을 반복할 때** | 중복 요청을 차단합니다. `X-Magpie-Task-Id`를 사용하면 작업별 요청 횟수와 입력 바이트를 제한할 수 있습니다. | [X-Magpie-Task-Id](docs/architecture.md) |
| **휴대폰으로 일시 중지** | 같은 LAN에 연결된 페어링된 휴대폰으로 새 요청을 중지합니다. 진행 중인 요청은 완료될 수 있습니다. | [Android](mobile/android/SIGNING.md) |

그룹의 첫 서버가 HTTP 429를 반환하면 예비 서버를 시도할 수 있습니다. 기본 설정에서는 503을 반환한 POST를 다른 제공자에게 재전송하지 않습니다.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/showcase-dark.svg" />
  <img src="assets/showcase-light.svg" alt="에이전트 → 127.0.0.1:8787의 magpie-rust → 429 자동 전환, OpenAI ↔ Anthropic 브리지, 휴대폰 긴급 정지가 있는 프로바이더 풀." width="960" />
</picture>

## MCP 및 로컬 플러그인 · v0.14.11

Bun 없이 여섯 가지 클라이언트를 MCP에 연결합니다. 검토한 도구, Chat 공급자 또는 미들웨어를 실행할 때만 Bun을 별도로 설치하세요.

**[→ Claude Code 또는 OpenWork에서 Calc 사용하기](docs/calc-quickstart.md)**

[MCP](docs/mcp.md) · [OpenWork](docs/mcp-client.md) · [Hub](docs/mcp-hub.md) · [Bun](docs/plugin-host.md) · [Desktop](docs/desktop-extensions.md)

<details>
<summary><strong>OpenWork 및 Calc 설정 예시</strong></summary>

- **Rust/Tauri 네이티브 MCP 및 클라이언트 연결(Bun/Node 불필요):** 빈 레지스트리로 시작하는 stdio 라우터(`mcp serve`), 선택형 루프백 HTTP 세션(`mcp hub`), `--on-demand` 검색, 읽기 전용 `mcp doctor --probe`, `mcp pin` 변조 차단, OpenWork 포함 6개 클라이언트용 충돌 방지 `mcp-client` 연결(자동 승인 플래그 없음), 오프라인 데스크톱 **Extensions** 탭.
  ```sh
  magpie-rust mcp add local --client openwork -- /abs/path/to/server --stdio
  magpie-rust mcp doctor --probe local --json
  magpie-rust mcp-client preview openwork --project /abs/path/to/workspace
  ```
  [MCP 라우터](docs/mcp.md) · [Hub](docs/mcp-hub.md) · [온디맨드 도구](docs/mcp-on-demand.md) · [클라이언트 연결 및 OpenWork](docs/mcp-client.md) · [데스크톱 Extensions](docs/desktop-extensions.md)
- **선택형 로컬 Bun 호스트(`plugin host`, 기본 비활성):** 별도 설치된 Bun 필요(사용자 OS 권한으로 실행, 샌드박스 아님). SHA-256 검토·승인(`inspect` → `trust` → `enable`) 및 Magpie-Rust 업데이트 없는 독립 버전 전환·복원(`unpack`/`update`/`rollback`)을 지원하며 OpenCode 도구 플러그인(`plugin host mcp`), API 키 또는 지원되는 OAuth를 사용하는 Chat/Responses/SSE 제공자(`plugin host serve`), 오프라인 `cases.json` 검사(`check-middleware`), 포그라운드 `POST /v1/chat/completions` 미들웨어(`serve --middleware`)를 다룹니다.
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
  [로컬 Bun 플러그인/미들웨어](docs/plugin-host.md) · [제공자 호스트](docs/plugin-provider-host.md) · [워커 재사용](docs/plugin-reuse-experiment.md)
- **원본 Magpie 루프백 브리지:** 지원되지 않는 로그인 방식, 관리형 계정/자동 업데이트, 전체 `moejs`/`magpie.hooks`, GUI 페이지, Library 동기화가 필요할 때만 유지하세요. [플러그인 브리지](docs/plugin-bridge.md)

</details>

업그레이드·원장 점검·다운그레이드 절차는 [v0.14.22 릴리스 노트](docs/releases/v0.14.22.md)를 참고하세요.

업그레이드 후 이전 게이트웨이가 실행 중이면 status, doctor, up이 버전 불일치를 알립니다. `magpie-rust down && magpie-rust up`으로 재시작하세요. Homebrew 7에서는 설치 전에 `brew trust wnzai/tap`을 실행하세요.

### 어떤 기능을 이전할 수 있나요?

Magpie-Rust v0.14.11과 yetone/magpie v0.1.7847을 비교합니다. 순수 Rust MCP 라우터/Hub, OpenWork 지원 `mcp-client` 연결, 데스크톱 확장 UI 및 선택형 로컬 Bun 도구/Chat 제공자/Chat 미들웨어 호스트를 사용할 수 있으며, 지원되지 않는 로그인 방식, 전체 JS/`magpie.hooks`, GUI 페이지, Library 동기화 및 의도 기반 라우팅에는 Magpie를 유지하세요.

Magpie-Rust v0.14.11 · yetone/magpie v0.1.7847 · [비교 자료](https://github.com/yetone/magpie/blob/v0.1.7847/docs/reference.md) · [테스트 근거](docs/migration.md)

| 기능 | 지원 범위 | 이전 방법 |
| --- | --- | --- |
| API 키와 모델 | 지원 | 지원하는 Anthropic Messages, OpenAI Chat 및 Responses 제공자, 키 풀, 모델 목록과 quotaGroups를 가져올 수 있습니다. 건너뛴 항목을 확인하세요. 데스크톱 앱이나 `provider update`로 제공자 하나를 편집합니다. [↗](docs/provider-edit.md) |
| 클라이언트 설정 | 부분 지원 | HTTP 게이트웨이는 위 4개 CLI 어댑터를 지원합니다. `mcp-client`는 OpenWork 포함 6개 클라이언트(`openwork`, `opencode`, `claude`, `codex`, `gemini`, `cursor`)의 MCP 설정을 충돌 방지·자동 승인 없이 연결합니다. Pi 등은 Magpie를 유지하세요. [↗](docs/mcp-client.md) |
| 그룹 라우팅 | 부분 지원 | 단일 단계 그룹을 다시 만드세요. order는 failover로, rotate는 round-robin으로 바꾸고 usage와 `pace` 설정을 확인하세요. `smart`, 중첩 그룹, 의도 분류는 지원하지 않습니다. |
| OAuth와 구독 | 부분 지원 | Codex, Claude, Gemini 자격 증명을 가져올 수 있습니다. 모델과 프로토콜을 확인하세요. Copilot에는 Magpie를 사용하세요. |
| 제공자 플러그인 | 부분 지원 | 로컬 Bun 호스트는 API 키를 지원합니다. 호환 플러그인은 먼저 `plugin host login`으로 로그인한 다음 `plugin host serve --oauth`로 저장된 세션을 불러와 서비스를 시작합니다. v0.14.13 macOS arm64에서 별도로 모의 인증을 검증한 원본 패키지: `doubao-work`, `kimi-work`, `workbuddy`. [↗](docs/plugin-provider-host.md) · [↗](docs/plugin-bridge.md) |
| 게이트웨이 미들웨어 | 부분 지원 | 네이티브 `block-patterns`, 오프라인 `cases.json` 검사(`check-middleware`), 선택형 포그라운드 Bun `serve --middleware`(직접 루프백 `POST /v1/chat/completions` 일반 텍스트 `request`/`response`/`both`/`event` 한정). 전체 `moejs`/도구 인자 재작성, 기타 프로토콜, `magpie.hooks`에는 원본 Magpie가 필요합니다. [↗](docs/block-patterns.md) · [↗](docs/plugin-host.md#gateway-middleware) |
| 플러그인 도구와 확장 | 부분 지원 | 선택형 로컬 Bun `plugin host mcp`로 검토된 OpenCode 도구 플러그인을 MCP stdio로 실행하며 SHA-256 승인 및 독립 `unpack`/`update`/`rollback`을 지원합니다. `skills:read`는 `plugin host skills --help`로 명시적으로 승인할 수 있습니다. 기본 제공 Agent 어댑터와 오프라인 페이지는 패키지와 플랫폼에 따라 달라집니다. 공유 JS 세션과 런타임 확장은 없습니다. 먼저 `magpie-rust plugin check --help` (main)를 확인하고, 발견 결과만으로 실행 가능하다고 판단하지 마세요. [↗](docs/plugin-host.md) |
| 클라이언트 플러그인 | 미지원 | Library에서 Claude 플러그인이나 Pi 패키지를 동기화할 수 없습니다. 클라이언트 확장을 따로 관리하세요. |
| MCP와 라이브러리 | 부분 지원 | 네이티브 Rust `mcp serve` stdio 라우터, 선택형 루프백 `mcp hub`, `--on-demand`, `mcp doctor --probe`, `mcp pin`, 6개 클라이언트 `mcp-client`(OpenWork 포함), 데스크톱 Extensions 탭을 제공합니다. MCP OAuth, SSE 전송, 원격/LAN MCP 공유, Library/스킬 동기화는 제외됩니다. [↗](docs/mcp.md) · [↗](docs/mcp-hub.md) · [↗](docs/mcp-on-demand.md) |
| 공유와 동기화 | 부분 지원 | LAN 호출자 키에 일일 토큰과 월간 USD 한도를 설정할 수 있습니다(`mcp hub`는 루프백 전용). 원격 설정과 WebDAV 또는 S3 동기화에는 Magpie를 유지하세요. |

### 클라이언트 하나로 시작

Claude Code를 닫고 가져오기를 미리 본 뒤 경고를 확인하세요. 기존 설정을 백업하고 지원되는 제공자를 가져와 실제 모델 ID로 그룹을 만드세요. 지원되는 로그인 정보도 복사될 수 있습니다. 제외하려면 `--no-logins`를 사용하세요.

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

연결을 해제하면 백업한 클라이언트 설정을 복원합니다. 이후 편집한 내용은 먼저 병합하세요. 가져온 설정은 남습니다.

```sh
magpie-rust disconnect claude
```

이번에 시작한 게이트웨이를 다른 클라이언트가 쓰지 않을 때만 `magpie-rust down`을 실행하세요.

> 로그인한 CLI의 OAuth 자격 증명은 `magpie-rust auth import codex`로 가져옵니다(`claude`, `gemini`도 지원). 토큰은 `~/.config/magpie-rust/magpie.json`(Unix 권한 0600)에 저장됩니다. `magpie-rust auth status`로 상태를 확인하고 계정에서 사용 가능한 모델을 선택하세요. 예시 `magpie-rust codex codex-oauth/gpt-5.6-luna`.

<details>
<summary><strong>시뮬레이터 또는 로컬 테스트로 확인</strong></summary>

### 요청 하나 보내기 · 실제 게이트웨이와 로컬 모의 서버

테스트에서 POST /v1/messages의 모델 group/safe-g는 p1/m1로 전달됩니다. 429이면 p2/m2가 200과 x-magpie-provider: p2를 반환합니다. 503이면 클라이언트가 503을 받고 예비 서버는 요청을 받지 않습니다. 유료 서버로 전환하면 비용이 발생할 수 있습니다.

```sh
cargo test --locked --test magpie_pool group_5xx_failover_requires_idempotency_or_explicit_opt_in
```

</details>

<details>
<summary><strong>다른 설치 방법과 공급자 세 곳 설정 예시</strong></summary>

### 한 줄로 설치

Windows x64에서는 CLI ZIP 또는 데스크톱 MSI를 내려받고 설치 전에 체크섬을 확인하세요.

```sh
curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.22/scripts/install.sh | sh -s -- v0.14.22
```

```sh
# 계정 추가(키는 환경 변수에만)
magpie-rust provider add anthropic --api-key-env ANTHROPIC_API_KEY
magpie-rust provider add openai --api-key-env OPENAI_API_KEY
magpie-rust provider add deepseek --api-key-env DEEPSEEK_API_KEY
# 요금제를 묶는 페일오버 그룹
magpie-rust group add opus-pool models=anthropic/claude-opus-5-5,openai/gpt-5.5,deepseek/deepseek-v4 routing=failover
# 에이전트 연결 후 장면 저장
magpie-rust claude group/opus-pool
magpie-rust codex deepseek/deepseek-v4
magpie-rust save work && magpie-rust use work
# 시작, 진단, 사용량 원장 확인
magpie-rust up && magpie-rust doctor && magpie-rust quota
```

macOS arm64 / x86_64 · Linux x86_64. 스크립트가 `.sha256`을 검증한 뒤 `magpie-rust`를 `~/.local/bin`에 설치합니다(`PATH`에 없으면 `export PATH="$HOME/.local/bin:$PATH"` 실행). Windows는 Releases에서 `.zip`을 받으세요.

</details>

[릴리스 노트](https://github.com/wnzai/magpie-rust/releases/tag/v0.14.22) · [열린 이슈](https://github.com/wnzai/magpie-rust/issues) · [열린 PR](https://github.com/wnzai/magpie-rust/pulls) · [기여하기](CONTRIBUTING.md) · **[⭐ Star](https://github.com/wnzai/magpie-rust)**

### 🤖 AI 에이전트에게 맡기기

> github.com/wnzai/magpie-rust에서 `brew trust wnzai/tap && brew install wnzai/tap/magpie-rust` 또는 체크섬 검증 스크립트로 magpie-rust를 설치해 줘. `magpie-rust provider add`로 프로바이더를 추가하고 페일오버 그룹을 만든 뒤 `magpie-rust claude group/<name>`으로 에이전트를 연결해. `magpie-rust up`과 `magpie-rust doctor`를 실행하고, 유료 요청 없이 `magpie-rust quota`를 보여 줘.

### 다운로드 (v0.14.22)

| macOS | Windows | Linux | Android 차단기 |
| :---: | :---: | :---: | :---: |
| [`.dmg` arm64](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-macos-arm64.dmg) | [`.msi`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-windows-x64.msi) · [`.exe`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-windows-x64.exe) | [`.AppImage`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-linux-x64.AppImage) · [`.deb`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-desktop-linux-x64.deb) | [`.apk`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-android-v0.14.22-vc69-release.apk) · [`.sha256`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-android-v0.14.22-vc69-release.apk.sha256) |
| [CLI `.tar.gz`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-macos-arm64.tar.gz) · [CLI x86_64](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-macos-x86_64.tar.gz) | [CLI `.zip`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-windows-x86_64.zip) | [CLI `.tar.gz`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-linux-x86_64.tar.gz) · [CLI ARM64](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/magpie-rust-linux-arm64.tar.gz) | [`SHA256SUMS.txt`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.22/SHA256SUMS.txt) |

> [!IMPORTANT]
> **macOS 데스크톱** · macOS에서는 먼저 DMG의 SHA-256을 같은 릴리스의 `SHA256SUMS.txt`와 대조하세요. DMG는 미서명입니다. 마운트한 뒤 내부 `.app`에 `codesign --verify --deep --strict`를 실행하세요. `.app`과 실행 파일 두 개에는 ad-hoc 서명만 있으며 Apple Developer ID 서명과 Apple 공증은 없습니다. 이 서명은 개발자 신원을 증명하지 못하며 Gatekeeper의 실행 허용을 보장하지 않습니다.
>
> 스크립트는 마운트 전에 DMG를 `SHA256SUMS.txt`와 대조하고 기존 설정을 유지합니다. [macOS 검증 절차](docs/deployment.md#macos-desktop-dmg)를 참조하세요.
> ```sh
> curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.22/scripts/install.sh | sh -s -- --desktop v0.14.22
> ```

> [!TIP]
> **업데이트 확인**　CLI에서는 `magpie-rust update`를 실행하세요. 데스크톱에서는 **설정 → 업데이트**, Android에서는 **Check for updates**를 선택하세요. 자동 확인은 `magpie-rust update --auto off`, `MAGPIE_RUST_NO_UPDATE_CHECK=1` 또는 앱 설정에서 끌 수 있습니다.

> [!NOTE]
> **안내:** 웹사이트 대화형 데모, GIF, 스크린샷은 시뮬레이션 또는 모의 데이터를 사용하며 사용자 컴퓨터에 접속하거나 유료 API 요청을 보내지 않습니다. 실제 게이트웨이와 로컬 모의 서버 검증은 [로컬 검증](docs/migration.md#try-it-locally)을 참고하세요.

## 클라이언트 연결과 설정 복원

게이트웨이는 설정한 모델 목록을 제공하고 그룹 이름을 선택한 제공자의 모델로 바꿀 수 있습니다.

데스크톱과 CLI가 같은 연결 설정을 사용합니다. 클라이언트를 닫고 연결하면 각 파일에 .magpie-rust.bak 백업과 .magpie-rust.json 표시를 만듭니다. 해제 시 원본을 복원하거나 새 파일을 삭제합니다. 추가 변경은 직접 병합하세요. doctor로 포트, TCP 지연 시간과 연결 설정을 확인합니다. --home DIR로 격리할 수 있습니다.

```sh
magpie-rust init --upstream http://127.0.0.1:8080
magpie-rust connect all
magpie-rust doctor
magpie-rust serve --anthropic-upstream http://127.0.0.1:8081 --openai-upstream http://127.0.0.1:8082 --fallback http://127.0.0.1:8083,http://127.0.0.1:8084
```

`magpie-rust connect <claude|codex|opencode|all>` · `magpie-rust disconnect <claude|codex|opencode|all>` · `magpie-rust doctor --home DIR`

| CLI | 환경 변수 | API |
| --- | --- | --- |
| `--anthropic-upstream` | `MAGPIE_RUST_ANTHROPIC_UPSTREAM` | /v1/messages |
| `--openai-upstream` | `MAGPIE_RUST_OPENAI_UPSTREAM` | /v1/responses · /v1/responses/* · /v1/chat/completions · /v1/models |
| `--fallback` | `MAGPIE_RUST_FALLBACK_UPSTREAMS` | URL,URL |
| `--anthropic-api-key` | `MAGPIE_RUST_ANTHROPIC_API_KEY` | Anthropic 전달 전용 독립 키 (CLI/환경 변수만 허용, `magpie-rust.env` 미저장) |
| `--openai-api-key` | `MAGPIE_RUST_OPENAI_API_KEY` | OpenAI 전달 전용 독립 키 (CLI/환경 변수만 허용, `magpie-rust.env` 미저장) |
| `--shared-idempotency` | `MAGPIE_RUST_SHARED_IDEMPOTENCY` | 비어 있지 않은 `Idempotency-Key`가 있는 POST의 안전한 장애 조치 허용 |

연결 실패, 429 또는 명시적 할당량 소진(402/422) 시 전환할 수 있습니다. POST의 5xx나 시간 초과로 결과를 알 수 없으면 --shared-idempotency와 공유 Idempotency-Key를 사용하거나 --failover-on-5xx를 명시하세요. 재전송은 비용을 발생시킬 수 있습니다.

`GET /api/status` → `upstreams`, `current_upstream`, `failover_count`, `failovers` · [CLI / Desktop](docs/architecture.md)


- **사용 한도** — 요청별 본문 크기와 X-Magpie-Task-Id별 총 바이트 및 요청 수를 제한합니다. HTTP 400(Messages, Chat Completions, Responses POST 본문이 너무 크면 413)의 error.message에 조정할 옵션을 표시하고 reason, estimate, limit을 반환합니다.
- **중복 차단** — 일정 시간 안에 메서드, 경로, 쿼리, 인증 정보, 작업, 본문이 같은 요청이 한도를 넘으면 전달 전에 차단합니다(duplicate_request).
- **JSON / SSE** — JSON과 SSE의 바이트 순서를 유지합니다. 도구 호출 증분 없이 tool_calls로 끝나거나 업스트림 연결이 끊기면 스트림을 오류로 종료합니다. 스트리밍 시작 후에는 재시도하지 않습니다.

> 한도는 요청 수와 본문 바이트로 계산합니다. 출력 바이트와 보고된 토큰은 통계에만 사용합니다. 추정치는 청구액이나 절감액을 뜻하지 않습니다. 재시작하면 초기화됩니다. 작업과 활성 해시를 각각 최대 4096개 보관합니다. 자체 인증이나 부하 분산은 없습니다.



<a id="start"></a>

## 빠른 시작

### 1. 설치

Linux x86_64 · macOS arm64 — 최신 릴리스를 .sha256으로 검증하고 ~/.local/bin에 설치합니다.

```sh
curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.22/scripts/install.sh | sh -s -- v0.14.22
magpie-rust --version
```

필요하면 출력된 `export PATH=...`로 `~/.local/bin`을 추가하세요. 버전 고정 예시 `... | sh -s -- v0.14.22`

Windows x86_64 — ZIP과 .sha256을 내려받아 Get-FileHash로 검증하세요. [배포 안내](docs/deployment.md#install-a-github-release)

안정 버전 Rust와 Cargo로 소스 빌드 — `cargo install --locked --git https://github.com/wnzai/magpie-rust`

### 2. 설정 및 시작

```sh
magpie-rust init --upstream https://api.anthropic.com   # or https://api.openai.com, or http://127.0.0.1:8080
magpie-rust serve
```

`magpie-rust init`은 `~/.config/magpie-rust/magpie-rust.env`와 같은 디렉터리에 Codex 프로필과 OpenCode 설정도 만들고 다음 단계를 안내합니다. 클라이언트가 `/v1/...`을 보내므로 기본 URL 끝에 `/v1`을 붙이지 마세요. `magpie-rust serve`는 요청마다 stderr에 JSON 한 줄을 기록합니다.

`http://127.0.0.1:8787` · `curl http://127.0.0.1:8787/healthz` — GET /healthz의 200 ok는 게이트웨이 실행 상태만 나타냅니다. 업스트림과 인증 정보는 검사하지 않습니다.

게이트웨이는 설정한 모델 목록을 제공하고 그룹 이름을 선택한 제공자의 모델로 바꿀 수 있습니다.



### 3. 클라이언트 연결

신뢰하는 서버만 지정하세요. 시도하는 각 서버에 원래 본문과 Authorization 또는 x-api-key가 전달됩니다. 원격 측정은 없습니다.

**Claude Code** (Anthropic Messages API, `x-api-key`)

```sh
export ANTHROPIC_BASE_URL=http://127.0.0.1:8787
export ANTHROPIC_API_KEY=sk-ant-...        # sent as x-api-key
claude
```

**Codex** (OpenAI Responses API, `Authorization: Bearer`)

생성한 프로필을 Codex 설정 디렉터리로 복사하세요.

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

또는 아래 `provider.magpie-rust`을 프로젝트의 `opencode.json`에 병합하세요.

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

Codex와 OpenCode에는 `magpie-rust init --model <name>`으로 업스트림이 지원하는 모델을 지정하세요. 다음 버전에서 로컬 모의 서버로 도구 호출을 포함한 스트리밍을 검증했습니다.

2026-12-22 · Claude Code 2.1.332 · codex-cli 0.179.0 · opencode 1.19.6 · [`tests/clients.rs`](tests/clients.rs)

### 작업별 한도

`X-Magpie-Task-Id` · 1–64 · `A-Za-z0-9._-` — ID와 인증 정보로 작업을 구분합니다. ID가 없어도 본문 크기 제한과 중복 검사는 적용됩니다. 헤더는 한 번만 보내세요.

| CLI | X-Magpie-Task-Id |
| --- | --- |
| Claude Code | `export ANTHROPIC_CUSTOM_HEADERS='X-Magpie-Task-Id: refactor-42'` |
| Codex | `[model_providers.magpie-rust]`: `http_headers = { "X-Magpie-Task-Id" = "refactor-42" }` |
| OpenCode | `provider.magpie-rust.options`: `"headers": { "X-Magpie-Task-Id": "refactor-42" }` |

### Docker

Compose는 호스트 루프백(127.0.0.1:8787)에만 포트를 엽니다. 컨테이너에서 연결 가능한 업스트림을 지정하세요. 외부 공개 전에는 인증과 TLS를 추가하세요.

```sh
git clone https://github.com/wnzai/magpie-rust.git && cd magpie-rust
MAGPIE_RUST_UPSTREAM=https://api.anthropic.com docker compose up --build
curl --fail http://127.0.0.1:8787/healthz
```

[배포 안내](docs/deployment.md) · [지원 플랫폼](docs/support-matrix.md) · [아키텍처](docs/architecture.md)

## 확장 기능, MCP 및 선택형 로컬 Bun 호스트

Magpie-Rust는 세 가지 실행 계층을 명확히 분리하며 모두 필요 시에만 켭니다.

- **Rust/Tauri 네이티브 계층(기본, Bun/Node 불필요):** HTTP 게이트웨이, 네이티브 [`block-patterns`](docs/block-patterns.md), 내장 [`mcp serve`](docs/mcp.md) stdio 라우터(빈 레지스트리로 시작, 클라이언트별 `--allow`/`--limit`, 읽기 전용 `mcp doctor --probe`, `mcp pin` 변조 차단), 선택형 루프백 [`mcp hub`](docs/mcp-hub.md)(클라이언트별 토큰 파일, `--idle` 회수, 명시적 `--share-stateless`), 선택형 [`--on-demand`](docs/mcp-on-demand.md) 검색(`find_tools` + `tools/list` 갱신), 6개 클라이언트용 [`mcp-client`](docs/mcp-client.md), 데스크톱 **Extensions** 탭([`desktop-extensions.md`](docs/desktop-extensions.md)).
- **선택형 로컬 Bun 호스트(`plugin host`, 기본 비활성):** 별도 설치된 Bun 사용(OS 사용자 권한으로 실행, 샌드박스 아님, 자동 다운로드·온라인 마켓 없음). `inspect` → `trust --sha256`(비활성 등록) → 명시적 `enable`이 필요하며, Magpie-Rust를 업데이트하지 않고도 `unpack`/`update`/`rollback --accept`로 독립 버전 전환·복원이 가능합니다. 검토된 OpenCode 도구 플러그인(`plugin host mcp`, 선택형 무상태 `--reuse-idle-ms`), API 키 또는 지원되는 OAuth를 사용하는 Chat/Responses/SSE 제공자(`plugin host serve`), 오프라인 `cases.json` 검사(`check-middleware`), 포그라운드 `POST /v1/chat/completions` 미들웨어(`serve --middleware`)를 지원합니다.
- **원본 Magpie 루프백 브리지(`plugin discover`/`add`):** 지원되지 않는 로그인 방식, 관리형 계정/자동 업데이트, 전체 `moejs`/`magpie.hooks`, GUI 페이지, Library 동기화가 필요할 때만 병행하세요([`plugin-bridge.md`](docs/plugin-bridge.md)).
- **승인 경계 및 OpenWork:** `mcp-client`는 자동 승인 플래그를 기록하지 않습니다(Claude `.mcp.json`은 승인 대기, Codex는 신뢰 프로젝트 필요, Gemini는 `trust` 생략, 선택형 `mcp-client deskdive-guide`도 DeskDive 로컬 HUD `Confirm` 유지). OpenWork는 `--project <WORKSPACE>` 평면 `mcp` 형식만 지원하며 `runtime.sqlite`를 수정하지 않고 UTF-8 BOM 및 혼합 형식을 거부합니다(수정 후 OpenWork에서 **Reload engine** 실행).

[MCP 라우터](docs/mcp.md) · [클라이언트 연결 및 OpenWork](docs/mcp-client.md) · [루프백 MCP Hub](docs/mcp-hub.md) · [온디맨드 도구](docs/mcp-on-demand.md) · [로컬 Bun 플러그인/미들웨어](docs/plugin-host.md) · [Bun 제공자 호스트](docs/plugin-provider-host.md) · [워커 재사용](docs/plugin-reuse-experiment.md) · [원본 Magpie 브리지](docs/plugin-bridge.md) · [데스크톱 Extensions UI](docs/desktop-extensions.md)

<a id="desktop"></a>

## Magpie-Rust Desktop

[`app/`](app/) — Tauri 2에서 같은 magpie-rust 실행 파일을 시작하거나 중지하고 magpie-rust init과 같은 설정을 저장합니다. 연결 명령을 복사하고 한도와 중복 감지 기간을 조정할 수 있습니다. 새로 추가된 **Extensions** 탭([`desktop-extensions.md`](docs/desktop-extensions.md))은 업스트림 설정 전에도 오프라인으로 열리며 6개 클라이언트별 MCP 가시성과 로컬 플러그인 신뢰 변동을 표시합니다(비밀값·`argv`·로컬 소스 경로 미노출). 활성/비활성 전환 전 인라인 확인을 요구하고 클릭 시에만 연결 확인(`mcp doctor --probe`, 도구 호출 없음)을 수행합니다. 대시보드는 매초 GET /api/status로 작업별 한도, 연결 상태, p50/p99 지연 시간과 최근 요청을 확인합니다. 차단된 요청은 사유와 함께 빨간색으로 표시합니다. 시스템 테마를 따르며 상단에서 8개 언어를 선택할 수 있습니다.

<table><tr>
<td width="78%"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/app-dashboard-dark.png" />
  <img src="docs/screenshots/app-dashboard-light.png" alt="Magpie-Rust Desktop v0.12.3 실제 화면 (모의 상태 데이터로 렌더링, 실제 유료 호출 아님): 되돌릴 수 있는 클라이언트 연결, 장애 조치 기록, 작업별 예산, 로컬에서 차단된 요청." width="100%" />
</picture></td>
<td width="22%"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/phone-dark.png" />
  <img src="docs/screenshots/phone-light.png" alt="휴대폰 차단기: 휴대폰에서 새 요청 즉시 중지 (mock.local)" width="100%" />
</picture></td>
</tr></table>

<sub>Magpie-Rust Desktop v0.12.3 실제 화면 (모의 상태 데이터로 렌더링, 실제 유료 호출 아님): 되돌릴 수 있는 클라이언트 연결, 장애 조치 기록, 작업별 예산, 로컬에서 차단된 요청.</sub>

[Magpie-Rust Desktop v0.14.22](https://github.com/wnzai/magpie-rust/releases/tag/v0.14.22) · macOS arm64 (`.dmg`) · Windows x64 (`.msi`, `.exe`) · Linux x64 (`.AppImage`, `.deb`)

[macOS 검증 절차](docs/deployment.md#macos-desktop-dmg)를 참조하세요. Windows 설치 파일은 미서명이며 SmartScreen에서 경고가 표시될 수 있습니다.

### 로컬 빌드

```sh
cargo build --release --locked
mkdir -p app/src-tauri/binaries
cp target/release/magpie-rust "app/src-tauri/binaries/magpie-rust-$(rustc -vV | sed -n 's/host: //p')"
cd app && npm ci && npx tauri build
```

`npm test` (Vitest) · `npm run screenshots` — 창을 열지 않고 UI를 검사하며 스크린샷에는 모의 데이터와 헤드리스 Chrome을 사용합니다. `app/src-tauri`에서 `cargo test`로 실제 실행 파일의 초기화, 시작, 상태 조회, 중지를 검사합니다.

### `GET /api/status`

클라이언트와 `Host`가 모두 루프백이어야 합니다. 그 외에는 DNS 리바인딩 방지를 위해 `403`을 반환합니다. 키, 본문, 쿼리, 모델 출력은 제외합니다. TCP 검사는 10초 간격이며 지연 시간은 전달한 요청만, 기록은 최근 200건만 포함합니다.

- `version`, `uptime_s`, `config` (`listen`, `upstream`, 사용 한도)
- `upstream` → `reachable`, `target`, `connect_ms`, `error`
- `latency` → `samples`, `p50_ms`, `p99_ms`
- `tasks` → ID → `requests`, `input_bytes` (`used` / `limit` / `remaining`), `output_bytes`, `model_tokens`
- `recent_requests` → `method`, `path`, `status`, `duration_ms`, `blocked`, `reason`, `task`
- `providers`, `groups`, `profiles`, `active_profile`, `agent_routes`, `gate`, `usage_ledger` → 프로바이더 풀, 페일오버 그룹, 프로필, 에이전트 경로, 휴대폰 차단 상태, 사용량 원장 (API 키는 포함하지 않음)

<a id="help"></a>

## 문제 해결

클라이언트가 429를 속도 제한으로 간주해 재시도하거나 사유를 숨기므로 거부 시 400을 사용합니다. `x-should-retry: false` · HTTP 400 / 413 / 502

| stderr / HTTP | 원인과 조치 |
| --- | --- |
| `magpie-rust: no upstream configured. Run magpie-rust init --upstream <URL> ...` | 설정이 없습니다. `magpie-rust init --upstream <URL>` · `MAGPIE_RUST_UPSTREAM` |
| `magpie-rust: 127.0.0.1:8787 is already in use, probably by another magpie-rust ...` | 포트가 사용 중입니다. 기존 프로세스를 중지하거나 포트와 클라이언트 URL을 변경하세요. `--listen 127.0.0.1:<port>` |
| `drop the trailing /v1: clients already send /v1/... paths` | 끝의 `/v1`을 제거하세요. `--upstream` |
| `upstream_unreachable` · stderr → `502 Magpie-Rust: could not connect to the upstream ...` | 업스트림을 시작하거나 URL을 수정하세요. 재시도 예시 `--upstream` · `--retries 2 --max-attempts 3` |
| `413 Magpie-Rust: request body is N bytes, over the per-request limit of 33554432 ...` | 다른 경로는 400을 반환합니다. 대화를 요약하거나 한도를 늘리세요(Claude Code 첫 요청만 약 90 KB). `--max-request-bytes` ≤ 64 MiB |
| `400 Magpie-Rust: this task already used its 32 requests ...` / `... over its limit of ...` | 작업 한도를 소진했습니다. 새 ID를 쓰거나 한도를 늘리세요. `X-Magpie-Task-Id` · `--max-task-requests` / `--max-task-input-bytes` |
| `400 Magpie-Rust: identical request #4 inside the duplicate window ...` | 2초 안에 같은 본문이 4번 전송됐습니다. 재시도 루프를 점검하고 한도를 높이거나 검사를 끄세요. `--max-identical-requests` / `--duplicate-window-ms 0` |
| `400 Magpie-Rust: X-Magpie-Task-Id must be sent once, as 1-64 characters ...` | 헤더 값과 중복 여부를 확인하세요. `X-Magpie-Task-Id` · 1–64 · `A-Za-z0-9._-` |

<a id="performance"></a>

## 성능 측정

사용자의 하드웨어와 빌드 환경에서 네이티브 로컬 전달 오버헤드를 직접 재현해 측정할 수 있습니다(모델 추론 시간, 프로토콜 브리지, 데스크톱 UI, 컴패니언 제외):

```sh
cargo build --release --locked
cargo run --release --locked --example overhead -- target/release/magpie-rust
```

[`examples/overhead.rs`](examples/overhead.rs)는 같은 프로세스에서 즉시 응답하는 로컬 HTTP 모의 서버(약 4 KiB JSON 본문과 `x-api-key`, 스트리밍은 20개의 텍스트 델타를 이벤트별 청크로 보내는 Anthropic 형식 SSE)에 대해 직접 연결과 Magpie-Rust 경유를 비교합니다. 지연 시간은 기본 설정으로 200회 예열 후 2,000회 순차 요청으로, 처리량은 동시 연결 32개로 5초간 `--duplicate-window-ms 0`으로 측정합니다(기본 중복 감지기는 2초 창에 서로 다른 요청 4,096개를 넘으면 설계상 `duplicate_tracker_capacity`를 반환합니다). 결과는 하드웨어, OS 및 빌드에 따라 달라집니다.

**과거 릴리스 기록:** [v0.4.0 로컬 측정](docs/releases/v0.4.0.md#local-measurements) · [v0.5.0 로컬 검증](docs/releases/v0.5.0.md#local-verification) · [v0.9.1 macOS arm64 검증(유휴 RSS 4.6 MiB)](docs/releases/v0.9.1.md#local-verification-macos-arm64)

**CLI 크기 확인** · macOS arm64 CLI 파일의 바이트 수와 반올림한 비율입니다. 압축을 푼 바이너리와 업스트림의 단독 실행 파일을 비교하세요.

[yetone/magpie v0.1.7254](https://github.com/yetone/magpie/releases/tag/v0.1.7254) (116,520,098 B) ÷ [Magpie-Rust v0.12.7](https://github.com/wnzai/magpie-rust/releases/tag/v0.12.7) (7,045,040 B ≈ 6.7 MiB) ≈ 17× · [CLI 크기 확인](docs/migration.md#cli-size-check)

## 설정

설정 우선순위(높은 순) — CLI → `MAGPIE_RUST_*` → `$MAGPIE_RUST_CONFIG` (`~/.config/magpie-rust/magpie-rust.env`, `KEY=VALUE`) · `magpie-rust serve --help`

| 옵션 | 환경 변수 | 기본값 |
| --- | --- | --- |
| `--listen` | `MAGPIE_RUST_LISTEN` | `127.0.0.1:8787` |
| `--upstream` | `MAGPIE_RUST_UPSTREAM` | 필수 |
| `--upstream-proxy` | `MAGPIE_RUST_UPSTREAM_PROXY` | `off` (기본은 직접 연결; `env`로 `HTTPS_PROXY`/`HTTP_PROXY`/`ALL_PROXY`/`NO_PROXY` 사용 또는 `http://`/`https://` URL 지정, SOCKS 미지원, 루프백은 항상 우회, `up`에서 영속화) |
| `--max-request-bytes` | `MAGPIE_RUST_MAX_REQUEST_BYTES` | 33,554,432 (32 MiB) |
| `--max-task-requests` | `MAGPIE_RUST_MAX_TASK_REQUESTS` | 32 |
| `--max-task-input-bytes` | `MAGPIE_RUST_MAX_TASK_INPUT_BYTES` | 8,388,608 |
| `--duplicate-window-ms` | `MAGPIE_RUST_DUPLICATE_WINDOW_MS` | 2,000 (0이면 해제) |
| `--max-identical-requests` | `MAGPIE_RUST_MAX_IDENTICAL_REQUESTS` | 3 |
| `--max-attempts` | `MAGPIE_RUST_MAX_ATTEMPTS` | 1 |
| `--retries` | `MAGPIE_RUST_RETRIES` | 0 |

## 개인정보 보호 및 제한

- stderr JSON 로그(request, response_usage)에 쿼리, 본문, 프롬프트, 모델 텍스트, 인증 정보, 원본 작업 ID를 남기지 않습니다.
연결 실패, 429 또는 명시적 할당량 소진(402/422) 시 전환할 수 있습니다. POST의 5xx나 시간 초과로 결과를 알 수 없으면 --shared-idempotency와 공유 Idempotency-Key를 사용하거나 --failover-on-5xx를 명시하세요. 재전송은 비용을 발생시킬 수 있습니다.
- 사용량 분석은 압축하지 않은 JSON의 첫 1 MiB까지만 수행합니다. SSE 이벤트는 최대 1 MiB이며 압축 시 unsupported_sse_encoding을 반환합니다.
- HTTP → `x-magpie-estimate-bytes`, `x-magpie-limit-bytes` · `X-Magpie-Task-Id` → `x-magpie-task-requests`, `x-magpie-task-input-bytes`
- HTTP 400 → `request_bytes_exceeded`, `task_requests_exceeded`, `task_input_bytes_exceeded`, `duplicate_request`, `duplicate_tracker_capacity`
- HTTP 413 → Messages, Chat Completions, Responses POST의 `request_bytes_exceeded`
- [简体中文](README.zh-CN.md)

## 테스트

```sh
cargo test --offline --locked
```

의존성을 설치하면 인터넷이나 모델 없이 실제 클라이언트 요청을 재생해 테스트합니다. [`tests/gateway.rs`](tests/gateway.rs) · [`tests/clients.rs`](tests/clients.rs)

## 정적 사이트 및 이미지 재생성

[`site/`](site/index.html) · [`languages.js`](site/languages.js) · [GitHub Pages](.github/workflows/pages.yml) · [`assets/`](assets) · [`social-preview.png`](assets/social-preview.png)

외부 글꼴, 외부 스크립트, 추적기를 사용하지 않습니다.

[Image 2.5](assets) · [`brand/`](assets/brand) · `social-preview.png` · `demo-light.gif` · `demo-dark.gif`

- `python3 scripts/brand/hero.py`
- `python3 assets/brand/src/build.py` ([assets/brand](assets/brand/README.md))
- `python3 -I scripts/brand/demo.py target/release/magpie-rust assets/demo.svg`

## 자주 묻는 질문 (FAQ)

<details>
<summary><strong><code>magpie-rust connect</code>를 실행하면 기존 Claude Code / Codex / OpenCode 설정이 망가지지 않나요? 어떻게 원복하나요?</strong></summary>

망가지지 않습니다. 설정 파일을 수정하기 전에 무손실 `.magpie-rust.bak` 백업과 `.magpie-rust.json` 표시 파일을 먼저 기록합니다(연결 전 클라이언트를 종료해 주세요). `magpie-rust disconnect all`을 실행하면 원본 바이트를 그대로 복원하거나 새로 만든 파일을 삭제합니다. 연결 이후 파일을 수동 편집했다면 덮어쓰지 않고 경고합니다.

</details>

<details>
<summary><strong>OpenAI ↔ Anthropic 크로스 프로토콜 브리지나 503 장애 조치 시 API 키가 섞이거나 유출되나요?</strong></summary>

절대 그렇지 않습니다. 동일 프로토콜 경로는 원래의 `Authorization` 또는 `x-api-key`를 해당 업스트림에 그대로 전달하지만, 크로스 프로토콜 브리지(`/bridge/v1/*`)와 `503` 장애 조치는 한 공급자의 키를 다른 공급자로 **결코** 전달하지 않습니다. CLI나 환경 변수로 지정한 독립 키(`--anthropic-api-key` / `--openai-api-key`)만 사용하며, `magpie-rust.env`, `/api/status`, stderr 로그에는 저장하지 않습니다.

</details>

<details>
<summary><strong>휴대폰 차단기에는 클라우드 서버나 계정이 필요한가요?</strong></summary>

아니요, 100% 로컬 LAN에서만 동작합니다. `companion.py`가 로컬 네트워크에서 HTTPS(`:9443`)로 동작하며, 휴대폰이 신뢰하는 로컬 인증서와 120초 일회용 QR 코드/링크로 페어링합니다(24시간 `HttpOnly` 세션, 휴대폰에 공급자 API 키 저장 없음). 게이트웨이 본체는 `127.0.0.1:8787`에 머무르며, `--control-dir`을 명시적으로 켠 경우에만 일시 중지/재개가 활성화됩니다.

</details>

<details>
<summary><strong>Magpie와 비교해 왜 핵심 기능만 남긴 경량 구조인가요?</strong></summary>

게이트웨이는 설정한 모델 목록을 제공하고 그룹 이름을 선택한 제공자의 모델로 바꿀 수 있습니다.

</details>

<details>
<summary><strong>로컬 차단 응답이 429가 아니라 HTTP 400인 이유는 무엇인가요?</strong></summary>

Claude Code, Codex, OpenCode는 `429`를 업스트림 속도 제한으로 판단해 재시도를 반복하거나 사유를 숨기기 때문입니다. `400`과 `x-should-retry: false`를 반환하면 루프를 즉시 멈추고 조정할 플래그를 바로 보여 줍니다. CLI 바이너리(`magpie-rust`), 설정 경로(`~/.config/magpie-rust/`), `.magpie-rust.bak` 백업은 모두 통일되었으며 이전 설정은 첫 실행 시 자동 마이그레이션됩니다.

</details>

## 문서 안내

| 문서 | 설명 |
| --- | --- |
| [릴리스 노트 (`v0.14.22`)](docs/releases/v0.14.22.md) | 네이티브 MCP 라우터/Hub/온디맨드/pin/probe, `mcp-client` 및 OpenWork, 데스크톱 Extensions, 선택형 Bun 호스트, 원장 점검 및 업그레이드/롤백 절차 |
| [변경 기록 (CHANGELOG)](CHANGELOG.md) | 버전별 전체 변경 이력 |
| [마이그레이션 및 검증 가이드](docs/migration.md) | 실행 모드, 기능 비교(`v0.14.11` vs `yetone/magpie v0.1.7847`), 로컬 테스트, 롤백 절차 및 CLI 크기 확인 |
| [MCP 라우팅 및 Hub](docs/mcp.md) | stdio 라우터, 클라이언트별 정책, `--probe`, `pin`, [루프백 Hub](docs/mcp-hub.md), [온디맨드 검색](docs/mcp-on-demand.md) |
| [MCP 클라이언트 연결 및 OpenWork](docs/mcp-client.md) | OpenWork 포함 6개 클라이언트 충돌 방지 `mcp-client` 연결·해제 및 선택형 읽기 전용 DeskDive 스니펫 |
| [로컬 Bun 플러그인 및 미들웨어](docs/plugin-host.md) | 선택형 Bun 도구 호스트, 독립 `unpack`/`update`/`rollback`, Chat 미들웨어, [제공자 호스트](docs/plugin-provider-host.md), [워커 재사용](docs/plugin-reuse-experiment.md), [원본 브리지](docs/plugin-bridge.md) |
| [데스크톱 Extensions 패널](docs/desktop-extensions.md) | 오프라인 확장 UI, 인라인 확인, 클릭식 연결 검사 및 CLI 계약 |
| [아키텍처](docs/architecture.md) | 요청 흐름, 가드레일, 브리지 경계, 일시 중지 게이트 |
| [배포 가이드](docs/deployment.md) | 프리빌트 바이너리, Docker Compose, 헬스 체크, 격리 옵션 |
| [지원 매트릭스](docs/support-matrix.md) | 검증된 플랫폼, 클라이언트 버전, 기능 지원 범위 |
| [Android 서명 안내](mobile/android/SIGNING.md) | 오프라인 릴리스 서명, 고정 인증서 지문 및 체크섬 검증 |
| [보안 정책](SECURITY.md) | 위협 모델, 자격 증명 경계 및 취약점 제보 방법 |
| [기여 가이드](CONTRIBUTING.md) | 개발 워크플로, 코드 규칙, PR 체크리스트 |

## 기여 및 커뮤니티

새로운 AI 코딩 클라이언트 연결 어댑터 추가, 크로스 프로토콜 변환 및 SSE 경계 테스트 보강, 8개 언어 문서 개선 등 모든 PR을 환영합니다.

PR을 열기 전에 로컬 검증을 실행해 주세요:

```sh
cargo fmt --check && cargo test --locked
```

- 설정 팁과 활용 사례는 [GitHub Discussions](https://github.com/wnzai/magpie-rust/discussions)에서 나눠 주세요.
- 버그 제보와 기능 요청은 [GitHub Issues](https://github.com/wnzai/magpie-rust/issues)로 올려 주세요.
- [문제 신고](https://github.com/wnzai/magpie-rust/issues/new?template=bug_report.yml) · [기능 제안](https://github.com/wnzai/magpie-rust/issues/new?template=feature_request.yml) · [열린 PR](https://github.com/wnzai/magpie-rust/pulls)
- 자세한 기여 절차는 [`CONTRIBUTING.md`](CONTRIBUTING.md)를 참고해 주세요.

## 관련 프로젝트 및 감사 인사

> Magpie-Rust는 독립적인 Rust 프로젝트입니다. [yetone/magpie](https://github.com/yetone/magpie)의 공식 프로젝트가 아니며 제휴나 승인을 받은 바 없습니다.

[@wnzai](https://github.com/wnzai)의 다른 오픈소스 프로젝트:

- **[UnRattle](https://github.com/wnzai/unrattle)** ([unrattle.online](https://unrattle.online/)) — Anthropic Rattle(`.rt`)을 밀리초 단위로 표준 Rust Cargo 프로젝트로 변환합니다(브라우저 WASM + 오프라인 CLI).
- **[Curtain](https://github.com/wnzai/curtain)** — 컴퓨터 제어 에이전트가 Mac 화면에서 보는 내용을 확인하고 가리는 로컬 감사·마스킹 레이어.
- **[Parachute](https://github.com/wnzai/parachute)** — AI 전송 전 민감 텍스트와 스크린샷을 로컬에서 자동 마스킹하고 숨겨진 프롬프트 인젝션을 탐지합니다.
- **[PortaPlug](https://github.com/wnzai/portaplug)** — OpenAI/Codex 플러그인을 Claude Code, Cursor, OpenCode에서 매끄럽게 변환·실행합니다.

커뮤니티 · [LINUX DO](https://linux.do/)

[다른 도구 ↗](https://github.com/wnzai) · [PixelPatch](https://github.com/wnzai/pixelpatch) · [Kerf3D](https://github.com/wnzai/kerf3d)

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

### **도움이 되었다면 ⭐ Star를 눌러 응원해 주세요!**

[![Star Magpie-Rust](https://img.shields.io/github/stars/wnzai/magpie-rust?style=for-the-badge&color=2563EB&labelColor=0B0B0E&label=Star%20Magpie-Rust)](https://github.com/wnzai/magpie-rust)

<sub>MIT 라이선스 · 순수 Rust · 텔레메트리 없음 · 독립 프로젝트 (yetone/magpie와 무관) · <a href="https://github.com/wnzai">@wnzai</a></sub>

</div>

## 라이선스

[MIT](LICENSE)
