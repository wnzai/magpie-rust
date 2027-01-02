<div align="center">

[English](README.md) · [简体中文](README.zh-CN.md) · [繁體中文](README.zh-TW.md) · [日本語](README.ja.md) · [한국어](README.ko.md) · [Español](README.es.md) · **Deutsch** · [Français](README.fr.md)

<a href="https://wnzai.github.io/magpie-rust/?lang=de">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/brand/mark-dark.svg" />
  <img src="assets/brand/mark.svg" width="88" height="88" alt="Magpie-Rust" />
</picture>
</a>

<h1>Magpie-Rust</h1>

**Ein Sicherheitsgurt aus Rust für deine Coding-Agenten.**

<a href="https://wnzai.github.io/magpie-rust/?lang=de#live-demo">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/banner-dark.svg" />
  <img src="assets/banner-light.svg" width="100%" alt="Magpie-Rust · Ein Sicherheitsgurt aus Rust für deine Coding-Agenten. 429 → 200 · MCP" />
</picture>
</a>

### **Zwei Uhr nachts. Claude Code meldet `429`, ein anderer Agent hängt in einer Schleife.**

Das Abo zuerst, den API-Schlüssel als Reserve. Bei einem Limit kann Magpie-Rust das Modell wechseln. Begrenze Anfragen pro Aufgabe oder pausiere neue Anfragen vom Handy aus.

**CLI** `7.78 MiB` · **Leerlauf**&nbsp;`5.4 MiB` · **JSON**&nbsp;`+62 µs p50`

<p><sub>Lokal gemessen · macOS arm64 · <a href="docs/benchmarks.json">v0.14.11 ↗</a></sub></p>

[![Stars](https://img.shields.io/github/stars/wnzai/magpie-rust?style=flat-square&labelColor=24292f&color=2563eb)](https://github.com/wnzai/magpie-rust) [![Release](https://img.shields.io/github/v/release/wnzai/magpie-rust?style=flat-square&labelColor=24292f&color=2563eb)](https://github.com/wnzai/magpie-rust/releases/latest) [![CI](https://img.shields.io/github/actions/workflow/status/wnzai/magpie-rust/ci.yml?style=flat-square&labelColor=24292f&color=16825d)](https://github.com/wnzai/magpie-rust/actions/workflows/ci.yml) [![Downloads](https://img.shields.io/github/downloads/wnzai/magpie-rust/total?style=flat-square&labelColor=24292f&color=485567)](https://github.com/wnzai/magpie-rust/releases) [![License MIT](https://img.shields.io/badge/license-MIT-0B0B0E?style=flat-square&labelColor=24292f)](LICENSE)

**[▶ 429 simulieren](https://wnzai.github.io/magpie-rust/?lang=de#live-demo)** · **[🌐 Website](https://wnzai.github.io/magpie-rust/?lang=de)** · **[macOS](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-desktop-macos-arm64.dmg)** · **[Windows](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-desktop-windows-x64.msi)** · **[Linux](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-desktop-linux-x64.AppImage)** · **[Android](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-android-v0.14.23-vc70-release.apk)**

**[MCP mit Calc testen](docs/calc-quickstart.md) · [Erster Start und Warnungen](docs/first-run.md)**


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

<a href="https://wnzai.github.io/magpie-rust/?lang=de#live-demo">
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/demo-dark.gif" />
  <img src="docs/screenshots/demo-light.gif" width="900" alt="Interaktive Bühne von Magpie-Rust (simuliert): Agenten an provider/model gebunden, Gruppen-Failover bei 429, Profilwechsel, Kontingentbalken, Schleifensperre und Handy-PAUSE-Taste." />
</picture>
</a>


<p>Simulierte Demo der Website-Bühne (keine lokale Verbindung, keine kostenpflichtigen Aufrufe) — <a href="https://wnzai.github.io/magpie-rust/?lang=de#live-demo">live im Browser ausprobieren ↗</a></p>

<p>Magpie-Rust ist ein unabhängiges Rust-Projekt ohne offizielle Verbindung zu <a href="https://github.com/yetone/magpie">yetone/magpie</a> oder dessen Unterstützung.</p>

</div>

### Warum Magpie-Rust?

Nutze API-Schlüssel, lokale Modelle oder unterstützte OAuth-Konten für Claude Code, Codex, OpenCode und Gemini CLI.

| Situation | 🦀 **Magpie-Rust** | Ausprobieren |
| :--- | :--- | :--- |
| **Einzelnen Anbieter bearbeiten** | Ändere einen Anbieter und behalte die übrigen Einstellungen bei. | [`provider update`](docs/provider-edit.md) |
| **Bestehende Plugins** | Quelltext und Prüfsumme vor der Freigabe prüfen. | [`plugin host inspect`](docs/plugin-host.md) |
| **Sechs MCP-Clients** | Änderungen vor dem Verbinden prüfen. | [`mcp-client preview`](docs/mcp-client.md) |
| **Das Abo erreicht sein Limit** | Nutze ein unterstütztes Abo zuerst und hinterlege einen API-Schlüssel als Reserve. Beim Wechsel können Kosten entstehen. | [429 → 200](https://wnzai.github.io/magpie-rust/?lang=de#live-demo) |
| **Der Agent wiederholt sich** | Blockiere doppelte Anfragen. Mit `X-Magpie-Task-Id` begrenzt du die Anzahl der Anfragen und die Eingabebytes pro Aufgabe. | [X-Magpie-Task-Id](docs/architecture.md) |
| **Pause per Handy** | Pausiere neue Anfragen mit dem gekoppelten Handy im selben LAN. Laufende Anfragen können noch abgeschlossen werden. | [Android](mobile/android/SIGNING.md) |

Bei HTTP 429 kann eine Gruppe einen Ersatzanbieter versuchen. Bei 503 sendet sie einen POST standardmäßig nicht erneut an einen anderen Anbieter.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/showcase-dark.svg" />
  <img src="assets/showcase-light.svg" alt="Agenten → magpie-rust auf 127.0.0.1:8787 → Provider-Pool mit 429-Failover, OpenAI ↔ Anthropic-Brücke und Handy-Not-Aus." width="960" />
</picture>

## MCP und lokale Plugins · v0.14.11

Verbinde sechs MCP-Clients ohne Bun. Installiere Bun separat, um geprüfte Tools, Chat-Anbieter oder Middleware auszuführen.

**[→ Calc mit Claude Code oder OpenWork ausprobieren](docs/calc-quickstart.md)**

[MCP](docs/mcp.md) · [OpenWork](docs/mcp-client.md) · [Hub](docs/mcp-hub.md) · [Bun](docs/plugin-host.md) · [Desktop](docs/desktop-extensions.md)

<details>
<summary><strong>Beispiele mit OpenWork und Calc</strong></summary>

- **Natives Rust/Tauri-MCP & Client-Wiring (ohne Bun/Node):** standardmäßig leerer stdio-Router (`mcp serve`), optionale Loopback-HTTP-Sitzungen (`mcp hub`), `--on-demand`-Discovery, schreibgeschütztes `mcp doctor --probe`, `mcp pin`-Drift-Schutz, konfliktfreies `mcp-client`-Wiring für 6 Clients (`openwork`, `opencode`, `claude`, `codex`, `gemini`, `cursor`, ohne Auto-Approve) und der offline nutzbare Desktop-Tab **Extensions**.
  ```sh
  magpie-rust mcp add local --client openwork -- /abs/path/to/server --stdio
  magpie-rust mcp doctor --probe local --json
  magpie-rust mcp-client preview openwork --project /abs/path/to/workspace
  ```
  [MCP-Router](docs/mcp.md) · [Hub](docs/mcp-hub.md) · [On-Demand](docs/mcp-on-demand.md) · [Client-Wiring & OpenWork](docs/mcp-client.md) · [Desktop Extensions](docs/desktop-extensions.md)
- **Optionaler lokaler Bun-Host (`plugin host`, standardmäßig aus):** erfordert separat installiertes Bun (läuft mit Benutzerrechten, keine Sandbox). Freigabe per SHA-256 (`inspect` → `trust` → `enable`) sowie unabhängiger Versionswechsel/Rollback ohne Magpie-Rust-Update (`unpack`/`update`/`rollback`). Unterstützt OpenCode-Tool-Plugins (`plugin host mcp`), Chat/Responses/SSE-Anbieter mit API-Key oder unterstütztem OAuth (`plugin host serve`), Offline-Tests mit `cases.json` (`check-middleware`) und Foreground-Middleware für `POST /v1/chat/completions` (`serve --middleware`).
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
  [Lokale Bun-Plugins & Middleware](docs/plugin-host.md) · [Anbieter-Host](docs/plugin-provider-host.md) · [Worker-Wiederverwendung](docs/plugin-reuse-experiment.md)
- **Original-Magpie-Loopback-Brücke:** Original-Magpie nur behalten für nicht unterstützte Anmeldeverfahren, verwaltete Konten/Auto-Updates, vollständige `moejs`/`magpie.hooks`, GUI-Seiten oder Library-Sync. [Plugin-Brücke](docs/plugin-bridge.md)

</details>

Upgrade-, Ledger-Prüf- und Rückbauschritte: [Release Notes v0.14.23](docs/releases/v0.14.23.md).

Nach dem Upgrade melden status, doctor und up ein noch laufendes älteres Gateway. Starte es mit `magpie-rust down && magpie-rust up` neu. Führe bei Homebrew 7 vor der Installation `brew trust wnzai/tap` aus.

### Was lässt sich übernehmen?

Vergleiche Magpie-Rust v0.14.11 mit yetone/magpie v0.1.7847. Magpie-Rust enthält einen reinen Rust-MCP-Router/Hub, `mcp-client`-Anbindung (inklusive OpenWork), die Desktop-Extensions-Oberfläche und einen optionalen lokalen Bun-Host für geprüfte Tool-, Chat-Anbieter- und Chat-Middleware-Plugins; behalte Magpie für nicht unterstützte Anmeldeverfahren, vollständige JS/`magpie.hooks`, GUI-Seiten, Library-Sync und absichtsbasierte Routen.

Magpie-Rust v0.14.11 · yetone/magpie v0.1.7847 · [Quellen](https://github.com/yetone/magpie/blob/v0.1.7847/docs/reference.md) · [Testnachweise](docs/migration.md)

| Funktion | Umfang | Migration |
| --- | --- | --- |
| API-Schlüssel und Modelle | Abgedeckt | Importiere unterstützte Anbieter für Anthropic Messages, OpenAI Chat und Responses, Schlüsselgruppen, Modelllisten und `quotaGroups`. Prüfe übersprungene Einträge. Bearbeite einen einzelnen Anbieter in der Desktop-App oder mit `provider update`. [↗](docs/provider-edit.md) |
| Clientkonfiguration | Teilweise | HTTP-Gateway-Adapter für Claude Code, Codex, OpenCode und Gemini CLI; konfliktfreies `mcp-client`-MCP-Wiring für 6 Clients (`openwork`, `opencode`, `claude`, `codex`, `gemini`, `cursor`, ohne Auto-Freigabe). Behalte Magpie für andere Integrationen wie Pi. [↗](docs/mcp-client.md) |
| Gruppenrouting | Teilweise | Erstelle flache Gruppen neu. Ersetze `order` durch `failover` und `rotate` durch `round-robin`. Prüfe `usage` und `pace`. `smart`, verschachtelte Gruppen und Absichtserkennung fehlen. |
| OAuth und Abonnements | Teilweise | Importiere Zugangsdaten für Codex, Claude oder Gemini. Prüfe Modell und Protokoll. Behalte Magpie für Copilot. |
| Anbieter-Plugins | Teilweise | Der lokale Bun-Host unterstützt API-Schlüssel. Bei kompatiblen Plugins zuerst mit `plugin host login` anmelden, dann mit `plugin host serve --oauth` die gespeicherte Sitzung laden und den Dienst starten. Separater Test mit simulierter Anmeldung auf v0.14.13 macOS arm64: `doubao-work`, `kimi-work`, `workbuddy`. [↗](docs/plugin-provider-host.md) · [↗](docs/plugin-bridge.md) |
| Gateway-Middleware | Teilweise | Nativer `block-patterns`-Schutz, Offline-Prüfung per `cases.json` (`check-middleware`) und optionales Foreground-Bun `serve --middleware` (`request`/`response`/`both`/`event` nur für direktes Loopback `POST /v1/chat/completions`, reiner Text). Für vollständige `moejs`/Tool-Argument-Umschreibungen, andere Protokolle und `magpie.hooks` bleibt Magpie nötig. [↗](docs/block-patterns.md) · [↗](docs/plugin-host.md#gateway-middleware) |
| Plugin-Werkzeuge und Erweiterungen | Teilweise | Optionaler lokaler Bun-Host `plugin host mcp` führt geprüfte OpenCode-Tool-Plugins über MCP-stdio mit SHA-256-Freigabe und unabhängigem `unpack`/`update`/`rollback` aus. `skills:read` wird nur mit `plugin host skills --help` ausdrücklich freigegeben; integrierte Agentenadapter und Offline-Seiten hängen von Paket und Plattform ab. Keine gemeinsame JS-Sitzung und keine Laufzeiterweiterungen. Zuerst `magpie-rust plugin check --help` (main) prüfen; ein Fund beweist nicht, dass das Plugin ausgeführt werden kann. [↗](docs/plugin-host.md) |
| Client-Plugins | Fehlt | Keine Library-Synchronisierung für Claude-Plugins oder Pi-Pakete. Verwalte Erweiterungen im jeweiligen Client. |
| MCP und Bibliothek | Teilweise | Nativer Rust-`mcp serve`-stdio-Router, optionaler Loopback-`mcp hub`, `--on-demand`, `mcp doctor --probe`, `mcp pin`, `mcp-client` (6 Clients inkl. OpenWork) und Desktop-Extensions-Tab. Kein MCP-OAuth, SSE-Transport, LAN/Remote-MCP-Sharing oder Library-/Skill-Sync. [↗](docs/mcp.md) · [↗](docs/mcp-hub.md) · [↗](docs/mcp-on-demand.md) |
| Freigabe und Synchronisierung | Teilweise | LAN-Schlüssel unterstützen tägliche Token- und monatliche USD-Limits (`mcp hub` ist nur Loopback). Behalte Magpie für Fernkonfiguration und WebDAV- oder S3-Synchronisierung. |

### Einen Client testen

Schließe Claude Code. Prüfe die Importvorschau und Warnungen. Sichere die vorhandene Konfiguration, importiere unterstützte Anbieter und erstelle eine Gruppe mit deinen Modell-IDs. Der Import kann auch Anmeldedaten kopieren. `--no-logins` überspringt sie.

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

Beim Trennen wird die gesicherte Clientkonfiguration wiederhergestellt. Gleiche spätere Änderungen vorher ab. Die importierte Konfiguration bleibt erhalten.

```sh
magpie-rust disconnect claude
```

Führe `magpie-rust down` nur aus, wenn du das Gateway hier gestartet hast und kein anderer Client es nutzt.

> Importiere OAuth-Zugangsdaten aus einer angemeldeten CLI mit `magpie-rust auth import codex` (auch `claude` oder `gemini`). Die Tokens liegen in `~/.config/magpie-rust/magpie.json` (Unix-Modus 0600). Prüfe den Status mit `magpie-rust auth status` und wähle ein Modell für dein Konto, etwa `magpie-rust codex codex-oauth/gpt-5.6-luna`.

<details>
<summary><strong>Simulation oder lokalen Test starten</strong></summary>

### Eine Anfrage testen · Echtes Gateway mit lokalen Testservern

Im Test geht `POST /v1/messages` mit dem Modell `group/safe-g` an `p1/m1`. Bei 429 antwortet `p2/m2` mit 200 und `x-magpie-provider: p2`. Bei 503 erhält der Client 503 und der Ersatzserver keine Anfrage. Ein kostenpflichtiger Ersatz kann Kosten verursachen.

```sh
cargo test --locked --test magpie_pool group_5xx_failover_requires_idempotency_or_explicit_opt_in
```

</details>

<details>
<summary><strong>Weitere Installationswege und ein Beispiel mit drei Anbietern</strong></summary>

### Installation in einer Zeile

Lade unter Windows x64 die CLI als ZIP oder die Desktop-App als MSI herunter und prüfe vor der Installation die Prüfsumme.

```sh
curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.23/scripts/install.sh | sh -s -- v0.14.23
```

```sh
# Konten hinzufügen (Schlüssel nur in Umgebungsvariablen)
magpie-rust provider add anthropic --api-key-env ANTHROPIC_API_KEY
magpie-rust provider add openai --api-key-env OPENAI_API_KEY
magpie-rust provider add deepseek --api-key-env DEEPSEEK_API_KEY
# eine Failover-Gruppe über Tarife hinweg
magpie-rust group add opus-pool models=anthropic/claude-opus-5-5,openai/gpt-5.5,deepseek/deepseek-v4 routing=failover
# Agenten zuweisen, Szene speichern
magpie-rust claude group/opus-pool
magpie-rust codex deepseek/deepseek-v4
magpie-rust save work && magpie-rust use work
# starten, prüfen, Nutzungsprotokoll lesen
magpie-rust up && magpie-rust doctor && magpie-rust quota
```

macOS arm64 / x86_64 · Linux x86_64. Das Skript prüft die `.sha256` und installiert `magpie-rust` nach `~/.local/bin` (falls nicht im `PATH`, führe `export PATH="$HOME/.local/bin:$PATH"` aus). Windows: `.zip` aus den Releases laden.

</details>

[Versionshinweise](https://github.com/wnzai/magpie-rust/releases/tag/v0.14.23) · [Offene Issues](https://github.com/wnzai/magpie-rust/issues) · [Offene PRs](https://github.com/wnzai/magpie-rust/pulls) · [Mitwirken](CONTRIBUTING.md) · **[⭐ Star](https://github.com/wnzai/magpie-rust)**

### 🤖 Oder lass deinen KI-Agenten ran

> Installiere magpie-rust von github.com/wnzai/magpie-rust (per `brew trust wnzai/tap && brew install wnzai/tap/magpie-rust` oder verifiziertem Skript), füge meine Provider mit `magpie-rust provider add` hinzu, lege eine Failover-Gruppe an, weise meinen Agenten mit `magpie-rust claude group/<name>` zu, starte `magpie-rust up` und `magpie-rust doctor` und zeige `magpie-rust quota`, ohne eine kostenpflichtige Anfrage zu senden.

### Downloads (v0.14.23)

| macOS | Windows | Linux | Android-Not-Aus |
| :---: | :---: | :---: | :---: |
| [`.dmg` arm64](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-desktop-macos-arm64.dmg) | [`.msi`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-desktop-windows-x64.msi) · [`.exe`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-desktop-windows-x64.exe) | [`.AppImage`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-desktop-linux-x64.AppImage) · [`.deb`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-desktop-linux-x64.deb) | [`.apk`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-android-v0.14.23-vc70-release.apk) · [`.sha256`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-android-v0.14.23-vc70-release.apk.sha256) |
| [CLI `.tar.gz`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-macos-arm64.tar.gz) · [CLI x86_64](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-macos-x86_64.tar.gz) | [CLI `.zip`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-windows-x86_64.zip) | [CLI `.tar.gz`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-linux-x86_64.tar.gz) · [CLI ARM64](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/magpie-rust-linux-arm64.tar.gz) | [`SHA256SUMS.txt`](https://github.com/wnzai/magpie-rust/releases/download/v0.14.23/SHA256SUMS.txt) |

> [!IMPORTANT]
> **Desktop unter macOS** · Vergleiche unter macOS zuerst den SHA-256-Wert des DMG mit `SHA256SUMS.txt` derselben Version. Das DMG ist unsigniert. Führe nach dem Einbinden `codesign --verify --deep --strict` für die enthaltene `.app` aus. Die App und ihre beiden ausführbaren Dateien tragen nur Ad-hoc-Signaturen. Eine Apple Developer ID-Signatur und eine Notarisierung durch Apple fehlen. Die Signaturen belegen weder die Identität des Entwicklers noch garantieren sie die Freigabe durch Gatekeeper.
>
> Das Skript prüft das DMG vor dem Einbinden anhand von `SHA256SUMS.txt` und behält deine Konfiguration bei. Siehe [Prüfung unter macOS](docs/deployment.md#macos-desktop-dmg).
> ```sh
> curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.23/scripts/install.sh | sh -s -- --desktop v0.14.23
> ```

> [!TIP]
> **Nach Updates suchen** — Im Terminal mit `magpie-rust update`, in der Desktop-App unter **Einstellungen → Updates** und auf Android über **Check for updates**. Die automatische Suche lässt sich mit `magpie-rust update --auto off`, mit `MAGPIE_RUST_NO_UPDATE_CHECK=1` oder in der App abschalten.

> [!NOTE]
> **Hinweis:** Die interaktive Website-Demo, GIFs und Desktop-Screenshots nutzen simulierte bzw. Mock-Daten und greifen nie auf deinen Rechner zu oder senden kostenpflichtige API-Anfragen. Für echte Gateway-Tests gegen lokale Mock-Server siehe [Lokal testen](docs/migration.md#try-it-locally).

## Clients verbinden und Einstellungen wiederherstellen

Das Gateway kann die konfigurierte Modellliste liefern und den Gruppennamen durch das gewählte Modell ersetzen.

Desktop und CLI verwenden dieselbe Einrichtung. Schließe zuerst die Clients. Pro Datei entstehen eine Sicherung .magpie-rust.bak und eine Markierung .magpie-rust.json. Beim Trennen wird das Original bytegenau wiederhergestellt oder die neue Datei entfernt. Spätere Änderungen musst du manuell zusammenführen. doctor prüft Port, TCP-Latenz und Clientkonfiguration. --home DIR isoliert den Test.

```sh
magpie-rust init --upstream http://127.0.0.1:8080
magpie-rust connect all
magpie-rust doctor
magpie-rust serve --anthropic-upstream http://127.0.0.1:8081 --openai-upstream http://127.0.0.1:8082 --fallback http://127.0.0.1:8083,http://127.0.0.1:8084
```

`magpie-rust connect <claude|codex|opencode|all>` · `magpie-rust disconnect <claude|codex|opencode|all>` · `magpie-rust doctor --home DIR`

| CLI | Umgebungsvariable | API |
| --- | --- | --- |
| `--anthropic-upstream` | `MAGPIE_RUST_ANTHROPIC_UPSTREAM` | /v1/messages |
| `--openai-upstream` | `MAGPIE_RUST_OPENAI_UPSTREAM` | /v1/responses · /v1/responses/* · /v1/chat/completions · /v1/models |
| `--fallback` | `MAGPIE_RUST_FALLBACK_UPSTREAMS` | URL,URL |
| `--anthropic-api-key` | `MAGPIE_RUST_ANTHROPIC_API_KEY` | Eigener Schlüssel nur für Anthropic (nur CLI/Umgebung, nie in `magpie-rust.env`) |
| `--openai-api-key` | `MAGPIE_RUST_OPENAI_API_KEY` | Eigener Schlüssel nur für OpenAI (nur CLI/Umgebung, nie in `magpie-rust.env`) |
| `--shared-idempotency` | `MAGPIE_RUST_SHARED_IDEMPOTENCY` | Erlaubt POST-Failover bei nicht-leerem `Idempotency-Key` |

Verbindungsfehler, 429 oder ausdrücklich erschöpftes Kontingent (402/422) können den Wechsel auslösen. Bei unklarem POST-Ergebnis nach 5xx oder Timeout nutze --shared-idempotency mit gemeinsamem Idempotency-Key oder aktiviere --failover-on-5xx. Erneutes Senden kann Kosten verursachen.

`GET /api/status` → `upstreams`, `current_upstream`, `failover_count`, `failovers` · [CLI / Desktop](docs/architecture.md)


- **Budgets** — Begrenzt die Größe des Anfragekörpers sowie Gesamtbytes und Anfragen pro X-Magpie-Task-Id. HTTP 400 (bei zu großem Messages-, Chat-Completions- oder Responses-POST 413) nennt in error.message die anzupassende Option und liefert reason, estimate und limit.
- **Duplikaterkennung** — Stimmen Methode, Pfad, Abfrage, Zugangsdaten, Aufgabe und Inhalt überein, blockiert Magpie-Rust weitere Anfragen über dem Limit im Zeitfenster vor der Weiterleitung (duplicate_request).
- **JSON / SSE** — Die Bytereihenfolge bleibt bei JSON und SSE erhalten. Ein Abschluss mit tool_calls ohne Tool-Deltas oder ein Verbindungsabbruch beendet den Stream mit einem Fehler. Laufende Streams werden nie erneut gestartet.

> Budgets zählen Anfragen und Bytes des Anfragekörpers. Ausgabebytes und gemeldete Tokens dienen nur der Statistik. Schätzwerte geben weder Kosten noch Einsparungen an. Beim Neustart wird der Speicher geleert. Maximal 4096 Aufgaben und 4096 aktive Hashwerte. Keine integrierte Authentifizierung oder Lastverteilung.



<a id="start"></a>

## Schnellstart

### 1. Installation

Linux x86_64 · macOS arm64 — Das Skript prüft die neueste Version anhand von .sha256 und installiert sie in ~/.local/bin.

```sh
curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.23/scripts/install.sh | sh -s -- v0.14.23
magpie-rust --version
```

Füge bei Bedarf `~/.local/bin` mit der angezeigten Zeile `export PATH=...` hinzu. Für eine feste Version nutze `... | sh -s -- v0.14.23`

Windows x86_64 — Lade ZIP und .sha256 herunter und prüfe die Datei mit Get-FileHash. [Bereitstellung](docs/deployment.md#install-a-github-release)

Mit stabilem Rust und Cargo aus dem Quellcode bauen — `cargo install --locked --git https://github.com/wnzai/magpie-rust`

### 2. Einrichten und starten

```sh
magpie-rust init --upstream https://api.anthropic.com   # or https://api.openai.com, or http://127.0.0.1:8080
magpie-rust serve
```

`magpie-rust init` schreibt `~/.config/magpie-rust/magpie-rust.env`, das Codex-Profil und die OpenCode-Konfiguration ins gleiche Verzeichnis und zeigt die nächsten Schritte. Lass `/v1` an der Basis-URL weg, da Clients bereits `/v1/...` senden. `magpie-rust serve` schreibt pro Anfrage eine JSON-Zeile auf stderr.

`http://127.0.0.1:8787` · `curl http://127.0.0.1:8787/healthz` — GET /healthz meldet 200 ok, wenn das Gateway läuft. Zielserver und Zugangsdaten werden nicht geprüft.

Das Gateway kann die konfigurierte Modellliste liefern und den Gruppennamen durch das gewählte Modell ersetzen.



### 3. Clients verbinden

Nur vertrauenswürdige Ziele eintragen. Jeder angefragte Server erhält den ursprünglichen Inhalt und Authorization oder x-api-key. Keine Telemetrie.

**Claude Code** (Anthropic Messages API, `x-api-key`)

```sh
export ANTHROPIC_BASE_URL=http://127.0.0.1:8787
export ANTHROPIC_API_KEY=sk-ant-...        # sent as x-api-key
claude
```

**Codex** (OpenAI Responses API, `Authorization: Bearer`)

Kopiere das erzeugte Profil in das Konfigurationsverzeichnis von Codex.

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

Alternativ kannst du `provider.magpie-rust` in die `opencode.json` des Projekts übernehmen.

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

Wähle mit `magpie-rust init --model <name>` ein am Ziel verfügbares Modell für Codex und OpenCode. Für jede Version wurde ein Streaming-Durchlauf mit Werkzeugaufruf gegen einen lokalen Testserver geprüft.

2026-12-22 · Claude Code 2.1.332 · codex-cli 0.179.0 · opencode 1.19.6 · [`tests/clients.rs`](tests/clients.rs)

### Aufgabenbudgets

`X-Magpie-Task-Id` · 1–64 · `A-Za-z0-9._-` — ID und Zugangsdaten trennen Aufgaben voneinander. Auch ohne ID gelten Größenlimit und Duplikaterkennung. Sende den Header nur einmal.

| CLI | X-Magpie-Task-Id |
| --- | --- |
| Claude Code | `export ANTHROPIC_CUSTOM_HEADERS='X-Magpie-Task-Id: refactor-42'` |
| Codex | `[model_providers.magpie-rust]`: `http_headers = { "X-Magpie-Task-Id" = "refactor-42" }` |
| OpenCode | `provider.magpie-rust.options`: `"headers": { "X-Magpie-Task-Id": "refactor-42" }` |

### Docker

Compose bindet nur an die Loopback-Adresse des Hosts (127.0.0.1:8787). Wähle ein vom Container erreichbares Ziel. Richte vor externem Zugriff Authentifizierung und TLS ein.

```sh
git clone https://github.com/wnzai/magpie-rust.git && cd magpie-rust
MAGPIE_RUST_UPSTREAM=https://api.anthropic.com docker compose up --build
curl --fail http://127.0.0.1:8787/healthz
```

[Bereitstellung](docs/deployment.md) · [Unterstützte Plattformen](docs/support-matrix.md) · [Architektur](docs/architecture.md)

## Erweiterungen, MCP & optionaler lokaler Bun-Host

Magpie-Rust trennt drei Ausführungsmodi sauber und aktiviert Erweiterungen nur auf Wunsch:

- **Natives Rust / Tauri (Standard, ohne Bun/Node):** HTTP-Modellgateway, nativer [`block-patterns`](docs/block-patterns.md)-Schutz, eingebauter [`mcp serve`](docs/mcp.md)-stdio-Router (startet leer, Client-Richtlinien `--allow`/`--limit`, schreibgeschütztes `mcp doctor --probe`, `mcp pin`-Drift-Schutz), optionaler Loopback-[`mcp hub`](docs/mcp-hub.md) (Token-Dateien pro Client, `--idle`-Bereinigung, explizites `--share-stateless`), optionales [`--on-demand`](docs/mcp-on-demand.md)-Discovery (`find_tools` + `tools/list`-Aktualisierung), konfliktfreies [`mcp-client`](docs/mcp-client.md)-Wiring für 6 Clients sowie der Desktop-Tab **Extensions** ([`desktop-extensions.md`](docs/desktop-extensions.md)).
- **Optionaler lokaler Bun-Host (`plugin host`, standardmäßig aus):** nutzt ein separat installiertes Bun (läuft mit Benutzerrechten, keine Sandbox; kein automatischer Download oder Online-Marktplatz). Verlangt `inspect` → `trust --sha256` (deaktiviert registriert) → `enable` und unterstützt unabhängige Versionswechsel/Rollbacks (`unpack`/`update`/`rollback --accept`) ohne Update von Magpie-Rust. Deckt geprüfte OpenCode-Tool-Plugins (`plugin host mcp`, optionales zustandsloses `--reuse-idle-ms`), Chat/Responses/SSE-Anbieter mit API-Key oder unterstütztem OAuth (`plugin host serve`), Offline-Tests mit `cases.json` (`check-middleware`) und Foreground-Middleware für `POST /v1/chat/completions` (`serve --middleware`) ab.
- **Original-Magpie-Loopback-Brücke (`plugin discover`/`add`):** nur nötig für nicht unterstützte Anmeldeverfahren, verwaltete Konten/Auto-Updates, vollständige `moejs`/`magpie.hooks`, GUI-Seiten oder Library-Sync ([`plugin-bridge.md`](docs/plugin-bridge.md)).
- **Freigaben & OpenWork-Grenzen:** `mcp-client` setzt niemals Auto-Approve-Flags (Claude `.mcp.json` bleibt `Pending approval`, Codex verlangt ein vertrauenswürdiges Projekt, Gemini lässt `trust` weg, und `mcp-client deskdive-guide` wahrt DeskDives lokales HUD-`Confirm`). OpenWork nutzt `--project <WORKSPACE>` mit flacher `mcp`-Struktur ohne Änderung an `runtime.sqlite`, lehnt UTF-8-BOM sowie gemischte flache/verschachtelte Schemas ab; nach Änderungen in OpenWork **Reload engine** ausführen.

[MCP-Router](docs/mcp.md) · [Client-Anbindung & OpenWork](docs/mcp-client.md) · [Loopback-MCP-Hub](docs/mcp-hub.md) · [On-Demand-Tools](docs/mcp-on-demand.md) · [Lokale Bun-Plugins & Middleware](docs/plugin-host.md) · [Bun-Anbieter-Host](docs/plugin-provider-host.md) · [Worker-Wiederverwendung](docs/plugin-reuse-experiment.md) · [Original-Magpie-Brücke](docs/plugin-bridge.md) · [Desktop-Extensions-UI](docs/desktop-extensions.md)

<a id="desktop"></a>

## Magpie-Rust Desktop

[`app/`](app/) — Die Tauri-2-App startet und stoppt dieselbe magpie-rust-Binärdatei und schreibt die Konfiguration wie magpie-rust init. Du kannst Clientbefehle kopieren, Budgets und Zeitfenster ändern. Der neue Tab **Extensions** ([`desktop-extensions.md`](docs/desktop-extensions.md)) lässt sich auch ohne konfigurierten Upstream offline öffnen, zeigt MCP-Backends für alle 6 Clients sowie Vertrauensänderungen lokaler Plugins (ohne Geheimnisse, `argv` oder lokale Quellpfade), verlangt vor Aktivieren/Deaktivieren eine Inline-Bestätigung und führt `mcp doctor --probe` nur nach Klick aus (nur Tool-Liste, keine Tool-Aufrufe). Die Übersicht ruft jede Sekunde über GET /api/status Aufgabenbudgets, Erreichbarkeit, p50/p99-Latenz und letzte Anfragen ab. Blockierte Anfragen erscheinen rot mit Begründung. Das Design folgt dem System, die Kopfzeile bietet acht Sprachen.

<table><tr>
<td width="78%"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/app-dashboard-dark.png" />
  <img src="docs/screenshots/app-dashboard-light.png" alt="Magpie-Rust Desktop v0.12.3, echte Oberfläche mit Mock-Statusdaten (kein kostenpflichtiger Live-Lauf): reversible Client-Anbindung, Failover-Verlauf, Aufgabenbudgets und lokal blockierte Anfragen." width="100%" />
</picture></td>
<td width="22%"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/phone-dark.png" />
  <img src="docs/screenshots/phone-light.png" alt="Handy-Not-Aus: neue Anfragen direkt vom Smartphone pausieren (mock.local)" width="100%" />
</picture></td>
</tr></table>

<sub>Magpie-Rust Desktop v0.12.3, echte Oberfläche mit Mock-Statusdaten (kein kostenpflichtiger Live-Lauf): reversible Client-Anbindung, Failover-Verlauf, Aufgabenbudgets und lokal blockierte Anfragen.</sub>

[Magpie-Rust Desktop v0.14.23](https://github.com/wnzai/magpie-rust/releases/tag/v0.14.23) · macOS arm64 (`.dmg`) · Windows x64 (`.msi`, `.exe`) · Linux x64 (`.AppImage`, `.deb`)

Siehe [Prüfung unter macOS](docs/deployment.md#macos-desktop-dmg). Die Windows-Installationspakete sind nicht signiert. SmartScreen kann Warnungen anzeigen.

### Lokal bauen

```sh
cargo build --release --locked
mkdir -p app/src-tauri/binaries
cp target/release/magpie-rust "app/src-tauri/binaries/magpie-rust-$(rustc -vV | sed -n 's/host: //p')"
cd app && npm ci && npx tauri build
```

`npm test` (Vitest) · `npm run screenshots` — Beide prüfen die Oberfläche ohne Fenster, die Aufnahmen nutzen Chrome im Headless-Modus mit Testdaten. In `app/src-tauri` prüft `cargo test` Initialisierung, Start, Status und Stopp der echten Binärdatei.

### `GET /api/status`

Client und `Host` müssen Loopback-Adressen verwenden, sonst folgt `403` zum Schutz vor DNS-Rebinding. Ohne Schlüssel, Inhalte, Abfrageparameter oder Modelltext. TCP-Prüfung alle 10 s, Latenz nur für weitergeleitete Anfragen, Verlauf der letzten 200.

- `version`, `uptime_s`, `config` (`listen`, `upstream`, Budgets)
- `upstream` → `reachable`, `target`, `connect_ms`, `error`
- `latency` → `samples`, `p50_ms`, `p99_ms`
- `tasks` → ID → `requests`, `input_bytes` (`used` / `limit` / `remaining`), `output_bytes`, `model_tokens`
- `recent_requests` → `method`, `path`, `status`, `duration_ms`, `blocked`, `reason`, `task`
- `providers`, `groups`, `profiles`, `active_profile`, `agent_routes`, `gate`, `usage_ledger` → Provider-Pool, Failover-Gruppen, Profile, Agenten-Routen, Handy-Schalter und Nutzungsprotokoll (nie API-Schlüssel)

<a id="help"></a>

## Fehlerbehebung

Bei 429 vermuten Clients eine Ratenbegrenzung, wiederholen Anfragen oder verbergen den Grund. Deshalb antwortet Magpie-Rust bei Ablehnung mit 400. `x-should-retry: false` · HTTP 400 / 413 / 502

| stderr / HTTP | Ursache und Lösung |
| --- | --- |
| `magpie-rust: no upstream configured. Run magpie-rust init --upstream <URL> ...` | Konfiguration fehlt. `magpie-rust init --upstream <URL>` · `MAGPIE_RUST_UPSTREAM` |
| `magpie-rust: 127.0.0.1:8787 is already in use, probably by another magpie-rust ...` | Port belegt. Beende den anderen Prozess oder ändere Port und Client-URL. `--listen 127.0.0.1:<port>` |
| `drop the trailing /v1: clients already send /v1/... paths` | Entferne das abschließende `/v1`. `--upstream` |
| `upstream_unreachable` · stderr → `502 Magpie-Rust: could not connect to the upstream ...` | Starte den Zielserver oder korrigiere die URL. Für weitere Versuche `--upstream` · `--retries 2 --max-attempts 3` |
| `413 Magpie-Rust: request body is N bytes, over the per-request limit of 33554432 ...` | Andere Routen liefern 400. Kürze den Verlauf oder erhöhe das Limit (erste Claude-Code-Anfrage ≈ 90 KB). `--max-request-bytes` ≤ 64 MiB |
| `400 Magpie-Rust: this task already used its 32 requests ...` / `... over its limit of ...` | Budget verbraucht. Verwende eine neue ID oder erhöhe die Limits. `X-Magpie-Task-Id` · `--max-task-requests` / `--max-task-input-bytes` |
| `400 Magpie-Rust: identical request #4 inside the duplicate window ...` | Vier identische Anfragen in 2 s. Prüfe die Wiederholungsschleife, erhöhe das Limit oder deaktiviere die Prüfung. `--max-identical-requests` / `--duplicate-window-ms 0` |
| `400 Magpie-Rust: X-Magpie-Task-Id must be sent once, as 1-64 characters ...` | Prüfe Wert und Anzahl der Header. `X-Magpie-Task-Id` · 1–64 · `A-Za-z0-9._-` |

<a id="performance"></a>

## Messwerte

Miss den lokalen Loopback-Weiterleitungs-Overhead direkt auf deiner eigenen Hardware und deinem Build (ohne Modelllaufzeit, Protokollbrücke, Desktop-UI oder Companion):

```sh
cargo build --release --locked
cargo run --release --locked --example overhead -- target/release/magpie-rust
```

Der Benchmark [`examples/overhead.rs`](examples/overhead.rs) startet einen sofort antwortenden lokalen HTTP-Mock im selben Prozess (~4 KiB JSON-Body mit `x-api-key` sowie einen Anthropic-SSE-Stream mit 20 Text-Deltas, jeweils als einzelner Chunk) und vergleicht Direktzugriffe mit der Weiterleitung über Magpie-Rust: 200 Aufwärm- und 2.000 sequenzielle Anfragen mit Standardwerten für Latenz sowie 32 parallele Verbindungen über 5 s mit `--duplicate-window-ms 0` für Durchsatz (der Standard-Duplikatfilter begrenzt auf 4.096 unterschiedliche Bodies pro 2-s-Fenster und liefert `duplicate_tracker_capacity`). Die Ergebnisse hängen von Hardware, Betriebssystem und Build ab.

**Historische Release-Messungen:** [v0.4.0 Lokale Messungen](docs/releases/v0.4.0.md#local-measurements) · [v0.5.0 Lokale Prüfung](docs/releases/v0.5.0.md#local-verification) · [v0.9.1 macOS-arm64-Prüfung (4.6 MiB RSS im Leerlauf)](docs/releases/v0.9.1.md#local-verification-macos-arm64)

**CLI-Größe prüfen** · Dateigrößen der macOS-arm64-CLI in Byte und gerundetes Verhältnis. Vergleiche das entpackte Programm mit der eigenständigen Magpie-Datei.

[yetone/magpie v0.1.7254](https://github.com/yetone/magpie/releases/tag/v0.1.7254) (116,520,098 B) ÷ [Magpie-Rust v0.12.7](https://github.com/wnzai/magpie-rust/releases/tag/v0.12.7) (7,045,040 B ≈ 6.7 MiB) ≈ 17× · [CLI-Größe prüfen](docs/migration.md#cli-size-check)

## Einstellungen

Priorität in absteigender Reihenfolge — CLI → `MAGPIE_RUST_*` → `$MAGPIE_RUST_CONFIG` (`~/.config/magpie-rust/magpie-rust.env`, `KEY=VALUE`) · `magpie-rust serve --help`

| Option | Umgebungsvariable | Standardwert |
| --- | --- | --- |
| `--listen` | `MAGPIE_RUST_LISTEN` | `127.0.0.1:8787` |
| `--upstream` | `MAGPIE_RUST_UPSTREAM` | erforderlich |
| `--upstream-proxy` | `MAGPIE_RUST_UPSTREAM_PROXY` | `off` (Standard: direkt; `env` für `HTTPS_PROXY`/`HTTP_PROXY`/`ALL_PROXY`/`NO_PROXY` oder `http://`/`https://`-URL, kein SOCKS, Loopback immer direkt, per `up` persistent) |
| `--max-request-bytes` | `MAGPIE_RUST_MAX_REQUEST_BYTES` | 33,554,432 (32 MiB) |
| `--max-task-requests` | `MAGPIE_RUST_MAX_TASK_REQUESTS` | 32 |
| `--max-task-input-bytes` | `MAGPIE_RUST_MAX_TASK_INPUT_BYTES` | 8,388,608 |
| `--duplicate-window-ms` | `MAGPIE_RUST_DUPLICATE_WINDOW_MS` | 2,000 (0 deaktiviert) |
| `--max-identical-requests` | `MAGPIE_RUST_MAX_IDENTICAL_REQUESTS` | 3 |
| `--max-attempts` | `MAGPIE_RUST_MAX_ATTEMPTS` | 1 |
| `--retries` | `MAGPIE_RUST_RETRIES` | 0 |

## Datenschutz und Grenzen

- Die JSON-Protokolle auf stderr (request, response_usage) enthalten weder Abfrageparameter, Inhalte, Prompts oder Modelltext noch Zugangsdaten oder ursprüngliche Aufgaben-IDs.
Verbindungsfehler, 429 oder ausdrücklich erschöpftes Kontingent (402/422) können den Wechsel auslösen. Bei unklarem POST-Ergebnis nach 5xx oder Timeout nutze --shared-idempotency mit gemeinsamem Idempotency-Key oder aktiviere --failover-on-5xx. Erneutes Senden kann Kosten verursachen.
- Die Nutzungsanalyse liest bis zu 1 MiB unkomprimiertes JSON. SSE-Ereignisse dürfen höchstens 1 MiB groß sein. Komprimiertes SSE führt zu unsupported_sse_encoding.
- HTTP → `x-magpie-estimate-bytes`, `x-magpie-limit-bytes` · `X-Magpie-Task-Id` → `x-magpie-task-requests`, `x-magpie-task-input-bytes`
- HTTP 400 → `request_bytes_exceeded`, `task_requests_exceeded`, `task_input_bytes_exceeded`, `duplicate_request`, `duplicate_tracker_capacity`
- HTTP 413 → `request_bytes_exceeded` bei Messages-, Chat-Completions- und Responses-POST
- [简体中文](README.zh-CN.md)

## Tests

```sh
cargo test --offline --locked
```

Nach Installation der Abhängigkeiten spielen lokale Tests echte Clientanfragen ohne Modell und Internetzugang nach. [`tests/gateway.rs`](tests/gateway.rs) · [`tests/clients.rs`](tests/clients.rs)

## Statische Website und Erzeugung der Grafiken

[`site/`](site/index.html) · [`languages.js`](site/languages.js) · [GitHub Pages](.github/workflows/pages.yml) · [`assets/`](assets) · [`social-preview.png`](assets/social-preview.png)

Keine externen Schriftarten, externen Skripte oder Tracker.

[Image 2.5](assets) · [`brand/`](assets/brand) · `social-preview.png` · `demo-light.gif` · `demo-dark.gif`

- `python3 scripts/brand/hero.py`
- `python3 assets/brand/src/build.py` ([assets/brand](assets/brand/README.md))
- `python3 -I scripts/brand/demo.py target/release/magpie-rust assets/demo.svg`

## Häufige Fragen (FAQ)

<details>
<summary><strong>Beschädigt oder überschreibt <code>magpie-rust connect</code> meine Claude-Code-, Codex- oder OpenCode-Konfiguration? Wie stelle ich sie wieder her?</strong></summary>

Nein. Vor jeder Änderung erstellt `magpie-rust connect` eine verlustfreie `.magpie-rust.bak`-Sicherung samt `.magpie-rust.json`-Markierung (Clients vorher schließen). `magpie-rust disconnect all` stellt die Originaldateien bytegenau wieder her oder entfernt neu angelegte Dateien. Falls du die Datei später manuell bearbeitet hast, warnt Magpie-Rust statt deine Änderungen zu überschreiben.

</details>

<details>
<summary><strong>Vermischen oder leaken die OpenAI ↔ Anthropic-Brücke oder das 503-Failover meine API-Schlüssel?</strong></summary>

Niemals. Routen im selben Protokoll reichen deinen ursprünglichen `Authorization`- oder `x-api-key`-Header unverändert an den passenden Upstream durch. Protokollübergreifende Brücken (`/bridge/v1/*`) und `503`-Failover senden die Zugangsdaten eines Anbieters **niemals** an einen anderen Anbieter und verlangen separate Schlüssel über `--anthropic-api-key` (`MAGPIE_RUST_ANTHROPIC_API_KEY`) oder `--openai-api-key` (`MAGPIE_RUST_OPENAI_API_KEY`) ausschließlich per CLI/Umgebungsvariable. Schlüssel landen nie in `magpie-rust.env`, `/api/status` oder stderr-Protokollen.

</details>

<details>
<summary><strong>Braucht der Handy-Not-Aus einen Cloud-Server oder ein Benutzerkonto?</strong></summary>

Nein, er läuft rein im lokalen LAN über HTTPS (`companion.py` auf `:9443`) mit einem vom Smartphone vertrauten lokalen Zertifikat und einem einmaligen QR-Code oder Link (24-Stunden-`HttpOnly`-Sitzung, keine Anbieter-Schlüssel auf dem Smartphone). Das Gateway selbst bleibt auf `127.0.0.1:8787` gebunden, und der Companion ist standardmäßig schreibgeschützt, solange `--control-dir` nicht ausdrücklich aktiviert wird.

</details>

<details>
<summary><strong>Warum bleibt Magpie-Rust deutlich schlanker als Magpie?</strong></summary>

Das Gateway kann die konfigurierte Modellliste liefern und den Gruppennamen durch das gewählte Modell ersetzen.

</details>

<details>
<summary><strong>Warum liefern lokale Blockierungen HTTP 400 statt 429?</strong></summary>

Claude Code, Codex und OpenCode deuten `429` als temporäres Upstream-Ratenlimit und wiederholen die Anfrage oder blenden den Grund aus. HTTP `400` mit `x-should-retry: false` stoppt die Schleife sofort und nennt den genauen Parameter zum Anpassen. Binärname (`magpie-rust`), Konfigurationsordner (`~/.config/magpie-rust/`) und `.magpie-rust.bak` sind einheitlich benannt, und ältere Installationen werden beim ersten Start automatisch migriert.

</details>

## Dokumentation

| Dokument | Inhalt |
| --- | --- |
| [Release Notes (`v0.14.23`)](docs/releases/v0.14.23.md) | Nativer MCP-Router/Hub/On-Demand/Pin/Probe, `mcp-client` + OpenWork, Desktop Extensions, optionaler Bun-Host, Ledger-Prüfungen und Upgrade/Rollback |
| [Änderungsprotokoll (`CHANGELOG`)](CHANGELOG.md) | Vollständige Versionshistorie |
| [Migrationsleitfaden](docs/migration.md) | Ausführungsmodi, Funktionsvergleich (`v0.14.11` vs `yetone/magpie v0.1.7847`), lokale Tests, Rückbau und CLI-Größenprüfung |
| [MCP-Routing & Hub](docs/mcp.md) | Stdio-Router, Client-Richtlinien, `--probe`, `pin`, [Loopback-Hub](docs/mcp-hub.md) und [On-Demand-Discovery](docs/mcp-on-demand.md) |
| [MCP-Client-Wiring & OpenWork](docs/mcp-client.md) | Konfliktfreies `mcp-client`-Wiring/Rückbau für 6 Clients (inkl. OpenWork) und optionale schreibgeschützte DeskDive-Snippets |
| [Lokale Bun-Plugins & Middleware](docs/plugin-host.md) | Optionaler Bun-Tool-Host, unabhängiges `unpack`/`update`/`rollback`, Chat-Middleware, [Anbieter-Host](docs/plugin-provider-host.md), [Worker-Wiederverwendung](docs/plugin-reuse-experiment.md) und [Original-Brücke](docs/plugin-bridge.md) |
| [Desktop-Extensions-Panel](docs/desktop-extensions.md) | Offline-Erweiterungs-UI, Inline-Bestätigung, Klick-Verbindungsprüfung und CLI-Vertrag |
| [Architektur](docs/architecture.md) | Anfragefluss, Leitplanken, Brückengrenzen und Pause-Gate |
| [Deployment-Leitfaden](docs/deployment.md) | Vorkompilierte Binärdateien, Docker Compose, Health Checks und Isolation |
| [Support-Matrix](docs/support-matrix.md) | Geprüfte Plattformen, Client-Versionen und Funktionsabdeckung |
| [Android-Signierung](mobile/android/SIGNING.md) | Offline-APK-Signierung, fixierter Zertifikats-Fingerabdruck und Prüfsummen |
| [Sicherheitsrichtlinie](SECURITY.md) | Bedrohungsmodell, Zugangsdaten-Grenzen und Meldung von Schwachstellen |
| [Beitragsleitfaden](CONTRIBUTING.md) | Entwicklungsablauf, Code-Konventionen und PR-Checkliste |

## Mitwirken & Community

Beiträge sind herzlich willkommen – ob neue Anbindungsadapter für weitere KI-Coding-Clients, zusätzliche Randfalltests für Protokollübersetzung und SSE oder Verbesserungen der 8-sprachigen Dokumentation.

Führe vor einem Pull Request bitte die lokalen Prüfungen aus:

```sh
cargo fmt --check && cargo test --locked
```

- Teile dein Setup oder diskutiere Ideen in den [GitHub Discussions](https://github.com/wnzai/magpie-rust/discussions).
- Melde Fehler oder Funktionswünsche über [GitHub Issues](https://github.com/wnzai/magpie-rust/issues).
- [Problem melden](https://github.com/wnzai/magpie-rust/issues/new?template=bug_report.yml) · [Funktion vorschlagen](https://github.com/wnzai/magpie-rust/issues/new?template=feature_request.yml) · [Offene PRs](https://github.com/wnzai/magpie-rust/pulls)
- Details zum Ablauf findest du in [`CONTRIBUTING.md`](CONTRIBUTING.md).

## Verwandte Projekte & Dank an Upstream

> Magpie-Rust ist ein unabhängiges Rust-Projekt ohne offizielle Verbindung zu [yetone/magpie](https://github.com/yetone/magpie) oder dessen Unterstützung.

Weitere Open-Source-Projekte von [@wnzai](https://github.com/wnzai):

- **[UnRattle](https://github.com/wnzai/unrattle)** ([unrattle.online](https://unrattle.online/)) — Übersetzt Anthropic Rattle (`.rt`) in Millisekunden in idiomatische Rust-Cargo-Projekte (Browser-WASM + Offline-CLI).
- **[Curtain](https://github.com/wnzai/curtain)** — Zeigt und maskiert, was Computer-Use-Agenten auf deinem Mac-Bildschirm sehen.
- **[Parachute](https://github.com/wnzai/parachute)** — Schwärzt vertrauliche Texte und Screenshots lokal vor dem Versand an die KI und erkennt versteckte Prompt-Injections.
- **[PortaPlug](https://github.com/wnzai/portaplug)** — Konvertiert und startet OpenAI/Codex-Plugins nahtlos in Claude Code, Cursor und OpenCode.

Community · [LINUX DO](https://linux.do/)

[Weitere Tools ↗](https://github.com/wnzai) · [PixelPatch](https://github.com/wnzai/pixelpatch) · [Kerf3D](https://github.com/wnzai/kerf3d)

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

### **Hilfreich? Dann lass gerne einen ⭐ Star da!**

[![Star Magpie-Rust](https://img.shields.io/github/stars/wnzai/magpie-rust?style=for-the-badge&color=2563EB&labelColor=0B0B0E&label=Star%20Magpie-Rust)](https://github.com/wnzai/magpie-rust)

<sub>MIT-Lizenz · Reines Rust · Keine Telemetrie · Unabhängiges Projekt (nicht mit yetone/magpie verbunden) · <a href="https://github.com/wnzai">@wnzai</a></sub>

</div>

## Lizenz

[MIT](LICENSE)
