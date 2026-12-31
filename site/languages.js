const translations = {
  "en": {
    "agentLead": "Paste this sentence into Claude Code, Codex or OpenCode.",
    "agentPrompt": "Install magpie-rust from github.com/wnzai/magpie-rust (via brew trust wnzai/tap && brew install wnzai/tap/magpie-rust or the verified release installer), add my providers with magpie-rust provider add, create a failover group, bind my agent with magpie-rust claude group/<name>, run magpie-rust up and magpie-rust doctor, then show magpie-rust quota without making a paid request.",
    "agentTitle": "Let your agent install it",
    "allPlatforms": "All platforms ↓",
    "androidTestBadge": "Android APK · Release-signed",
    "androidTestLink": "Download Android APK ↗",
    "androidTestNote": "Offline release-signed APK (not a Play Store listing). Verify its .sha256 and pinned certificate fingerprint before sideloading, or use the LAN PWA.",
    "archControl": "Desktop Tray / Android Companion (LAN HTTPS)",
    "archGate": "Pause / Resume Gate (magpie-rust.gate · HTTP 503)",
    "archGateway": "Magpie-Rust (127.0.0.1:8787 · Budgets + Anti-loop + OpenAI ↔ Anthropic)",
    "archUpstream": "Primary / Backup Upstream APIs",
    "architecture": "Architecture",
    "artifacts": "On macOS, first compare the DMG’s SHA-256 with SHA256SUMS.txt from the same release. The DMG is unsigned. After mounting it, run codesign --verify --deep --strict on the .app inside. The app and its two executables have ad-hoc signatures, with no Apple Developer ID signature or notarization. These signatures cannot prove developer identity or guarantee Gatekeeper approval.",
    "b2Desc": "Add API-key accounts or local models, build flat routing groups, bind supported CLIs, save profiles, and inspect usage. The ledger automatically compresses older requests and keeps a backup.",
    "b2Tag": "CLI WORKFLOW",
    "b2Title": "Focused local gateway commands.",
    "b4Desc": "Repeated identical requests inside the duplicate window and tasks exceeding X-Magpie-Task-Id request or byte limits are rejected locally with HTTP 400 (x-should-retry: false) before reaching an upstream. With the optional LAN HTTPS companion, tapping PAUSE rejects new requests with HTTP 503 while in-flight turns finish.",
    "b4Tag": "LOCAL GUARDRAILS & LAN PAUSE GATE",
    "b4Title": "Stop duplicate loops at HTTP 400. Pause new traffic over LAN at HTTP 503.",
    "bridgeDesc": "Same-protocol routes pass through unchanged. Explicit /bridge/v1/* routes translate Messages ↔ Chat and Responses → Messages with credential isolation and default-off 5xx POST replay.",
    "bridgeTitle": "OpenAI ↔ Anthropic & default-off 503 replay",
    "budget": "Budget limits",
    "cAgents": "Agents → provider/model",
    "cAgentsHint": "click to switch",
    "cBreakerHint": "Press it. New requests get HTTP 503 locally; in-flight turns finish.",
    "cBudget": "TASK BUDGET · refactor-42",
    "cLog503Client": "503 returned · backup received 0 requests",
    "cLog503Skip": "ambiguous_5xx_post · paid POST not replayed",
    "cLogBind": "bound to {route}",
    "cLogBridged": "bridged {from} → {to}",
    "cLogBudget": "task_requests_exceeded · blocked locally",
    "cLogDup": "duplicate_request · loop blocked locally",
    "cLogFailover": "failover → {to}",
    "cLogLimited": "rate limited · trying next account",
    "cLogPauseOn": "phone breaker engaged · in-flight turns finish",
    "cLogPaused": "paused · blocked locally, upstream not called",
    "cLogProfile": "profile {profile} active · all agents rebound",
    "cLogReset": "simulation reset",
    "cLogResume": "resumed · forwarding again",
    "cLogRouted": "routed to {route}",
    "cLoop": "Simulate loop ×4",
    "cPause": "Phone breaker: pause",
    "cPaused": "❚❚ Paused",
    "cPoolStat": "503 POST replay",
    "cQuota": "Quota · tokens",
    "cReset": "Reset",
    "cResume": "Resume",
    "cRunning": "● Running",
    "cSend": "Send request",
    "cSim429": "Simulate 429",
    "cSim503": "Simulate 503",
    "caps": "Limit body bytes per request and total bytes and requests per X-Magpie-Task-Id. HTTP 400 names the flag to change in error.message and includes reason, estimate and limit.",
    "chg0127Body": "Cleans up orphaned `live-gateways/` entries and stale lease files after `SIGKILL` across `up`, `down`, `status`, `doctor`, and `quota` on Unix and Windows; auto-discovers `~/.config/opencode/opencode.jsonc` without `OPENCODE_CONFIG` (with byte-for-byte restore on `disconnect`) and fixes the APK `SHA256SUMS.txt` upload race; hardens OAuth singleflight token refresh, hybrid failover, and subscription refresh-health visibility.",
    "chg0127Title": "Previous patch · v0.14.9",
    "chg0130Body": "Bounded Codex Responses decoding, Antigravity tool-result preservation, opt-in account quota display, WebSocket probe handling, provider registry routing, and the dashboard patch fixes in v0.14.13.",
    "chg0130Title": "What changed in v0.14.13",
    "cliKeyOnly": "unset (CLI/env only)",
    "cmpColDecision": "Migration decision (vs yetone/magpie v0.1.7847)",
    "cmpColStatus": "Status",
    "cmpColWorkflow": "Workflow",
    "cmpRefLink": "Upstream reference (v0.1.7847)",
    "cmpTableLabel": "Comparison table",
    "cmpScrollHint": "Swipe horizontally to compare columns",
    "cmpTestLink": "Migration test suite",
    "companion": "Optional LAN HTTPS companion for monitoring status and toggling the local pause gate from your phone. Offline mode keeps the interface only.",
    "contribBody": "Track released changes, report bugs or compatibility gaps, review open pull requests, and check the contributor guide before submitting patches.",
    "contribTag": "COMMUNITY · PR & ISSUES",
    "contribTitle": "Issues, PRs, and contributions",
    "copied": "Copied",
    "copiedLink": "✓ Link copied",
    "copyInstall": "Copy",
    "copyPrompt": "Copy prompt",
    "copyReleaseLink": "Copy desktop link",
    "custom": "Custom Codex provider",
    "default": "Default",
    "demoBadge": "SIMULATED IN BROWSER · MOCK DATA ONLY · NO LOCAL CONNECTION",
    "demoTag": "SIMULATED",
    "desktopMockCaption": "Sample desktop dashboard · local mock data",
    "desktopStartSub": "Pick your OS to download Magpie-Rust Desktop v0.14.13 or use the CLI. Verify the gateway locally before connecting clients.",
    "desktopStartTitle": "Install for your system, then confirm it is running",
    "desktopText": "Start and stop the same magpie-rust binary with Tauri 2, write settings as with magpie-rust init, copy client commands and edit budgets and the duplicate window. The dashboard polls GET /api/status every second for task budgets, connectivity, p50/p99 latency and recent requests. Blocked requests appear with reasons. The offline-first Extensions tab inspects MCP backends and local plugin trust state with inline-confirmed toggles and explicit read-only connection checks. The app follows the system theme and offers eight languages in the header.",
    "disabled": "2,000 (0 disables)",
    "dlAndroid": "LAN companion · release-signed .apk",
    "dlTitle": "Download v0.14.13",
    "dockerText": "Compose binds only to host loopback (127.0.0.1:8787). Choose an upstream reachable from the container. Add authentication and TLS before exposing the gateway beyond localhost.",
    "duplicates": "Duplicate blocking",
    "encoding": "Uncompressed data only for usage parsing (first 1 MiB of JSON). SSE events must not exceed 1 MiB. Compressed SSE returns unsupported_sse_encoding.",
    "env": "Environment variable",
    "exCase429": "Backup `p2/m2` answers `200` with header `x-magpie-provider: p2`. Note: switching to a paid fallback in live use can incur charges.",
    "exCase503": "Client receives `503` (with `x-magpie-failover-skipped`) and backup `p2/m2` receives 0 requests. 5xx POST replay stays off unless you opt in with `--shared-idempotency` + `Idempotency-Key` or `--failover-on-5xx`.",
    "exLead": "See how the real gateway handles 429 vs 503 against local mock servers, and know exactly what a single-client trial writes and reverts.",
    "exMockDesc": "In the integration test below, `POST /v1/messages` with model `group/safe-g` goes first to `p1/m1` against local mock upstreams (not live billing):",
    "exMockTag": "REAL GATEWAY · LOCAL MOCK PROVIDERS",
    "exMockTitle": "429 tries a backup. 503 does not replay paid POST by default.",
    "exRevDesc": "Close Claude Code first. Preview with `--dry-run --no-logins` and inspect warnings. Without `--no-logins`, `import-magpie` can also copy supported logins from `logins.json`.",
    "exRevRevert": "**Reversible scope:** `magpie-rust disconnect claude` only restores the backed-up client config (`.magpie-rust.bak`) or removes a newly created client file; reconcile later manual edits first. Run `magpie-rust down` optionally only if you started the gateway for this trial and no other client is using it. Your existing `~/.config/magpie-rust/magpie.json` registry stays intact — remove only newly added entries from this trial if needed.",
    "exRevTag": "TRY ONE CLIENT · REVERSIBLE SCOPE",
    "exRevTitle": "Preview first, bind one client, and know what disconnect reverts.",
    "exSimBoundary": "The browser console above and the desktop GIF below are simulated with mock data only and make no live provider calls.",
    "exTitle": "429 failover, 503 paid-POST safety & reversible trial",
    "extBoundMoreSummary": "More technical boundaries (OpenWork scope, SSE limits, unsupported features)",
    "extBoundTag": "CONFLICTS · CONFIRMATION · COEXISTENCE",
    "extBoundTitle": "Key boundaries before you connect",
    "extCopyConnect": "Copy connect",
    "extCopyDisable": "Copy disable",
    "extCopyDisconnect": "Copy disconnect",
    "extCopyEnable": "Copy enable",
    "extCopyInspect": "Copy inspect",
    "extCopyPreview": "Copy preview",
    "extCopyRollback": "Copy rollback",
    "extCopyTrust": "Copy trust",
    "extCopyUpdate": "Copy update",
    "extLead": "Short, step-separated templates with replaceable paths. This static page never accesses your computer, loads external runtimes, or runs commands — inspect and substitute your paths in your terminal.",
    "extMcpDesc": "Pick a client below. `--home /abs/path/demo` isolates Magpie-Rust’s own `mcp.json`; `--project` targets one workspace without touching global client files (`--global` opt-in only) and never enables tool auto-approval.",
    "extMcpDisconnectTitle": "Disconnect (removes only \"magpie-rust\", preserves other servers & comments)",
    "extMcpMoreSummary": "Check status / probe catalog & Disconnect (separate actions)",
    "extMcpRegisterTitle": "1. Register the backend in Magpie-Rust’s mcp.json",
    "extCopyRegister": "Copy registration",
    "extMcpStep1": "2. Preview client changes without writing",
    "extMcpStatusTitle": "Show the client configuration status",
    "extCopyStatus": "Copy status",
    "extMcpCheckTitle": "Start local to list tools without calling them",
    "extCopyCheck": "Copy probe",
    "extMcpStep2": "3. Connect after checking the preview",
    "extMcpTag": "MCP CLIENT BINDING · PURE RUST (NO BUN NEEDED)",
    "extMcpTitle": "Choose a client: preview first, then connect separately",
    "extNoteClaude": "**Approval & scope:** Project `.mcp.json` stays `Pending approval` in Claude Code — `enableAllProjectMcpServers` is never set. Separate from `~/.claude/settings.json`.",
    "extNoteCodex": "**Approval & scope:** Project `.codex/config.toml` loads only after you mark the project trusted in Codex (`approval_policy` and `sandbox_mode` are never set). Preserves `#` comments in `args`.",
    "extNoteCursor": "**Approval & scope:** Preserves Cursor’s default per-tool confirmation prompts. `disconnect` retains `\"mcpServers\": {}` in pre-existing or edited files.",
    "extNoteGemini": "**Approval & scope:** `trust` is omitted so Gemini CLI prompts per tool, and alias `magpie-rust` avoids `_` for policy parsing. If global `~/.gemini/settings.json` has an active `.magpie-rust.json` proxy marker, use `--project`.",
    "extNoteOpencode": "**Conflict & approval:** Uses OpenCode v2 nested `mcp.servers[\"magpie-rust\"]` and never sets `permission: \"allow\"`. Shares `<DIR>/opencode.jsonc` with OpenWork (flat `mcp.<name>`) — do not mix both in one directory (`all --project` blocks the conflict).",
    "extNoteOpenwork": "**OpenWork scope, conflict & confirmation:** OpenWork requires `--project <WORKSPACE>` as the client target (`--home` alone or `--global` is unsupported; global `--home /abs/path/demo` only isolates Magpie-Rust’s `mcp.json`). Rejects UTF-8 BOM, never edits `runtime.sqlite`, and collides with OpenCode v2 `mcp.servers` on `opencode.jsonc`. After connecting, click **Reload engine** and confirm each tool individually.",
    "extPlugDesc": "Core gateway and MCP routing need **zero Bun**. Install Bun separately only for local JS/TS plugins (runs with your OS user privileges, no sandbox). Keep each step separate — never blind-pipe `inspect` into `trust`.",
    "extPlugDisableTitle": "Disable plugin (keeps source directory intact)",
    "extPlugMoreSummary": "Switch version, roll back, or disable (separate actions)",
    "extPlugNote": "`update` and `rollback` print a review digest first (`--json`), then require manual `--accept REVIEW` and re-`enable` (invalidating old sessions). `disable`/`uninstall` stop new calls without deleting source files. For npm tarballs, verify SHA-512 first with `plugin host unpack`.",
    "extPlugRollbackTitle": "Preview one-step rollback (read-only)",
    "extPlugStep1": "1. Inspect source (read-only; never runs JS)",
    "extPlugStep2": "2. Manually trust after reviewing code & digest (stays disabled)",
    "extPlugStep3": "3. Enable & expose to the selected MCP client",
    "extPlugTag": "LOCAL BUN PLUGINS · BUN ONLY ON DEMAND",
    "extPlugTitle": "Inspect, manually trust by SHA-256, then enable",
    "extPlugUpdateTitle": "Preview version update (read-only)",
    "extRuleBun": "**Bun only on demand & SSE hooks:** Pure Rust covers the gateway, `mcp serve`, optional `mcp hub`, `--on-demand`, `mcp-client`, and native `block-patterns`. Local Bun adds reviewed MCP tools, loopback Chat providers (`plugin host serve`), offline `check-middleware`, and explicit single-model loopback `POST /v1/chat/completions` middleware (off by default: buffered `request`/`response`/`both` text JSON, or a separate SSE `event` hook rewriting `choices[].delta.content` text deltas only).",
    "extRuleCoexist": "**Coexists with original Magpie:** Start plugin host login and then plugin host serve --oauth for local plugin sign-in. Keep `yetone/magpie` on its own loopback port (e.g. `127.0.0.1:3425`) for Library or unsupported hooks, and bridge selected Chat/SSE models via `plugin add`. Use `--home` to isolate Magpie-Rust’s registry; `mcp-client` refuses global edits when an active `.magpie-rust.json` proxy marker exists.",
    "extRuleConfirm": "**Per-tool confirmation & MCP Hub SSE:** `mcp-client` never writes `trust: true`, `permission: \"allow\"`, `approval_policy`, or `enableAllProjectMcpServers`. `--on-demand` `find_tools` never executes tools; `mcp hub --on-demand` streams `notifications/tools/list_changed` over GET SSE (1 stream/session, no event replay, no progress forwarding, no resource subscriptions, no MCP OAuth).",
    "extRuleConflict": "**OpenWork vs OpenCode conflict & confirmation:** Both use `opencode.jsonc`, but OpenWork uses flat `mcp.<name>` (UTF-8 no BOM) while OpenCode v2 uses nested `mcp.servers.<name>`. `mcp-client` rejects mixing (`all --project` blocks collisions) and never writes auto-approve flags — every tool call still requires client per-tool confirmation.",
    "extRuleOpenworkScope": "**OpenWork --project vs Magpie-Rust --home:** OpenWork always requires `--project <WORKSPACE>` as the client target (`--home` alone or `--global` is unsupported); passing `--home /abs/path/demo` before `mcp-client` only isolates Magpie-Rust’s own `mcp.json`. Never touches `runtime.sqlite`; click **Reload engine** after connecting.",
    "extRuleSseLimit": "**Gateway SSE hook & plugin limits:** `--middleware-hook event` cannot filter/drop events, rewrite choice index/finish reason/tool args, handle non-text content/other protocols, or combine with `request` hooks. Outside scope: auto-downloads, Library/skill sync, runtime UI pages, custom agent adapters, multi-route/account/usage JS hooks, and cloud sync.",
    "extTargetClaude": "Client target: <DIR>/.mcp.json (--project) · or <HOME>/.claude.json (--home / --global)",
    "extTargetCodex": "Client target: <DIR>/.codex/config.toml (--project) · or <HOME>/.codex/config.toml (--home / --global)",
    "extTargetCursor": "Client target: <DIR>/.cursor/mcp.json (--project) · or <HOME>/.cursor/mcp.json (--home / --global)",
    "extTargetGemini": "Client target: <DIR>/.gemini/settings.json (--project) · or <HOME>/.gemini/settings.json (--home / --global)",
    "extTargetOpencode": "Client target: <DIR>/opencode.jsonc (v2 mcp.servers) · or <HOME>/.config/opencode/opencode.jsonc",
    "extTargetOpenwork": "Client target: <WORKSPACE>/opencode.jsonc (--project required; flat mcp.<name>, UTF-8 no BOM)",
    "extTitle": "Local plugins & MCP quick start",
    "features": "Features",
    "flag": "Option",
    "focus": "Why a smaller scope than Magpie?",
    "footer": "Independent open-source project; not affiliated with or endorsed by yetone/magpie. No external fonts, trackers, or third-party scripts.",
    "guide": "Deployment",
    "headline": "Tries a backup on HTTP 429, keeps 503 POST replay off by default, and adds pure-Rust MCP routing plus opt-in local Bun plugins. Start plugin host login first, then run plugin host serve --oauth to read the saved session; Library sync and intent routing remain separate compatibility areas.",
    "health": "GET /healthz returns 200 ok when the gateway is running. It does not test the upstream or credentials.",
    "heroValue": "One local Rust gateway for Claude Code, Codex, OpenCode, and Gemini CLI — unifying API keys, local models, and supported OAuth logins. Edit one provider in Desktop or with provider update.",
    "install": "Install",
    "installer": "Install via Homebrew (brew trust wnzai/tap && brew install wnzai/tap/magpie-rust) or the script (verifies v0.14.13 .sha256 into ~/.local/bin).",
    "intro": "Magpie-Rust is an independent Rust local gateway (not affiliated with yetone/magpie) for Claude Code, Codex, OpenCode, and Gemini CLI using API keys, local models, or supported OAuth logins, with 429 backup failover and default-off 503 POST replay.",
    "keys": "Only configure trusted destinations. Each attempted server receives the original body and Authorization or x-api-key. No telemetry.",
    "language": "Language",
    "limits": "Memory resets on restart. Maximum 4096 tasks and 4096 active digests. No built-in client authentication or load balancing.",
    "linkChangelog": "Full CHANGELOG",
    "linkContribute": "Contribute",
    "linkDiscussions": "Discussions",
    "linkIssues": "Open Issues",
    "linkPrs": "Open PRs",
    "linkReleaseNotes": "v0.14.13 Release Notes",
    "linkReleaseNotesPrev": "v0.14.9 Release Notes",
    "linkReportBug": "Report Bug",
    "linkRequestFeat": "Request Feature",
    "logs": "JSON logs on stderr (request, response_usage) omit query strings, bodies, prompts, model text, credentials and raw task IDs.",
    "mRowClientPlugins": "Client plugins",
    "mRowClientPluginsDesc": "No Library sync for Claude plugins or Pi packages, and no automatic plugin downloads. Manage client-side extensions separately or coexist with original Magpie.",
    "mRowClients": "Client setup",
    "mRowClientsDesc": "Gateway proxy adapters cover Claude Code, Codex, OpenCode, and Gemini CLI; mcp-client also binds OpenWork and Cursor (6 clients total, isolated by default). Keep original Magpie for Pi and other agent adapters.",
    "mRowExt": "Plugin tools & extensions",
    "mRowExtDesc": "Opt-in local Bun plugin host (`plugin host inspect`/`trust`/`enable`/`mcp`, plus `update`/`rollback`) exposes reviewed JS/TS tools over MCP stdio (Bun only on demand; runs with OS user privileges, no sandbox). Keep original Magpie for runtime UI pages, custom agent adapters, shared JS sessions, or background services.",
    "mRowGroups": "Group routing",
    "mRowGroupsDesc": "Rebuild flat groups manually: map `order` to `failover` and `rotate` to `round-robin`, and check `usage` and `pace` settings. No `smart`, nested groups, or intent classifier.",
    "mRowKeys": "API keys & models",
    "mRowKeysDesc": "Import supported Anthropic Messages, OpenAI Chat, and Responses providers, key pools, model lists, and `quotaGroups` via `import-magpie`. Inspect skipped entries. Edit one provider in Desktop or with `provider update`.",
    "mRowMcp": "MCP & Library",
    "mRowMcpDesc": "Built-in pure-Rust MCP stdio router (`mcp serve`), optional authenticated loopback MCP Hub (`mcp hub`, opt-in `--share-stateless`), `--on-demand` discovery, active `mcp doctor --probe` & `mcp pin`, 6-client `mcp-client`, and Desktop Extensions tab (no Bun needed). Keep original Magpie for Library/shared skills, MCP OAuth, event replay, or resource subscriptions.",
    "mRowMiddleware": "Gateway middleware",
    "mRowMiddlewareDesc": "Native `block-patterns` (`guard on rules.json`) runs in pure Rust without Bun. Opt-in local Bun middleware supports offline `plugin host check-middleware` (`onRequest`/`onProvider`/`onEvent`/`onResponse`) and explicit single-model loopback Chat hooks (off by default: buffered `request`/`response`/`both` text JSON, or a separate SSE `event` hook for `choices[].delta.content` text deltas only — no event filtering/dropping or combined `request` hook). Keep Magpie for multi-protocol/multi-route JS hooks or account/usage hooks.",
    "mRowOAuth": "OAuth & logins",
    "mRowOAuthDesc": "Import Codex, Claude, or Gemini credentials (`auth import` or `import-magpie`; pass `--no-logins` to skip). Check model and protocol. Use plugin host login then plugin host serve --oauth for local plugin logins; Copilot remains separate.",
    "mRowProvPlugins": "Provider plugins",
    "mRowProvPluginsDesc": "Opt-in local Bun provider host (`plugin host serve`, Bun only on demand) serves explicitly inspected & SHA-256-trusted OpenAI-compatible Chat Completions and SSE plugins. Use local plugin OAuth with plugin host login and plugin host serve --oauth; original Magpie remains available for pi packages or non-Chat SDKs.",
    "mRowShare": "Sharing & sync",
    "mRowShareDesc": "LAN caller keys support daily token and monthly USD caps. Keep original Magpie for remote configuration and WebDAV or S3 sync.",
    "mock": "Simulated recording against a local mock server",
    "navChanges": "Changes",
    "navCompare": "Migration",
    "navDemo": "Demo",
    "navDownload": "Download",
    "navExample": "429 & 503",
    "navExtensions": "Plugins & MCP",
    "noPcBody": "Try the safe Pause & Resume demo below right now, or copy the desktop release link to open on macOS, Windows or Linux.",
    "noPcTitle": "No computer with Magpie-Rust yet?",
    "oauthMockCaption": "Sample redacted OAuth states · mock data only",
    "offline": "Offline demo",
    "osDetected": "Recommended for your OS",
    "osDetectedUnknown": "All platforms",
    "osDownloadAndroid": "Download Android APK (v0.14.13)",
    "osDownloadIos": "Pair over LAN HTTPS (PWA)",
    "osDownloadLinux": "Download for Linux x64 (.AppImage)",
    "osDownloadMac": "Download for macOS arm64 (.dmg)",
    "osDownloadUnknown": "Choose your platform (v0.14.13)",
    "osDownloadWin": "Download for Windows x64 (.msi)",
    "osMetaAndroid": "Signed Android LAN companion APK (requires a desktop gateway running on macOS, Windows, or Linux). Verify .sha256 before sideloading.",
    "osMetaIos": "iOS uses the LAN HTTPS companion PWA (no App Store app; requires a desktop gateway running on macOS, Windows, or Linux).",
    "osMetaLinux": "v0.14.13 AppImage (.deb and CLI .tar.gz also on Releases) · Verify SHA256SUMS.txt.",
    "osMetaMac": "Check the DMG against SHA256SUMS.txt first. The DMG is unsigned. The .app inside has only an ad-hoc signature, without Apple Developer ID signing or notarization. It cannot prove developer identity. Gatekeeper may block launch.",
    "osMetaUnknown": "Select macOS, Windows, Linux, or Android below and verify SHA256SUMS.txt before installing.",
    "osMetaWin": "v0.14.13 unsigned installer (.exe and CLI .zip also on Releases) · Verify with Get-FileHash.",
    "pageTitle": "Magpie-Rust · Independent Rust gateway for coding CLIs",
    "phoneBadge": "PWA · LAN HTTPS",
    "phoneMockCaption": "Sample companion UI · mock.local",
    "phoneStep1Body": "Run companion.py on the same computer over HTTPS (:9443) with a certificate trusted by this phone and your private LAN IP in its SAN.",
    "phoneStep1Title": "Trusted HTTPS on LAN",
    "phoneStep2Body": "Scan the terminal QR within 120 seconds (or paste the HTTPS link once). No provider key is inside; it creates one 24-hour HttpOnly session.",
    "phoneStep2Title": "One-time link or QR",
    "phoneStep3Body": "Read-only by default. To pause or resume from your phone, start both the gateway and companion with the same --control-dir.",
    "phoneStep3Title": "Optional controls",
    "phoneSub": "Keep the gateway on 127.0.0.1. Pair this phone over your trusted local network with three real prerequisites.",
    "phoneTitle": "Pair with your installed gateway",
    "platforms": "Supported platforms",
    "privacy": "Privacy and limits",
    "ps1Desc": "Opt in with magpie-rust privacy on. API keys, private keys, tokens, emails, and checksum-valid card or ID numbers map to stable {{API_KEY_xxxx}} placeholders and restore across JSON, SSE, and cross-protocol tool calls. Originals stay in process memory only.",
    "ps1Tag": "IN-MEMORY REDACTION",
    "ps1Title": "Mask secrets before they leave your machine.",
    "ps2Desc": "Off by default (127.0.0.1 only). Run share on and issue SHA-256 hashed caller keys with per-caller daily token, monthly USD, and model caps. Missing or invalid keys get HTTP 401; exhausted caps get HTTP 429 with reset time. Remote config and WebDAV/S3 sync remain in original Magpie.",
    "ps2Tag": "LAN SHARING + CALLER QUOTAS",
    "ps2Title": "Share on your LAN without handing out provider keys.",
    "psLead": "Keep secrets strictly in RAM, share one gateway across your LAN with per-caller quotas, and drain expiring accounts first with pace routing.",
    "psTitle": "Privacy & Sharing",
    "release": "Releases",
    "required": "required",
    "retry": "Backups are tried in order on connection failure, HTTP 429 or explicit quota exhaustion (402/422) by default. Ambiguous POST 5xx/timeouts require --shared-idempotency + Idempotency-Key or --failover-on-5xx. Not retried after streaming starts or on an empty HTTP 200.",
    "scene429": "429 Backup Failover",
    "scene503": "503 No POST Replay",
    "sceneBridge": "Cross-Protocol Bridge",
    "sceneLoop": "Loop Blocked",
    "scenePause": "Phone Pause Gate",
    "scope": "Magpie-Rust focuses on local routing, flat failover groups, protocol bridging, budgets, and LAN pause controls, plus built-in pure-Rust MCP routing/Hub and opt-in local Bun plugin hosting (Bun only needed on demand). It supports local plugin OAuth through plugin host login and plugin host serve --oauth; it intentionally omits Library/skill sync, runtime UI pages, intent routing, and cloud sync — and coexists with original yetone/magpie.",
    "scopeCanBadge": "MIGRATABLE",
    "scopeCanBody": "`import-magpie` imports supported Anthropic Messages, OpenAI Chat, and Responses providers, multi-key pools, model lists, and `quotaGroups` (with optional `--no-logins` to skip OAuth tokens).",
    "scopeCanTitle": "Import supported providers & keys",
    "scopeKeepBadge": "KEEP / COEXIST",
    "scopeKeepBody": "Keep or run original `yetone/magpie` alongside for auto-updates, Library client-plugin or shared-skill sync, runtime UI pages and custom agent adapters, Copilot login, `smart`/nested/intent routing, and WebDAV/S3 sync.",
    "scopeKeepTitle": "Plugin sign-in, Library, Copilot & sync",
    "scopeManualBadge": "MANUAL / PARTIAL",
    "scopeManualBody": "Rebuild flat routing groups (`order` → `failover`, `rotate` → `round-robin`; check `usage`/`pace`). Supports Codex/Claude/Gemini OAuth, 6-client `mcp-client` and MCP stdio/Hub routing, plus opt-in local Bun plugin tools, Chat provider host, and loopback Chat middleware (Bun only needed on demand).",
    "scopeManualTitle": "Groups, OAuth, MCP & local Bun plugins",
    "seeDesktopSteps": "See desktop steps",
    "skip": "Skip to content",
    "source": "Build from source with stable Rust and Cargo",
    "stKeep": "Keep Magpie",
    "stManual": "Manual / Partial",
    "stMigratable": "Migratable",
    "starBannerBody": "Magpie-Rust is MIT licensed and developed independently — not affiliated with or endorsed by yetone/magpie. Check open PRs, report issues, or contribute.",
    "starBannerTitle": "Inspect the code or open an issue",
    "starCta": "Star",
    "starHero": "Star on GitHub",
    "startTitle": "Get running in a minute",
    "stream": "JSON and SSE keep their byte order. A tool_calls finish without tool deltas or a lost upstream connection ends the stream with an error. Streams are not retried once started.",
    "tabDashboard": "Dashboard",
    "tabDesktop": "Desktop · Install",
    "tabPhone": "Phone · Pair",
    "tabSetup": "Connect clients",
    "tests": "Local tests replay real client requests without a model or internet once dependencies are installed.",
    "themeToggle": "Toggle dark mode",
    "troubleCertBody": "The phone must trust the CA that signed the cert, and the cert SAN must include the computer’s private IPv4 address (RFC 1918). Verify you are on the same LAN and retry.",
    "troubleCertBtn": "HTTPS / Certificate blocked",
    "troubleCertHead": "Certificate untrusted or LAN IP mismatch",
    "troubleControlBody": "Pause/Resume stay hidden unless both magpie-rust serve and companion.py use the same --control-dir. If Control unconfirmed (503) appears, stop companion.py, reset magpie-rust.gate to \"active 0\", and restart.",
    "troubleControlBtn": "No Pause / Unconfirmed",
    "troubleControlHead": "Read-only mode or gate file unconfirmed",
    "troubleExpiredBody": "Each QR fragment works once within 120 seconds. Restart companion.py on the computer to print a fresh QR, and avoid opening the link in a second browser first.",
    "troubleExpiredBtn": "QR expired / Pair again",
    "troubleExpiredHead": "One-time link expired or already used",
    "troubleTitle": "Pairing or control failed? Pick what you see:",
    "tryDemoCta": "Try simulated demo",
    "unofficialBadge": "INDEPENDENT · UNOFFICIAL",
    "unofficialNotice": "Not affiliated with or endorsed by",
    "usage": "Budgets count requests and body bytes. Output bytes and reported tokens are statistics only. Usage estimates do not represent a bill or guaranteed savings.",
    "v011ChDesktop": "Desktop macOS",
    "v011ChScript": "CLI Script",
    "v011ChWin": "Windows ZIP",
    "v011HybridDesc": "Place supported OAuth providers ahead of API-key providers in one routing group. On 429, quota exhaustion, or refresh failure, traffic can switch to your backup API key with x-magpie-provider attribution (paid backups can incur charges).",
    "v011HybridTag": "HYBRID FAILOVER · SUB → API",
    "v011HybridTitle": "Try subscription quota first, fall back to API keys on 429.",
    "v011Lead": "Import local Codex, Claude, or Gemini CLI credentials in Rust, place them ahead of API-key fallbacks in a routing group, and inspect channel-specific upgrade commands.",
    "v011MetaExpired": "API fallback active · magpie-rust auth import gemini",
    "v011MetaExpiring": "Proactive single-flight refresh",
    "v011MetaValid": "expires in 2h · Auto-refresh ready",
    "v011OAuthDesc": "Import signed-in CLI credentials into ~/.config/magpie-rust/magpie.json (mode 0600 on Unix). Tokens, emails, and account IDs are omitted from stdout, stderr, logs, --json, and /api/status. Near-expiry and 401 refreshes serialize behind a per-provider async lock. Use plugin host login then plugin host serve --oauth for local plugin logins; Copilot remains separate.",
    "v011OAuthTag": "SUPPORTED OAUTH CREDENTIALS · REDACTED STATUS",
    "v011OAuthTitle": "Proactive expiry & single-flight 401 refresh for Codex, Claude, and Gemini.",
    "v011StateExpired": "Expired",
    "v011StateExpiring": "Expiring soon",
    "v011StateValid": "Valid",
    "v011Title": "Supported OAuth import, hybrid failover & channel upgrades",
    "v011UpgradeDesc": "Checks stable releases every 24 h without telemetry, does not install silently, and leaves ~/.config/magpie-rust intact. After upgrading, run magpie-rust down && magpie-rust up if an older daemon is still running.",
    "v011UpgradeNote": "Run magpie-rust update anytime to inspect your detected channel; disable background checks with MAGPIE_RUST_NO_UPDATE_CHECK=1.",
    "v011UpgradeTag": "CHANNEL-AWARE UPGRADES · NON-SILENT",
    "v011UpgradeTitle": "magpie-rust update detects your install channel and prints the exact command.",
    "verified": "Local measurements",
    "verifiedDetail": "v0.14.2 macOS arm64 local baseline carried forward through v0.14.13: CLI 7.78 MiB (8,154,656 B), idle RSS 5.4 MiB (12.3 MiB loaded), Apple M5 loopback mock JSON p50 +62 µs, SSE p50 +78 µs · historical local DMG measurement 7.79 MiB (8,168,253 B), not a public release artifact; public release DMG size varies by release.",
    "verifyStep1Body": "After opening Magpie-Rust Desktop, confirm the top badge shows Running on 127.0.0.1:8787. Closing the window keeps the tray menu active.",
    "verifyStep1Title": "Desktop window & tray",
    "verifyStep2Body": "Run curl http://127.0.0.1:8787/healthz — 200 ok confirms the local gateway is listening (it does not call your upstream).",
    "verifyStep2Title": "Check /healthz",
    "verifyStep3Body": "Verify port reachability, TCP latency, stale daemon checks, and Claude Code, Codex, OpenCode, or Gemini CLI wiring before starting agent tasks.",
    "verifyStep3Title": "Run magpie-rust doctor",
    "whyLead": "Compare against yetone/magpie v0.1.7847 before switching. Magpie-Rust now covers pure-Rust MCP routing and opt-in local Bun plugins, while supporting local plugin OAuth with plugin host login followed by plugin host serve --oauth; Library sync, Copilot, and intent routing remain separate compatibility areas.",
    "whyTitle": "What carries over from Magpie?",
    "window": "Repeated requests with the same method, path, query, credentials, task and body beyond the window’s allowance are rejected before forwarding (duplicate_request).",
    "windows": "Download the ZIP and .sha256, then verify with Get-FileHash.",
    "wiring": "Desktop and the CLI use the same endpoint overrides. Close clients first. Connect backs up each file to .magpie-rust.bak and writes a .magpie-rust.json marker. Disconnect restores the backed-up client file or removes a newly created file; reconcile manual edits first. The imported provider registry stays in ~/.config/magpie-rust/magpie.json. Use --home DIR for an isolated setup.",
    "wizardTitle": "Set up Magpie-Rust"
  },
  "zh-CN": {
    "agentLead": "把这句话粘贴给 Claude Code、Codex 或 OpenCode。",
    "agentPrompt": "从 github.com/wnzai/magpie-rust 安装 magpie-rust（用 brew trust wnzai/tap && brew install wnzai/tap/magpie-rust 或带 checksum 校验的安装脚本），用 magpie-rust provider add 添加我的 Provider，创建一个故障转移组，用 magpie-rust claude group/<name> 绑定我的 Agent，运行 magpie-rust up 和 magpie-rust doctor，最后在不产生付费请求的前提下展示 magpie-rust quota。",
    "agentTitle": "让 AI Agent 替你安装",
    "allPlatforms": "全部平台 ↓",
    "androidTestBadge": "Android APK · 正式离线签名",
    "androidTestLink": "下载 Android APK ↗",
    "androidTestNote": "本地离线固定密钥签名 APK（非应用商店上架）。侧载前请核对 .sha256 与固定公钥指纹，或直接使用局域网 PWA。",
    "archControl": "桌面托盘 / Android 手机（局域网 HTTPS）",
    "archGate": "暂停 / 恢复门控（magpie-rust.gate · HTTP 503）",
    "archGateway": "Magpie-Rust 本地网关（127.0.0.1:8787 · 预算限流 + 重复拦截 + 双向协议转换）",
    "archUpstream": "主 / 备上游 API",
    "architecture": "架构",
    "artifacts": "在 macOS 上，先对照同版本的 SHA256SUMS.txt 核对 DMG 的 SHA-256。DMG 未签名。挂载后，对其中的 .app 运行 codesign --verify --deep --strict。应用和两个可执行文件仅有 ad-hoc 临时签名，未用 Apple Developer ID 签名，也未经 Apple 公证。临时签名不能证明开发者身份，也不能保证 Gatekeeper 放行。",
    "b2Desc": "添加 API Key 账号或本地模型，手动创建单层路由组，绑定支持的 CLI，保存场景并查看用量。账本自动压缩历史请求并保留备份。",
    "b2Tag": "命令行工作流",
    "b2Title": "聚焦本地网关核心命令。",
    "b4Desc": "时间窗口内的重复请求以及超过 X-Magpie-Task-Id 次数或字节上限的任务，会在发往上游前被本地拦截并返回 HTTP 400（x-should-retry: false）。配合可选的局域网 HTTPS 伴侣端点击 PAUSE，可令新请求返回 HTTP 503，同时让已发出的请求完成。",
    "b4Tag": "本地护栏与局域网暂停门控",
    "b4Title": "重复死循环在本地返回 400；局域网手机端一键暂停返回 503。",
    "bridgeDesc": "同协议路由原样透传；显式 /bridge/v1/* 路由在隔离跨厂商凭据的前提下转换 Messages ↔ Chat 与 Responses → Messages，且默认不自动重放 5xx POST。",
    "bridgeTitle": "OpenAI ↔ Anthropic 桥接与 503 默认不重放",
    "budget": "预算限制",
    "cAgents": "Agents → provider/model",
    "cAgentsHint": "点击切换",
    "cBreakerHint": "按下去。新请求在本地直接返回 HTTP 503，进行中的轮次照常完成。",
    "cBudget": "任务预算 · refactor-42",
    "cLog503Client": "返回 503 · 备用服务收到 0 次请求",
    "cLog503Skip": "ambiguous_5xx_post · 付费 POST 默认不重放",
    "cLogBind": "已绑定到 {route}",
    "cLogBridged": "已桥接 {from} → {to}",
    "cLogBudget": "task_requests_exceeded · 本地拦截",
    "cLogDup": "duplicate_request · 死循环已在本地拦截",
    "cLogFailover": "故障转移 → {to}",
    "cLogLimited": "触发限流 · 尝试下一个账号",
    "cLogPauseOn": "手机熔断已生效 · 进行中的轮次继续完成",
    "cLogPaused": "已暂停 · 本地拦截，未调用上游",
    "cLogProfile": "已切换到 {profile} · 所有 Agent 已重新绑定",
    "cLogReset": "模拟已重置",
    "cLogResume": "已恢复 · 重新转发",
    "cLogRouted": "已路由到 {route}",
    "cLoop": "模拟死循环 ×4",
    "cPause": "手机熔断：暂停",
    "cPaused": "❚❚ 已暂停",
    "cPoolStat": "503 POST 重放",
    "cQuota": "配额 · Token",
    "cReset": "重置",
    "cResume": "恢复",
    "cRunning": "● 运行中",
    "cSend": "发送请求",
    "cSim429": "模拟 429 切备用",
    "cSim503": "模拟 503 不重放",
    "caps": "限制单次请求体字节数，按 X-Magpie-Task-Id限制累计字节数和请求数。HTTP 400 的 error.message 指出需调整的参数。",
    "chg0127Body": "在 Unix 和 Windows 上为 `up`、`down`、`status`、`doctor` 和 `quota` 清理 `SIGKILL` 后的孤立 `live-gateways/` 条目与过期租约文件；无需 `OPENCODE_CONFIG` 即可自动发现 `~/.config/opencode/opencode.jsonc`（`disconnect` 时按字节原样恢复），并消除 APK `SHA256SUMS.txt` 上传竞态；加固 OAuth singleflight 刷新、混合故障转移及订阅刷新健康状态展示。",
    "chg0127Title": "上一补丁 · v0.14.9",
    "chg0130Body": "v0.14.13 修复有界 Codex Responses 解码、Antigravity 工具结果保留、可选账户配额显示、WebSocket 探测处理、供应商注册表路由及仪表板问题。",
    "chg0130Title": "v0.14.13 版本变更",
    "cliKeyOnly": "未设置（仅限 CLI/环境变量）",
    "cmpColDecision": "迁移判断（对照 yetone/magpie v0.1.7847）",
    "cmpColStatus": "迁移状态",
    "cmpColWorkflow": "功能项",
    "cmpRefLink": "原版参考（v0.1.7847）",
    "cmpTableLabel": "对比表",
    "cmpScrollHint": "左右滑动以查看对比列",
    "cmpTestLink": "迁移测试套件",
    "companion": "可选的局域网 HTTPS 手机伴侣端，用于查看状态与切换本地暂停门控。离线模式仅保留界面。",
    "contribBody": "查看已发布版本的变更记录、反馈 Bug 或兼容性差异、审阅开放中的 Pull Request，并在提交补丁前查阅贡献指南。",
    "contribTag": "社区协作 · PR 与 ISSUE",
    "contribTitle": "Issue、PR 与参与贡献",
    "copied": "已复制",
    "copiedLink": "✓ 已复制链接",
    "copyInstall": "复制",
    "copyPrompt": "复制提示词",
    "copyReleaseLink": "复制电脑端下载链接",
    "custom": "Codex 已有自定义上游",
    "default": "默认值",
    "demoBadge": "浏览器纯前端模拟 · 仅模拟数据 · 不连接本地网关或真实上游",
    "demoTag": "模拟演示",
    "desktopMockCaption": "桌面端仪表盘示例 · 本地模拟数据",
    "desktopStartSub": "按系统下载 Magpie-Rust Desktop v0.14.13 或使用 CLI，接入客户端前先在本地验证网关。",
    "desktopStartTitle": "按你的系统下载安装，并确认网关已在运行",
    "desktopText": "Tauri 2 桌面端可启停同一个 magpie-rust 程序，像 magpie-rust init 一样写配置、复制客户端命令并调整预算和重复窗口。面板每秒读取 GET /api/status，显示任务预算、上游连通性、p50/p99 延迟和最近请求；被拦截的请求会注明原因。离线优先的“扩展”标签页可查看 MCP 后端与本地插件信任状态、二次确认启停并发起显式只读连接检查。主题跟随系统，顶栏可选八种语言。",
    "disabled": "2,000 (0 表示关闭)",
    "dlAndroid": "局域网伴侣端 · 离线签名 .apk",
    "dlTitle": "下载 v0.14.13",
    "dockerText": "Compose 仅发布到宿主机回环地址（127.0.0.1:8787）。请指定容器内可达的上游。对外开放前需另加鉴权和 TLS。",
    "duplicates": "重复拦截",
    "encoding": "用量解析只检查未压缩 JSON 的前 1 MiB。SSE 单事件上限 1 MiB，压缩流返回 unsupported_sse_encoding。",
    "env": "环境变量",
    "exCase429": "主服务返回 429 时，备用 `p2/m2` 返回 `200` 并附带响应头 `x-magpie-provider: p2`。实际使用中切到付费备用服务可能产生费用。",
    "exCase503": "主服务返回 503 时，客户端直接收到 `503`（附带 `x-magpie-failover-skipped`），备用 `p2/m2` 收到 0 次请求。仅在显式开启 `--shared-idempotency` + `Idempotency-Key` 或 `--failover-on-5xx` 时才允许 5xx POST 重放。",
    "exLead": "以真实网关搭配本地模拟上游为例，看清 429 与 503 的默认处理边界，以及单客户端试用的可逆回退范围。",
    "exMockDesc": "在以下集成测试中，`POST /v1/messages` 指定模型 `group/safe-g` 会先发往本地模拟上游 `p1/m1`（不触发真实计费）：",
    "exMockTag": "真实网关 · 本地模拟上游",
    "exMockTitle": "遇到 429 可转备用；收到 503 默认不重放付费 POST。",
    "exRevDesc": "先关闭 Claude Code。用 `--dry-run --no-logins` 预览并检查警告；不加 `--no-logins` 时，`import-magpie` 也会一并复制 `logins.json` 中支持的登录凭据。",
    "exRevRevert": "**可逆范围说明：** 执行 `magpie-rust disconnect claude` 仅恢复该客户端配置（还原 `.magpie-rust.bak` 或删除新建文件；连接后若有手动编辑请先自行合并）。仅当网关是本次试用自行启动且无其他客户端使用时，才按需执行 `magpie-rust down`。原有 `~/.config/magpie-rust/magpie.json` 配置库会完整保留，如不再需要只按需移除本次试用的新增条目。",
    "exRevTag": "先试一个客户端 · 可逆迁移范围",
    "exRevTitle": "先预览再绑定单个客户端，明确 disconnect 会恢复哪些文件。",
    "exSimBoundary": "上方浏览器控制台与下方桌面端动图均为纯模拟数据演示，不连接本地网关，也不会发起真实上游调用。",
    "exTitle": "429 转备用、503 不重放付费 POST 与可逆试用范围",
    "extBoundMoreSummary": "展开更多技术边界（OpenWork 范围、SSE 限制与不支持范围）",
    "extBoundTag": "冲突边界 · 逐工具确认 · 原版共存",
    "extBoundTitle": "接入前先看清关键边界",
    "extCopyConnect": "复制接入",
    "extCopyDisable": "复制禁用",
    "extCopyDisconnect": "复制断开",
    "extCopyEnable": "复制启用",
    "extCopyInspect": "复制检查",
    "extCopyPreview": "复制预览",
    "extCopyRollback": "复制回退预览",
    "extCopyTrust": "复制信任",
    "extCopyUpdate": "复制更新预览",
    "extLead": "提供简短、分步可复制的可替换路径模板。本静态页面不会访问你的电脑、加载外部运行环境或自动执行任何命令——请在终端自行核对并替换路径后分步执行。",
    "extMcpDesc": "在下方选择客户端。`--home /abs/path/demo` 仅隔离 Magpie-Rust 自身的 `mcp.json`；`--project` 只作用于单个工作区，默认不改写全局客户端配置（仅 `--global` 显式启用），且绝不开启工具自动审批。",
    "extMcpDisconnectTitle": "断开连接（仅移除 \"magpie-rust\"，保留其他服务与注释）",
    "extMcpMoreSummary": "检查状态 / 探测目录 与 断开回退（独立操作）",
    "extMcpRegisterTitle": "1. 将后端登记到 Magpie-Rust 的 mcp.json",
    "extCopyRegister": "复制登记",
    "extMcpStep1": "2. 预览客户端改动，不写文件",
    "extMcpStatusTitle": "查看客户端配置状态",
    "extCopyStatus": "复制状态",
    "extMcpCheckTitle": "启动 local 读取工具列表，不调用工具",
    "extCopyCheck": "复制探测",
    "extMcpStep2": "3. 确认预览无误后单独接入",
    "extMcpTag": "MCP 客户端接入 · 纯 RUST（无需 BUN）",
    "extMcpTitle": "选择客户端：先预览，再单独接入",
    "extNoteClaude": "**审批与范围：** 项目 `.mcp.json` 在 Claude Code 中保持 `Pending approval`，绝不写入 `enableAllProjectMcpServers`；与 `~/.claude/settings.json` 分离。",
    "extNoteCodex": "**审批与范围：** 项目 `.codex/config.toml` 需在 Codex 中将项目标记为受信任后才加载（绝不设置 `approval_policy` 或 `sandbox_mode`），并无损保留 `args` 内 `#` 注释。",
    "extNoteCursor": "**审批与范围：** 保留 Cursor 默认的逐工具确认提示。`disconnect` 对已有或编辑过的文件会保留 `\"mcpServers\": {}`。",
    "extNoteGemini": "**审批与范围：** 刻意省略 `trust` 以保持 Gemini CLI 逐工具确认，别名 `magpie-rust` 避开 `_` 符合策略解析。若全局 `~/.gemini/settings.json` 已有 `.magpie-rust.json` 代理标记，请改用 `--project`。",
    "extNoteOpencode": "**冲突与审批：** 使用 OpenCode v2 嵌套 `mcp.servers[\"magpie-rust\"]`，绝不写入 `permission: \"allow\"`。与 OpenWork（扁平 `mcp.<name>`）共用 `<DIR>/opencode.jsonc`，不可混用于同一目录（`all --project` 会拦截冲突）。",
    "extNoteOpenwork": "**OpenWork 范围、冲突与确认：** OpenWork 客户端目标必须使用 `--project <WORKSPACE>`（不能单独用 `--home` 或 `--global`；命令前方的 `--home /abs/path/demo` 仅用于隔离 Magpie-Rust 自身的 `mcp.json`）。拒绝 UTF-8 BOM、绝不修改 `runtime.sqlite`，且在 `opencode.jsonc` 与 OpenCode v2 `mcp.servers` 冲突。接入后请点击 **Reload engine** 并逐工具确认。",
    "extPlugDesc": "核心网关与 MCP 路由 **无需 Bun**；仅运行本地 JS/TS 插件时才需另行安装 Bun（以当前用户权限运行，非沙箱）。每步独立执行，切勿将 `inspect` 盲目直接接入 `trust`。",
    "extPlugDisableTitle": "禁用插件（保留源码目录）",
    "extPlugMoreSummary": "切换版本、回退或禁用（独立操作）",
    "extPlugNote": "`update` 与 `rollback` 会先 `--json` 输出审阅摘要，再由你手动执行 `--accept REVIEW` 并重新 `enable`（旧会话随即失效）。`disable`/`uninstall` 停止调用且不删除源码目录；npm 压缩包可先用 `plugin host unpack` 核对 SHA-512。",
    "extPlugRollbackTitle": "预览单步回退（只读）",
    "extPlugStep1": "1. 离线检查源码（只读，不执行 JS）",
    "extPlugStep2": "2. 审阅源码并填入摘要后手动信任（信任后仍为禁用）",
    "extPlugStep3": "3. 显式启用并接入当前选定客户端的 MCP 路由",
    "extPlugTag": "本地 BUN 插件 · BUN 仅按需",
    "extPlugTitle": "离线检查、人工核对 SHA-256 后信任，再单独启用",
    "extPlugUpdateTitle": "预览版本切换（只读）",
    "extRuleBun": "**Bun 仅按需与 SSE 钩子边界：** 纯 Rust 覆盖网关、`mcp serve`、可选 `mcp hub`、`--on-demand`、`mcp-client` 与原生 `block-patterns`。本地 Bun 补充已审阅 MCP 工具、回环 Chat 供应商（`plugin host serve`）、离线 `check-middleware` 及显式单模型回环 `POST /v1/chat/completions` 中间件（默认关闭：缓冲 JSON 的 `request`/`response`/`both` 纯文本，或独立 SSE `event` 钩子仅改写 `choices[].delta.content` 文本增量）。",
    "extRuleCoexist": "**与原版 Magpie 共存：** 原版 `yetone/magpie` 可继续在独立回环端口（如 `127.0.0.1:3425`）处理插件登录、Library 或未覆盖钩子，再用 `plugin add` 桥接选定 Chat/SSE 模型。`--home` 隔离 Magpie-Rust 登记；存在活跃 `.magpie-rust.json` 代理标记时，`mcp-client` 拒绝改写对应全局文件。",
    "extRuleConfirm": "**逐工具确认与 MCP Hub SSE：** `mcp-client` 绝不写入 `trust: true`、`permission: \"allow\"`、`approval_policy` 或 `enableAllProjectMcpServers`。`--on-demand` `find_tools` 不执行工具；`mcp hub --on-demand` 通过 GET SSE 推送 `notifications/tools/list_changed`（每会话 1 条流，无事件回放、无进度转发、无资源订阅、无 MCP OAuth）。",
    "extRuleConflict": "**OpenWork 与 OpenCode 文件冲突与逐工具确认：** 两者共用 `opencode.jsonc`，但 OpenWork 用扁平 `mcp.<name>`（无 UTF-8 BOM）而 OpenCode v2 用嵌套 `mcp.servers.<name>`。`mcp-client` 拒绝混写（`all --project` 拦截冲突）且绝不写自动审批标志，每次调用仍需客户端逐工具确认。",
    "extRuleOpenworkScope": "**OpenWork --project 与 Magpie-Rust --home 区分：** OpenWork 客户端配置必须指定 `--project <WORKSPACE>`（不能单用 `--home` 或 `--global`）；命令前方的 `--home /abs/path/demo` 只隔离 Magpie-Rust 自身的 `mcp.json`。绝不修改 `runtime.sqlite`，接入后请在 OpenWork 点击 **Reload engine**。",
    "extRuleSseLimit": "**网关 SSE 钩子与插件支持边界：** `--middleware-hook event` 不支持事件筛选/丢弃、改写选项索引/结束原因/工具参数、非文本内容、其他协议或与 `request` 钩子组合。不支持范围：自动下载插件、插件 OAuth 登录、Library/技能同步、运行时 UI 面板、自定义 Agent 适配器、多路由/账号/用量 JS 钩子及云同步。",
    "extTargetClaude": "客户端目标：<DIR>/.mcp.json（--project）· 或 <HOME>/.claude.json（--home / --global）",
    "extTargetCodex": "客户端目标：<DIR>/.codex/config.toml（--project）· 或 <HOME>/.codex/config.toml（--home / --global）",
    "extTargetCursor": "客户端目标：<DIR>/.cursor/mcp.json（--project）· 或 <HOME>/.cursor/mcp.json（--home / --global）",
    "extTargetGemini": "客户端目标：<DIR>/.gemini/settings.json（--project）· 或 <HOME>/.gemini/settings.json（--home / --global）",
    "extTargetOpencode": "客户端目标：<DIR>/opencode.jsonc（v2 mcp.servers）· 或 <HOME>/.config/opencode/opencode.jsonc",
    "extTargetOpenwork": "客户端目标：<WORKSPACE>/opencode.jsonc（必须 --project；扁平 mcp.<name>，UTF-8 无 BOM）",
    "extTitle": "本地插件与 MCP 快速上手",
    "features": "功能",
    "flag": "参数",
    "focus": "为什么比 Magpie 做得更少？",
    "footer": "独立开源项目，与 yetone/magpie 无隶属关系。不使用外部字体、外部脚本或跟踪器。",
    "guide": "部署指南",
    "headline": "遇 HTTP 429 可自动切备用，收到 503 默认不重放付费 POST；内置纯 Rust MCP 路由并可选本地 Bun 插件。先运行 plugin host login，再运行 plugin host serve --oauth 读取已保存会话；Library 同步和意图路由仍可与 yetone/magpie 共存。",
    "health": "GET /healthz 返回 200 ok 表示网关在运行，不检测上游或凭据。",
    "heroValue": "用一个本地 Rust 网关，为 Claude Code、Codex、OpenCode 和 Gemini CLI 统一接入 API Key、本地模型与支持的 OAuth 登录。在桌面端或用 provider update 单独编辑一个供应商。",
    "install": "安装",
    "installer": "支持 Homebrew（brew trust wnzai/tap && brew install wnzai/tap/magpie-rust）或脚本安装（校验 v0.14.13 的 .sha256）。",
    "intro": "Magpie-Rust 是独立的 Rust 本地网关（与 yetone/magpie 无官方隶属关系），为 Claude Code、Codex、OpenCode 和 Gemini CLI 统一接入 API Key、本地模型或支持的 OAuth 登录，支持 429 自动切备用且 503 默认不重放付费 POST。",
    "keys": "只配置可信地址。每次尝试都会转发原始请求体和 Authorization 或 x-api-key。无遥测。",
    "language": "语言",
    "limits": "重启清空内存，最多 4096 个任务和 4096 个活跃摘要。无内置鉴权或负载均衡。",
    "linkChangelog": "完整 CHANGELOG",
    "linkContribute": "参与贡献",
    "linkDiscussions": "社区讨论",
    "linkIssues": "开放的 Issue",
    "linkPrs": "开放的 PR",
    "linkReleaseNotes": "v0.14.13 发布说明",
    "linkReleaseNotesPrev": "v0.14.9 发布说明",
    "linkReportBug": "报告问题",
    "linkRequestFeat": "建议功能",
    "logs": "stderr 的 JSON 日志（request、response_usage）不记录查询串、正文、提示词、模型文本、凭据和原始任务 ID。",
    "mRowClientPlugins": "客户端插件",
    "mRowClientPluginsDesc": "不支持 Library 同步 Claude 插件或 Pi 包，也不自动下载插件。客户端自身扩展请单独管理，或与原版 Magpie 共存。",
    "mRowClients": "客户端配置",
    "mRowClientsDesc": "网关代理内置 Claude Code、Codex、OpenCode、Gemini CLI 适配器；mcp-client 另支持 OpenWork 与 Cursor（共 6 个客户端，默认隔离）。Pi 等其他适配器请保留原版 Magpie。",
    "mRowExt": "插件工具与扩展",
    "mRowExtDesc": "可选本地 Bun 插件宿主（`plugin host inspect`/`trust`/`enable`/`mcp` 及 `update`/`rollback`）通过 MCP stdio 提供已审阅的 JS/TS 工具（Bun 仅按需；以当前用户权限运行，非沙箱）。插件 UI 面板、自定义 Agent 适配器、共享 JS 会话或后台服务请保留原版 Magpie。",
    "mRowGroups": "分组路由",
    "mRowGroupsDesc": "手动重建单层组：`order` 对应 `failover`，`rotate` 对应 `round-robin`，核对 `usage` 和 `pace` 配置。不支持 `smart`、嵌套组和意图分类器。",
    "mRowKeys": "API Key 与模型",
    "mRowKeysDesc": "通过 `import-magpie` 导入支持的 Anthropic Messages、OpenAI Chat 和 Responses 提供商、密钥池、模型列表和 `quotaGroups`。导入后检查跳过的条目。在桌面端或用 `provider update` 单独编辑一个供应商。",
    "mRowMcp": "MCP 与资源库",
    "mRowMcpDesc": "内置纯 Rust MCP stdio 路由（`mcp serve`）、可选本机鉴权 MCP Hub（`mcp hub`，`--share-stateless` 显式开启）、`--on-demand` 按需发现、`mcp doctor --probe` 主动探测、`mcp pin` 工具锁定、6 客户端 `mcp-client` 与桌面“扩展”面板（均无需 Bun）。Library 共享技能、MCP OAuth、事件回放与资源订阅请保留原版 Magpie。",
    "mRowMiddleware": "网关中间件",
    "mRowMiddlewareDesc": "原生 `block-patterns`（`guard on rules.json`）纯 Rust 运行、无需 Bun。可选本地 Bun 中间件支持离线 `plugin host check-middleware`（`onRequest`/`onProvider`/`onEvent`/`onResponse`）与显式单模型回环 Chat 钩子（默认关闭：缓冲 JSON 的 `request`/`response`/`both` 纯文本，或独立的 SSE `event` 钩子仅改写 `choices[].delta.content` 文本增量，不支持事件筛选/丢弃或与 `request` 组合）。多协议/多路由或账号用量 JS 钩子请保留原版 Magpie。",
    "mRowOAuth": "OAuth 与登录",
    "mRowOAuthDesc": "可导入 Codex、Claude 或 Gemini 凭据（`auth import` 或 `import-magpie`，加 `--no-logins` 可跳过），并核对模型和协议。Copilot 和插件登录请继续使用原版 Magpie。",
    "mRowProvPlugins": "提供商插件",
    "mRowProvPluginsDesc": "可选本地 Bun 供应商宿主（`plugin host serve`，Bun 仅按需安装）运行经审阅并按 SHA-256 信任的 OpenAI 兼容 Chat Completions 与 SSE 插件。插件 OAuth 登录、令牌刷新、pi 包或非 Chat SDK 可与原版 Magpie 共存并通过 `plugin add` 回环桥接。",
    "mRowShare": "共享与同步",
    "mRowShareDesc": "局域网调用方密钥支持每日 token 和每月美元额度。远程配置及 WebDAV 或 S3 同步请保留原版 Magpie。",
    "mock": "使用本地模拟服务器录制的演示",
    "navChanges": "版本变更",
    "navCompare": "迁移对照",
    "navDemo": "模拟演示",
    "navDownload": "下载",
    "navExample": "429 与 503",
    "navExtensions": "插件与 MCP",
    "noPcBody": "现在就可以在下方安全体验一次暂停与恢复，或复制桌面端下载链接发到 macOS、Windows 或 Linux 电脑。",
    "noPcTitle": "还没有在电脑上安装 Magpie-Rust？",
    "oauthMockCaption": "脱敏 OAuth 状态示例 · 仅模拟数据",
    "offline": "离线演示",
    "osDetected": "已匹配当前系统",
    "osDetectedUnknown": "全平台",
    "osDownloadAndroid": "下载 Android 伴侣 APK (v0.14.13)",
    "osDownloadIos": "通过局域网 HTTPS 配对 (PWA)",
    "osDownloadLinux": "下载 Linux x64 安装包 (.AppImage)",
    "osDownloadMac": "下载 macOS arm64 安装包 (.dmg)",
    "osDownloadUnknown": "选择你的平台 (v0.14.13)",
    "osDownloadWin": "下载 Windows x64 安装包 (.msi)",
    "osMetaAndroid": "已签名 Android 局域网伴侣 APK（需先在 macOS、Windows 或 Linux 上运行桌面/CLI 网关）。侧载前请校验 .sha256。",
    "osMetaIos": "iOS 使用局域网 HTTPS 伴侣 PWA（无 App Store 应用；需先在 macOS、Windows 或 Linux 上运行桌面/CLI 网关）。",
    "osMetaLinux": "v0.14.13 AppImage（Releases 另含 .deb 与 CLI .tar.gz）· 请核对 SHA256SUMS.txt。",
    "osMetaMac": "先对照 SHA256SUMS.txt 核对 DMG。DMG 未签名，内含的 .app 仅有 ad-hoc 临时签名，无 Apple Developer ID 签名或公证。临时签名不能证明开发者身份。Gatekeeper 可能阻止启动。",
    "osMetaUnknown": "请在下方选择 macOS、Windows、Linux 或 Android 安装包，并在安装前核对 SHA256SUMS.txt。",
    "osMetaWin": "v0.14.13 未签名安装包（Releases 另含 .exe 与 CLI .zip）· 请用 Get-FileHash 校验。",
    "pageTitle": "Magpie-Rust · 独立的 Rust 本地编程 CLI 网关",
    "phoneBadge": "PWA · 局域网 HTTPS",
    "phoneMockCaption": "手机伴侣端界面示例 · mock.local",
    "phoneStep1Body": "在同一台电脑运行 companion.py（HTTPS :9443），证书须受本手机信任，且 SAN 包含该电脑的局域网私网 IP。",
    "phoneStep1Title": "可信 HTTPS 证书",
    "phoneStep2Body": "120 秒内扫描终端二维码（或粘贴一次 HTTPS 链接）。链接不含上游密钥，仅换取一个 24 小时 HttpOnly 会话。",
    "phoneStep2Title": "一次性链接或二维码",
    "phoneStep3Body": "默认只读。若需在手机上暂停或恢复，电脑端的网关与 companion 必须共用同一个 --control-dir。",
    "phoneStep3Title": "可选控制",
    "phoneSub": "网关留在电脑 127.0.0.1。在可信局域网内，满足以下三个真实前提即可在手机上配对。",
    "phoneTitle": "用已安装的网关配对",
    "platforms": "支持平台",
    "privacy": "隐私与限制",
    "ps1Desc": "执行 magpie-rust privacy on 按需开启。发送前将 API Key、私钥、令牌、邮箱及通过校验的卡号/证件号替换为稳定占位符 {{API_KEY_xxxx}}，并在 JSON、SSE 与跨协议工具调用中还原，原文仅保存在进程内存中。",
    "ps1Tag": "内存级隐私脱敏",
    "ps1Title": "敏感信息出机前自动替换，回复里无损还原。",
    "ps2Desc": "默认关闭（仅监听 127.0.0.1）。开启 share on 后可签发 SHA-256 哈希保存的调用方密钥，按调用方限制每日 token、每月美元与可用模型。缺失或无效密钥返回 401，超额返回 429 与重置时间。远程配置及 WebDAV/S3 同步请保留原版 Magpie。",
    "ps2Tag": "局域网共享 + 调用方限额",
    "ps2Title": "局域网共享网关，不再分发上游原始 Key。",
    "psLead": "原文仅留内存不落盘，支持带独立限额的局域网共享，并用 pace 路由优先消化即将重置的额度。",
    "psTitle": "隐私脱敏与局域网共享",
    "release": "发行版本",
    "required": "必填",
    "retry": "默认仅在连接失败、HTTP 429 或明确额度耗尽（402/422）时按序尝试备用。遇到 5xx/超时等模糊 POST 错误默认不重放，需显式启用 --shared-idempotency + Idempotency-Key 或 --failover-on-5xx。流开始后或收到空 HTTP 200 时不重试。",
    "scene429": "429 切换备用",
    "scene503": "503 默认不重放",
    "sceneBridge": "跨协议桥接",
    "sceneLoop": "拦截死循环",
    "scenePause": "手机暂停门控",
    "scope": "Magpie-Rust 聚焦本地路由、单层故障转移组、协议桥接、预算与局域网暂停控制，并内置纯 Rust MCP 路由/Hub 及按需启用的本地 Bun 插件宿主（仅运行 JS/TS 插件时需 Bun）。它刻意不包含插件登录、Library 技能同步、运行时 UI 面板、意图路由与云同步，且可与原版 yetone/magpie 共存。",
    "scopeCanBadge": "可直接迁移",
    "scopeCanBody": "`import-magpie` 可导入支持的 Anthropic Messages、OpenAI Chat 和 Responses 提供商、多密钥池、模型列表与 `quotaGroups`（可用 `--no-logins` 跳过 OAuth 登录凭据）。",
    "scopeCanTitle": "导入支持的提供商与密钥池",
    "scopeKeepBadge": "保留 / 共存原版",
    "scopeKeepBody": "需要插件 OAuth 登录与自动更新、Library 客户端插件或共享技能同步、插件 UI 面板与自定义 Agent 适配器、Copilot 登录、`smart`/嵌套/意图路由或 WebDAV/S3 同步时，请保留原版 `yetone/magpie` 并与其共存。",
    "scopeKeepTitle": "插件登录、Library、Copilot 与云同步",
    "scopeManualBadge": "需手动 / 部分支持",
    "scopeManualBody": "手动重建单层分组（`order`→`failover`、`rotate`→`round-robin`；核对 `usage`/`pace`）。支持 Codex/Claude/Gemini OAuth、6 客户端 `mcp-client` 与 MCP stdio/Hub，以及按需启用的本地 Bun 工具插件、Chat 供应商宿主与回环 Chat 中间件（仅运行本地插件时才需 Bun）。",
    "scopeManualTitle": "分组、OAuth、MCP 与本地 Bun 插件",
    "seeDesktopSteps": "查看电脑端步骤",
    "skip": "跳到正文",
    "source": "用稳定版 Rust 和 Cargo 从源码构建",
    "stKeep": "保留原版",
    "stManual": "需手动 / 部分",
    "stMigratable": "可迁移",
    "starBannerBody": "Magpie-Rust 采用 MIT 协议独立开源，与 yetone/magpie 无官方隶属关系。欢迎查看开放的 PR、提交 Issue 或参与贡献。",
    "starBannerTitle": "查阅源码、反馈问题或提交 PR",
    "starCta": "Star",
    "starHero": "点个 Star",
    "startTitle": "一分钟跑起来",
    "stream": "JSON 与 SSE 保持字节顺序。若 tool_calls 结束却没有工具增量或上游断连，会以错误结束流。流开始后不会重试。",
    "tabDashboard": "面板",
    "tabDesktop": "电脑 · 安装",
    "tabPhone": "手机 · 配对",
    "tabSetup": "接入客户端",
    "tests": "依赖安装后，本地测试可离线回放真实客户端请求，无需模型。",
    "themeToggle": "切换深色模式",
    "troubleCertBody": "手机必须信任签发该证书的 CA，且证书 SAN 须包含电脑的私有 IPv4 地址（RFC 1918）。请确认处于同一局域网后重试。",
    "troubleCertBtn": "HTTPS / 证书被拦截",
    "troubleCertHead": "证书不受信任或局域网 IP 不匹配",
    "troubleControlBody": "未同时传入相同 --control-dir 时，暂停/恢复按钮不会显示。若提示「操作未确认 (503)」，请先停掉 companion.py，将 magpie-rust.gate 重置为 active 0 后重启。",
    "troubleControlBtn": "没有暂停按钮 / 操作未确认",
    "troubleControlHead": "当前为只读模式，或门控文件未确认",
    "troubleExpiredBody": "二维码片段仅限 120 秒内单次兑换。请在电脑端重启 companion.py 生成新二维码，避免先在别的浏览器打开链接。",
    "troubleExpiredBtn": "二维码过期 / 请重新配对",
    "troubleExpiredHead": "一次性链接已过期或已被使用",
    "troubleTitle": "配对或控制失败？点击你看到的提示：",
    "tryDemoCta": "体验模拟演示",
    "unofficialBadge": "独立项目 · 非官方",
    "unofficialNotice": "无官方隶属关系，也未获其背书：",
    "usage": "预算只计算请求次数和请求体字节。输出字节和上游报告的 token 仅用于统计。估算用量不能作为账单或节省金额的依据。",
    "v011ChDesktop": "桌面端 macOS",
    "v011ChScript": "安装脚本",
    "v011ChWin": "Windows ZIP",
    "v011HybridDesc": "把支持的 OAuth 提供商排在同一路由组的 API Key 提供商前面。遇 429、额度耗尽或刷新失败时可切到备用 API Key，并在响应头标注 x-magpie-provider（切到付费备用可能产生费用）。",
    "v011HybridTag": "混合故障转移 · 订阅 → API",
    "v011HybridTitle": "先用订阅额度，遇 429 再切 API Key 备用。",
    "v011Lead": "用 Rust 导入本地已登录的 Codex、Claude 或 Gemini CLI 凭据，在路由组中配置订阅优先 + API Key 备用，并查看对应安装渠道的升级命令。",
    "v011MetaExpired": "已切 API 兜底 · magpie-rust auth import gemini",
    "v011MetaExpiring": "临近过期主动单飞刷新",
    "v011MetaValid": "2 小时后过期 · 自动刷新就绪",
    "v011OAuthDesc": "可将已登录的 CLI 凭据导入 ~/.config/magpie-rust/magpie.json（Unix 权限 0600）。stdout、stderr、日志、--json 与 /api/status 中均不输出令牌、邮箱或账号 ID。临期与 401 刷新通过按提供商加锁串行执行。Copilot 与插件登录请保留原版 Magpie。",
    "v011OAuthTag": "支持的 OAuth 凭据 · 脱敏状态输出",
    "v011OAuthTitle": "支持 Codex、Claude、Gemini 的临期预刷新与单飞 401 刷新。",
    "v011StateExpired": "已过期",
    "v011StateExpiring": "即将过期",
    "v011StateValid": "有效",
    "v011Title": "支持的 OAuth 导入、混合故障转移与分渠道升级",
    "v011UpgradeDesc": "每 24 小时检查一次稳定版发布，不发送遥测、不静默安装，并保留 ~/.config/magpie-rust 配置。升级后若旧版守护进程仍在运行，请执行 magpie-rust down && magpie-rust up。",
    "v011UpgradeNote": "随时运行 magpie-rust update 查看当前识别的安装渠道；设置 MAGPIE_RUST_NO_UPDATE_CHECK=1 可关闭后台检查。",
    "v011UpgradeTag": "渠道感知升级 · 绝不静默安装",
    "v011UpgradeTitle": "magpie-rust update 自动识别安装渠道，只打印对应升级命令。",
    "verified": "本地实测",
    "verifiedDetail": "本地基线：v0.14.2 macOS arm64 local baseline carried forward through v0.14.13: CLI 7.78 MiB (8,154,656 B), idle RSS 5.4 MiB (12.3 MiB loaded), Apple M5 loopback mock JSON p50 +62 µs, SSE p50 +78 µs · historical local DMG measurement 7.79 MiB (8,168,253 B), not a public release artifact; public release DMG size varies by release.",
    "verifyStep1Body": "打开 Magpie-Rust Desktop 后，确认顶部状态显示 Running on 127.0.0.1:8787。关闭窗口后托盘菜单仍保持运行。",
    "verifyStep1Title": "桌面窗口与托盘状态",
    "verifyStep2Body": "运行 curl http://127.0.0.1:8787/healthz，返回 200 ok 即说明本地网关正在监听（不请求上游）。",
    "verifyStep2Title": "检查 /healthz",
    "verifyStep3Body": "检查端口连通、TCP 延迟、旧版守护进程版本不匹配提示，以及 Claude Code、Codex、OpenCode、Gemini CLI 接线状态。",
    "verifyStep3Title": "运行 magpie-rust doctor",
    "whyLead": "切换前请对照固定版本 yetone/magpie v0.1.7847。Magpie-Rust 现已支持纯 Rust MCP 路由与按需本地 Bun 插件，同时可与原版 yetone/magpie 共存，保留插件登录、Library 同步、Copilot 或意图路由。",
    "whyTitle": "哪些功能能迁移？",
    "window": "时间窗口内，方法、路径、查询串、凭据、任务和请求体都相同的请求超过上限时，转发前即拦截（duplicate_request）。",
    "windows": "下载 ZIP 和 .sha256，用 Get-FileHash 校验。",
    "wiring": "桌面端与 CLI 共用相同的端点配置方式。操作前先关闭客户端。连接时会备份原文件为 .magpie-rust.bak 并写入 .magpie-rust.json 标记；断开会恢复原客户端文件或删除新建文件（连接后若有手动编辑请先自行合并）。已导入的提供商配置保留在 ~/.config/magpie-rust/magpie.json。可用 --home DIR 进行隔离运行。",
    "wizardTitle": "设置 Magpie-Rust"
  },
  "zh-TW": {
    "agentLead": "把這句話貼給 Claude Code、Codex 或 OpenCode。",
    "agentPrompt": "從 github.com/wnzai/magpie-rust 安裝 magpie-rust（用 brew trust wnzai/tap && brew install wnzai/tap/magpie-rust 或帶 checksum 驗證的安裝腳本），用 magpie-rust provider add 新增我的供應商，建立故障轉移群組，用 magpie-rust claude group/<name> 綁定我的代理，執行 magpie-rust up 與 magpie-rust doctor，最後在不產生付費請求的前提下顯示 magpie-rust quota。",
    "agentTitle": "讓 AI Agent 替你安裝",
    "allPlatforms": "全部平台 ↓",
    "androidTestBadge": "Android APK · 正式離線簽署",
    "androidTestLink": "下載 Android APK ↗",
    "androidTestNote": "本機離線固定金鑰簽署 APK（非商店上架版本）。側載前請核對 .sha256 與固定憑證指紋，或直接使用區網 PWA。",
    "archControl": "桌面系統匣 / Android 手機（區網 HTTPS）",
    "archGate": "暫停 / 恢復閘控（magpie-rust.gate · HTTP 503）",
    "archGateway": "Magpie-Rust 本機閘道（127.0.0.1:8787 · 預算限流 + 重複攔截 + 雙向協定轉換）",
    "archUpstream": "主 / 備上游 API",
    "architecture": "架構",
    "artifacts": "在 macOS 上，先對照同版本的 SHA256SUMS.txt 核對 DMG 的 SHA-256。DMG 未簽署。掛載後，對其中的 .app 執行 codesign --verify --deep --strict。應用程式和兩個執行檔僅有 ad-hoc 臨時簽章，未使用 Apple Developer ID 簽署，也未經 Apple 公證。臨時簽章無法證明開發者身分，也無法保證 Gatekeeper 允許啟動。",
    "b2Desc": "新增 API 金鑰帳號或本機模型，建立單層路由群組，綁定支援的 CLI，儲存設定檔並檢視請求與 token 記錄。帳本會自動壓縮歷史請求並保留備份。",
    "b2Tag": "命令列工作流",
    "b2Title": "聚焦本機閘道核心命令。",
    "b4Desc": "時間視窗內的重複請求以及超過 X-Magpie-Task-Id 次數或位元組上限的任務，會在送往上游前於本機攔截並回傳 HTTP 400（x-should-retry: false）。搭配選用區網 HTTPS 伴侶端點擊 PAUSE，可讓新請求回傳 HTTP 503 並讓已發出的請求完成。",
    "b4Tag": "本機護欄與區網暫停門控",
    "b4Title": "重複死迴圈在本機回傳 400；區網手機端一鍵暫停回傳 503。",
    "bridgeDesc": "同協定路由原樣透傳；明確 /bridge/v1/* 路由在隔離跨廠商憑證的前提下轉換 Messages ↔ Chat 與 Responses → Messages，且預設不自動重送 5xx POST。",
    "bridgeTitle": "OpenAI ↔ Anthropic 橋接與 503 預設不重送",
    "budget": "預算限制",
    "cAgents": "Agents → provider/model",
    "cAgentsHint": "點擊切換",
    "cBreakerHint": "按下去。新請求在本機直接回傳 HTTP 503，進行中的回合照常完成。",
    "cBudget": "任務預算 · refactor-42",
    "cLog503Client": "回傳 503 · 備援服務收到 0 次請求",
    "cLog503Skip": "ambiguous_5xx_post · 付費 POST 預設不重送",
    "cLogBind": "已綁定到 {route}",
    "cLogBridged": "已橋接 {from} → {to}",
    "cLogBudget": "task_requests_exceeded · 本機攔截",
    "cLogDup": "duplicate_request · 迴圈已在本機攔截",
    "cLogFailover": "故障轉移 → {to}",
    "cLogLimited": "觸發限流 · 嘗試下一個帳號",
    "cLogPauseOn": "手機熔斷已生效 · 進行中的回合繼續完成",
    "cLogPaused": "已暫停 · 本機攔截，未呼叫上游",
    "cLogProfile": "已切換到 {profile} · 所有 Agent 已重新綁定",
    "cLogReset": "模擬已重設",
    "cLogResume": "已恢復 · 重新轉送",
    "cLogRouted": "已路由到 {route}",
    "cLoop": "模擬無限迴圈 ×4",
    "cPause": "手機熔斷：暫停",
    "cPaused": "❚❚ 已暫停",
    "cPoolStat": "503 POST 重送",
    "cQuota": "配額 · Token",
    "cReset": "重設",
    "cResume": "恢復",
    "cRunning": "● 執行中",
    "cSend": "送出請求",
    "cSim429": "模擬 429 切備援",
    "cSim503": "模擬 503 不重送",
    "caps": "限制單次請求本文位元組數，按 X-Magpie-Task-Id限制累計位元組數和請求數。",
    "chg0127Body": "在 Unix 與 Windows 上為 `up`、`down`、`status`、`doctor` 與 `quota` 清理 `SIGKILL` 後的孤立 `live-gateways/` 項目與過期租約檔案；無需 `OPENCODE_CONFIG` 即可自動探索 `~/.config/opencode/opencode.jsonc`（`disconnect` 時逐位元組原樣還原），並消除 APK `SHA256SUMS.txt` 上傳競態；強化 OAuth singleflight 權杖重新整理、混合故障轉移與訂閱重新整理健康狀態顯示。",
    "chg0127Title": "上一修補 · v0.14.9",
    "chg0130Body": "v0.14.13 修正有界 Codex Responses 解碼、Antigravity 工具結果保留、選用帳戶配額顯示、WebSocket 探測處理、供應商登錄表路由與儀表板問題。",
    "chg0130Title": "v0.14.13 版本變更",
    "cliKeyOnly": "未設定（僅限 CLI/環境變數）",
    "cmpColDecision": "遷移判斷（對照 yetone/magpie v0.1.7847）",
    "cmpColStatus": "遷移狀態",
    "cmpColWorkflow": "功能項目",
    "cmpRefLink": "原版參考（v0.1.7847）",
    "cmpTableLabel": "比較表",
    "cmpScrollHint": "左右滑動以查看比較欄",
    "cmpTestLink": "遷移測試套件",
    "companion": "選用的區網 HTTPS 手機伴侶端，用於檢視狀態並切換本機暫停門控。離線模式僅保留介面。",
    "contribBody": "檢視已發行版本的變更記錄、回報 Bug 或相容性差異、審閱開放中的 Pull Request，並在提交修補前查閱貢獻指南。",
    "contribTag": "社群協作 · PR 與 ISSUE",
    "contribTitle": "Issue、PR 與參與貢獻",
    "copied": "已複製",
    "copiedLink": "✓ 已複製連結",
    "copyInstall": "複製",
    "copyPrompt": "複製提示詞",
    "copyReleaseLink": "複製電腦端下載連結",
    "custom": "Codex 已有自訂供應商",
    "default": "預設值",
    "demoBadge": "瀏覽器純前端模擬 · 僅模擬資料 · 不連線本機閘道或真實上游",
    "demoTag": "模擬展示",
    "desktopMockCaption": "桌面端儀表板範例 · 本機模擬資料",
    "desktopStartSub": "按系統下載 Magpie-Rust Desktop v0.14.13 或使用 Homebrew / CLI，接入用戶端前先於本機驗證。",
    "desktopStartTitle": "依系統下載安裝，並確認閘道正在執行",
    "desktopText": "Tauri 2 桌面端可啟停同一個 magpie-rust 程式，像 magpie-rust init 一樣寫設定、複製用戶端命令並調整預算和重複偵測時間範圍。儀表板每秒讀取 GET /api/status，顯示任務預算、上游連通性、p50/p99 延遲和最近請求；被攔截的請求會註明原因。離線優先的「擴充功能」分頁可檢視 MCP 後端與本地外掛信任狀態、行內確認啟停並發起顯式唯讀連線檢查。主題跟隨系統，頂欄可選八種語言。",
    "disabled": "2,000 (0 表示關閉)",
    "dlAndroid": "區網伴侶端 · 離線簽章 .apk",
    "dlTitle": "下載 v0.14.13",
    "dockerText": "Compose 僅釋出到主機回送位址（127.0.0.1:8787）。請指定容器內可達的上游。對外開放前需另加身分驗證和 TLS。",
    "duplicates": "重複攔截",
    "encoding": "用量解析只檢查未壓縮 JSON 的前 1 MiB。SSE 單事件上限 1 MiB，壓縮流返回 unsupported_sse_encoding。",
    "env": "環境變數",
    "exCase429": "遇到 429 時，備援 `p2/m2` 回傳 `200` 並附帶 `x-magpie-provider: p2`。實際使用中切到付費服務可能產生費用。",
    "exCase503": "遇到 503 時，用戶端收到 `503`（附帶 `x-magpie-failover-skipped`），備援 `p2/m2` 收到 0 次請求。僅在明確啟用 `--shared-idempotency` + `Idempotency-Key` 或 `--failover-on-5xx` 時才重送 5xx POST。",
    "exLead": "以真實閘道搭配本機模擬上游為例，了解 429 與 503 的預設處理邊界，以及單一用戶端試用的可逆回退範圍。",
    "exMockDesc": "在以下整合測試中，`POST /v1/messages` 指定模型 `group/safe-g` 會先送往本機模擬上游 `p1/m1`（不觸發真實計費）：",
    "exMockTag": "真實閘道 · 本機模擬上游",
    "exMockTitle": "遇到 429 可轉備援；收到 503 預設不重送付費 POST。",
    "exRevDesc": "先關閉 Claude Code。用 `--dry-run --no-logins` 預覽並檢查警告；未加 `--no-logins` 時，`import-magpie` 也可能複製 `logins.json` 中支援的登入憑證。",
    "exRevRevert": "**可逆範圍說明：** 執行 `magpie-rust disconnect claude` 僅還原該用戶端設定（恢復 `.magpie-rust.bak` 或移除新建檔案；連線後若有手動修改請先合併）。僅當閘道為本次試用自行啟動且無其他用戶端使用時，才按需執行 `magpie-rust down`。原有 `~/.config/magpie-rust/magpie.json` 設定會完整保留，若不再需要只按需移除本次試用的新增項目即可。",
    "exRevTag": "先試一個用戶端 · 可逆遷移範圍",
    "exRevTitle": "先預覽再綁定單一用戶端，明確掌握 disconnect 會還原哪些檔案。",
    "exSimBoundary": "上方瀏覽器控制台與下方桌面端動圖皆為純模擬資料展示，不連線本機閘道，也不會發起真實上游呼叫。",
    "exTitle": "429 切備援、503 不重送付費 POST 與可逆試用範圍",
    "extBoundMoreSummary": "展開更多技術邊界（OpenWork 範圍、SSE 限制與不支援範圍）",
    "extBoundTag": "衝突邊界 · 逐工具確認 · 原版共存",
    "extBoundTitle": "連接前的關鍵邊界",
    "extCopyConnect": "複製連接",
    "extCopyDisable": "複製停用",
    "extCopyDisconnect": "複製斷開",
    "extCopyEnable": "複製啟用",
    "extCopyInspect": "複製檢查",
    "extCopyPreview": "複製預覽",
    "extCopyRollback": "複製回退預覽",
    "extCopyTrust": "複製信任",
    "extCopyUpdate": "複製更新預覽",
    "extLead": "提供簡短、分步可複製的可替換路徑範本。本靜態頁面不會存取你的電腦、載入外部執行環境或自動執行任何命令——請在終端機自行核對並替換路徑後分步執行。",
    "extMcpDesc": "於下方選擇用戶端。`--home /abs/path/demo` 僅隔離 Magpie-Rust 自身的 `mcp.json`；`--project` 只作用於單一工作區，預設不改寫全域用戶端設定（僅 `--global` 顯式啟用），且絕不開啟工具自動核准。",
    "extMcpDisconnectTitle": "斷開連接（僅移除 \"magpie-rust\"，保留其他伺服器與註解）",
    "extMcpMoreSummary": "檢查狀態 / 探測目錄 與 斷開回退（獨立操作）",
    "extMcpRegisterTitle": "1. 將後端登記到 Magpie-Rust 的 mcp.json",
    "extCopyRegister": "複製登記",
    "extMcpStep1": "2. 預覽用戶端變更，不寫入檔案",
    "extMcpStatusTitle": "查看用戶端設定狀態",
    "extCopyStatus": "複製狀態",
    "extMcpCheckTitle": "啟動 local 讀取工具清單，不呼叫工具",
    "extCopyCheck": "複製探測",
    "extMcpStep2": "3. 確認預覽無誤後單獨連接",
    "extMcpTag": "MCP 用戶端綁定 · 純 RUST（無需 BUN）",
    "extMcpTitle": "選擇用戶端：先預覽，再單獨連接",
    "extNoteClaude": "**核准與範圍：** 專案 `.mcp.json` 在 Claude Code 維持 `Pending approval`，絕不寫入 `enableAllProjectMcpServers`；與 `~/.claude/settings.json` 分離。",
    "extNoteCodex": "**核准與範圍：** 專案 `.codex/config.toml` 須在 Codex 將專案標記為受信任後才載入（絕不設定 `approval_policy` 或 `sandbox_mode`），並無損保留 `args` 內 `#` 註解。",
    "extNoteCursor": "**核准與範圍：** 保留 Cursor 預設的逐工具確認提示。`disconnect` 對既有或已編輯檔案保留 `\"mcpServers\": {}`。",
    "extNoteGemini": "**核准與範圍：** 刻意省略 `trust` 以維持 Gemini CLI 逐工具確認，別名 `magpie-rust` 避開 `_` 符合原則解析。若全域 `~/.gemini/settings.json` 已有 `.magpie-rust.json` 代理標記，請改用 `--project`。",
    "extNoteOpencode": "**衝突與核准：** 使用 OpenCode v2 巢狀 `mcp.servers[\"magpie-rust\"]`，絕不寫入 `permission: \"allow\"`。與 OpenWork（扁平 `mcp.<name>`）共用 `<DIR>/opencode.jsonc`，不可混用於同一目錄（`all --project` 會攔截衝突）。",
    "extNoteOpenwork": "**OpenWork 範圍、衝突與確認：** OpenWork 用戶端目標必須使用 `--project <WORKSPACE>`（不可單獨用 `--home` 或 `--global`；命令前方的 `--home /abs/path/demo` 僅隔離 Magpie-Rust 自身的 `mcp.json`）。拒絕 UTF-8 BOM、絕不修改 `runtime.sqlite`，且於 `opencode.jsonc` 與 OpenCode v2 `mcp.servers` 衝突。連接後請點擊 **Reload engine** 並逐工具確認。",
    "extPlugDesc": "核心閘道與 MCP 路由 **無需 Bun**；僅執行本地 JS/TS 外掛時才需另行安裝 Bun（以目前使用者權限執行，非沙箱）。每步獨立執行，切勿將 `inspect` 盲目直接串接 `trust`。",
    "extPlugDisableTitle": "停用外掛（保留原始碼目錄）",
    "extPlugMoreSummary": "切換版本、回退或停用（獨立操作）",
    "extPlugNote": "`update` 與 `rollback` 會先 `--json` 輸出審閱摘要，再由你手動執行 `--accept REVIEW` 並重新 `enable`（舊工作階段隨即失效）。`disable`/`uninstall` 停止呼叫且不刪除原始碼目錄；npm 壓縮檔可先用 `plugin host unpack` 核對 SHA-512。",
    "extPlugRollbackTitle": "預覽單步回退（唯讀）",
    "extPlugStep1": "1. 離線檢查原始碼（唯讀，不執行 JS）",
    "extPlugStep2": "2. 審閱原始碼並填入摘要後手動信任（信任後仍為停用）",
    "extPlugStep3": "3. 顯式啟用並接入目前所選用戶端的 MCP 路由",
    "extPlugTag": "本地 BUN 外掛 · BUN 僅按需",
    "extPlugTitle": "離線檢查、人工核對 SHA-256 後信任，再單獨啟用",
    "extPlugUpdateTitle": "預覽版本切換（唯讀）",
    "extRuleBun": "**Bun 僅按需與 SSE 掛鉤邊界：** 純 Rust 涵蓋閘道、`mcp serve`、選用 `mcp hub`、`--on-demand`、`mcp-client` 與原生 `block-patterns`。本地 Bun 補充已審閱 MCP 工具、回送 Chat 供應商（`plugin host serve`）、離線 `check-middleware` 及顯式單模型回送 `POST /v1/chat/completions` 中介軟體（預設關閉：緩衝 JSON 的 `request`/`response`/`both` 純文字，或獨立 SSE `event` 掛鉤僅改寫 `choices[].delta.content` 文字增量）。",
    "extRuleCoexist": "**與原版 Magpie 共存：** 原版 `yetone/magpie` 可持續在獨立回送埠（如 `127.0.0.1:3425`）處理外掛登入、Library 或未涵蓋掛鉤，再以 `plugin add` 橋接所選 Chat/SSE 模型。`--home` 隔離 Magpie-Rust 登記；存在活躍 `.magpie-rust.json` 代理標記時，`mcp-client` 拒絕改寫對應全域檔案。",
    "extRuleConfirm": "**逐工具確認與 MCP Hub SSE：** `mcp-client` 絕不寫入 `trust: true`、`permission: \"allow\"`、`approval_policy` 或 `enableAllProjectMcpServers`。`--on-demand` `find_tools` 不執行工具；`mcp hub --on-demand` 透過 GET SSE 推送 `notifications/tools/list_changed`（每工作階段 1 條串流，無事件重播、無進度轉發、無資源訂閱、無 MCP OAuth）。",
    "extRuleConflict": "**OpenWork 與 OpenCode 檔案衝突與逐工具確認：** 兩者共用 `opencode.jsonc`，但 OpenWork 用扁平 `mcp.<name>`（無 UTF-8 BOM）而 OpenCode v2 用巢狀 `mcp.servers.<name>`。`mcp-client` 拒絕混寫（`all --project` 攔截衝突）且絕不寫自動核准旗標，每次呼叫仍須用戶端逐工具確認。",
    "extRuleOpenworkScope": "**OpenWork --project 與 Magpie-Rust --home 區分：** OpenWork 用戶端設定必須指定 `--project <WORKSPACE>`（不可單用 `--home` 或 `--global`）；命令前方的 `--home /abs/path/demo` 只隔離 Magpie-Rust 自身的 `mcp.json`。絕不修改 `runtime.sqlite`，連接後請於 OpenWork 點擊 **Reload engine**。",
    "extRuleSseLimit": "**閘道 SSE 掛鉤與外掛支援邊界：** `--middleware-hook event` 不支援事件篩選/丟棄、改寫選項索引/結束原因/工具參數、非文字內容、其他協定或與 `request` 掛鉤組合。不支援範圍：自動下載外掛、外掛 OAuth 登入、Library/技能同步、執行期 UI 頁面、自訂 Agent 介面卡、多路由/帳號/用量 JS 掛鉤及雲端同步。",
    "extTargetClaude": "用戶端目標：<DIR>/.mcp.json（--project）· 或 <HOME>/.claude.json（--home / --global）",
    "extTargetCodex": "用戶端目標：<DIR>/.codex/config.toml（--project）· 或 <HOME>/.codex/config.toml（--home / --global）",
    "extTargetCursor": "用戶端目標：<DIR>/.cursor/mcp.json（--project）· 或 <HOME>/.cursor/mcp.json（--home / --global）",
    "extTargetGemini": "用戶端目標：<DIR>/.gemini/settings.json（--project）· 或 <HOME>/.gemini/settings.json（--home / --global）",
    "extTargetOpencode": "用戶端目標：<DIR>/opencode.jsonc（v2 mcp.servers）· 或 <HOME>/.config/opencode/opencode.jsonc",
    "extTargetOpenwork": "用戶端目標：<WORKSPACE>/opencode.jsonc（必須 --project；扁平 mcp.<name>，UTF-8 無 BOM）",
    "extTitle": "本地外掛與 MCP 快速上手",
    "features": "功能",
    "flag": "參數",
    "focus": "為什麼比 Magpie 做得更少？",
    "footer": "獨立開源專案，與 yetone/magpie 無隸屬關係。不使用外部字型、外部腳本或追蹤器。",
    "guide": "部署指南",
    "headline": "遇 HTTP 429 可切換備援，收到 503 預設不重送付費 POST；內建純 Rust MCP 路由並支援選用本地 Bun 外掛。先執行 plugin host login，再執行 plugin host serve --oauth 讀取已保存會話；Library 同步與意圖路由仍可與 yetone/magpie 共存。",
    "health": "GET /healthz 返回 200 ok 表示閘道在執行，不檢測上游或認證資訊。",
    "heroValue": "用一個本機 Rust 閘道，為 Claude Code、Codex、OpenCode 與 Gemini CLI 統一接入 API 金鑰、本機模型與支援的 OAuth 登入。在桌面版或用 provider update 單獨編輯一個供應商。",
    "install": "安裝",
    "installer": "支援 Homebrew（brew trust wnzai/tap && brew install wnzai/tap/magpie-rust）或安裝腳本（驗證 v0.14.13 的 .sha256 到 ~/.local/bin）。",
    "intro": "Magpie-Rust 是獨立的 Rust 本機閘道（與 yetone/magpie 無官方隸屬關係），為 Claude Code、Codex、OpenCode 與 Gemini CLI 統一設定 API 金鑰、本機模型或支援的 OAuth 登入，支援 429 切換備援且 503 預設不重送付費 POST。",
    "keys": "只設定可信任的網址。每次嘗試都會轉送原始請求本文及 Authorization 或 x-api-key。無遙測。",
    "language": "語言",
    "limits": "重新啟動會清空記憶體，最多 4096 個任務及 4096 個有效摘要。無內建驗證或負載平衡。",
    "linkChangelog": "完整 CHANGELOG",
    "linkContribute": "參與貢獻",
    "linkDiscussions": "社群討論",
    "linkIssues": "開放的 Issue",
    "linkPrs": "開放的 PR",
    "linkReleaseNotes": "v0.14.13 發行說明",
    "linkReleaseNotesPrev": "v0.14.9 發佈說明",
    "linkReportBug": "回報問題",
    "linkRequestFeat": "建議功能",
    "logs": "stderr 的 JSON 日誌（request、response_usage）不記錄查詢串、正文、提示詞、模型文字、認證資訊和原始任務 ID。",
    "mRowClientPlugins": "用戶端外掛",
    "mRowClientPluginsDesc": "不支援 Library 同步 Claude 外掛或 Pi 套件，也不自動下載外掛。用戶端擴充請自行管理，或與原版 Magpie 共存。",
    "mRowClients": "用戶端設定",
    "mRowClientsDesc": "閘道代理內建 Claude Code、Codex、OpenCode、Gemini CLI 介面卡；mcp-client 另支援 OpenWork 與 Cursor（共 6 個用戶端，預設隔離）。Pi 等其他整合請保留原版 Magpie。",
    "mRowExt": "外掛工具與擴充",
    "mRowExtDesc": "選用本地 Bun 外掛宿主（`plugin host inspect`/`trust`/`enable`/`mcp` 及 `update`/`rollback`）透過 MCP stdio 提供已審閱的 JS/TS 工具（Bun 僅按需；以目前使用者權限執行，非沙箱）。執行期 UI 頁面、自訂 Agent 介面卡、共享 JS 工作階段或背景服務請保留原版 Magpie。",
    "mRowGroups": "群組路由",
    "mRowGroupsDesc": "手動重建單層群組：`order` 對應 `failover`，`rotate` 對應 `round-robin`，核對 `usage` 和 `pace` 設定。缺少 `smart`、巢狀群組與意圖分類器。",
    "mRowKeys": "API 金鑰與模型",
    "mRowKeysDesc": "透過 `import-magpie` 匯入支援的 Anthropic Messages、OpenAI Chat 和 Responses 供應商、金鑰池、模型清單和 `quotaGroups`。檢查略過的項目。在桌面版或用 `provider update` 單獨編輯一個供應商。",
    "mRowMcp": "MCP 與資源庫",
    "mRowMcpDesc": "內建純 Rust MCP stdio 路由（`mcp serve`）、選用本機驗證 MCP Hub（`mcp hub`，`--share-stateless` 顯式開啟）、`--on-demand` 按需探索、`mcp doctor --probe` 主動探測、`mcp pin` 工具鎖定、6 用戶端 `mcp-client` 與桌面「擴充功能」分頁（均無需 Bun）。Library 共享技能、MCP OAuth、事件重播與資源訂閱請保留原版 Magpie。",
    "mRowMiddleware": "閘道中介軟體",
    "mRowMiddlewareDesc": "原生 `block-patterns`（`guard on rules.json`）以純 Rust 執行、無需 Bun。選用本地 Bun 中介軟體支援離線 `plugin host check-middleware`（`onRequest`/`onProvider`/`onEvent`/`onResponse`）與顯式單模型回送 Chat 掛鉤（預設關閉：緩衝 JSON 的 `request`/`response`/`both` 純文字，或獨立 SSE `event` 掛鉤僅改寫 `choices[].delta.content` 文字增量，不支援事件篩選/丟棄或與 `request` 組合）。多協定/多路由或帳號用量 JS 掛鉤請保留原版 Magpie。",
    "mRowOAuth": "OAuth 與登入",
    "mRowOAuthDesc": "可匯入 Codex、Claude 或 Gemini 憑證（`auth import` 或 `import-magpie`，加 `--no-logins` 可略過），並核對模型與協定。Copilot 和外掛登入請繼續使用原版 Magpie。",
    "mRowProvPlugins": "供應商外掛",
    "mRowProvPluginsDesc": "選用本地 Bun 供應商宿主（`plugin host serve`，Bun 僅按需安裝）執行經審閱並以 SHA-256 信任的 OpenAI 相容 Chat Completions 與 SSE 外掛。外掛 OAuth 登入、權杖更新、pi 套件或非 Chat SDK 可與原版 Magpie 共存並透過 `plugin add` 回送橋接。",
    "mRowShare": "共享與同步",
    "mRowShareDesc": "區域網路呼叫端金鑰支援每日 token 和每月美元額度。遠端設定及 WebDAV 或 S3 同步請保留原版 Magpie。",
    "mock": "使用本機模擬伺服器錄製的展示",
    "navChanges": "版本變更",
    "navCompare": "遷移對照",
    "navDemo": "模擬展示",
    "navDownload": "下載",
    "navExample": "429 與 503",
    "navExtensions": "外掛與 MCP",
    "noPcBody": "現在即可在下方安全體驗暫停與恢復，或複製桌面端下載連結傳到 macOS、Windows 或 Linux 電腦。",
    "noPcTitle": "電腦上還沒安裝 Magpie-Rust？",
    "oauthMockCaption": "脫敏 OAuth 狀態範例 · 僅模擬資料",
    "offline": "離線演示",
    "osDetected": "已符合目前系統",
    "osDetectedUnknown": "全平台",
    "osDownloadAndroid": "下載 Android 伴侶 APK (v0.14.13)",
    "osDownloadIos": "透過區網 HTTPS 配對 (PWA)",
    "osDownloadLinux": "下載 Linux x64 安裝檔 (.AppImage)",
    "osDownloadMac": "下載 macOS arm64 安裝檔 (.dmg)",
    "osDownloadUnknown": "選擇您的平台 (v0.14.13)",
    "osDownloadWin": "下載 Windows x64 安裝檔 (.msi)",
    "osMetaAndroid": "已簽章 Android 區網伴侶 APK（須先於 macOS、Windows 或 Linux 執行桌面／CLI 閘道）。側載前請驗證 .sha256。",
    "osMetaIos": "iOS 使用區網 HTTPS 伴侶 PWA（無 App Store 應用；須先於 macOS、Windows 或 Linux 執行桌面／CLI 閘道）。",
    "osMetaLinux": "v0.14.13 AppImage（Releases 另含 .deb 與 CLI .tar.gz）· 請核對 SHA256SUMS.txt。",
    "osMetaMac": "先對照 SHA256SUMS.txt 核對 DMG。DMG 未簽署，內含的 .app 僅有 ad-hoc 臨時簽章，無 Apple Developer ID 簽章或公證。臨時簽章無法證明開發者身分。Gatekeeper 可能阻止啟動。",
    "osMetaUnknown": "請於下方選擇 macOS、Windows、Linux 或 Android 安裝檔，並於安裝前核對 SHA256SUMS.txt。",
    "osMetaWin": "v0.14.13 未簽署安裝檔（Releases 另含 .exe 與 CLI .zip）· 請用 Get-FileHash 驗證。",
    "pageTitle": "Magpie-Rust · 獨立的 Rust 本機編程 CLI 閘道",
    "phoneBadge": "PWA · 區網 HTTPS",
    "phoneMockCaption": "手機伴侶端介面範例 · mock.local",
    "phoneStep1Body": "在同一台電腦執行 companion.py（HTTPS :9443），憑證須受本手機信任，且 SAN 包含該電腦的私有區網 IP。",
    "phoneStep1Title": "可信 HTTPS 憑證",
    "phoneStep2Body": "120 秒內掃描終端機 QR Code（或貼上一次 HTTPS 連結）。連結不含上游金鑰，僅建立一個 24 小時 HttpOnly 工作階段。",
    "phoneStep2Title": "一次性連結或 QR Code",
    "phoneStep3Body": "預設為唯讀。若要在手機上暫停或恢復，電腦端的閘道與 companion 必須共用同一個 --control-dir。",
    "phoneStep3Title": "選用控制",
    "phoneSub": "閘道維持在本機 127.0.0.1。在可信區域網路內，滿足以下三個實際前提即可在手機配對。",
    "phoneTitle": "與已安裝的閘道配對",
    "platforms": "支援平臺",
    "privacy": "隱私與限制",
    "ps1Desc": "執行 magpie-rust privacy on 按需開啟。送出前將 API 金鑰、私鑰、權杖、電子郵件與有效卡號／證件號替換為穩定佔位符 {{API_KEY_xxxx}}，並於 JSON、SSE 與跨協定工具呼叫中還原，原文僅留於程序記憶體。",
    "ps1Tag": "記憶體級隱私脫敏",
    "ps1Title": "敏感資訊離機前自動替換，回覆中無損還原。",
    "ps2Desc": "預設關閉（僅監聽 127.0.0.1）。開啟 share on 後可簽發以 SHA-256 雜湊保存的呼叫端金鑰，設定每日 token、每月美元與可用模型上限。遠端設定與 WebDAV/S3 同步請保留原版 Magpie。",
    "ps2Tag": "區域網路共享 + 呼叫方限額",
    "ps2Title": "區網共享閘道，無需交出原始上游 Key。",
    "psLead": "原文僅存記憶體不落盤，支援獨立限額的區域網路共享，並用 pace 路由優先消化即將重置的額度。",
    "psTitle": "隱私脫敏與區域網路共享",
    "release": "發行版本",
    "required": "必填",
    "retry": "預設僅於連線失敗、HTTP 429 或明確額度耗盡（402/422）時依序嘗試備援。遇到 5xx／逾時等模糊 POST 錯誤預設不重送，需明確啟用 --shared-idempotency + Idempotency-Key 或 --failover-on-5xx。串流開始後或空 HTTP 200 不重試。",
    "scene429": "429 切換備援",
    "scene503": "503 預設不重送",
    "sceneBridge": "跨協定橋接",
    "sceneLoop": "攔截死迴圈",
    "scenePause": "手機暫停門控",
    "scope": "Magpie-Rust 聚焦本地路由、單層容錯移轉群組、協定橋接、預算與區域網路暫停控制，並內建純 Rust MCP 路由/Hub 及按需啟用的本地 Bun 外掛宿主（僅執行 JS/TS 外掛時需 Bun）。它刻意省略外掛登入、Library 技能同步、執行期 UI 頁面、意圖路由與雲端同步，且可與原版 yetone/magpie 共存。",
    "scopeCanBadge": "可直接遷移",
    "scopeCanBody": "`import-magpie` 可匯入支援的 Anthropic Messages、OpenAI Chat 和 Responses 供應商、多金鑰池、模型清單與 `quotaGroups`（可用 `--no-logins` 略過 OAuth 憑證）。",
    "scopeCanTitle": "匯入支援的供應商與金鑰池",
    "scopeKeepBadge": "保留 / 共存原版",
    "scopeKeepBody": "需要外掛 OAuth 登入與自動更新、Library 用戶端外掛或共享技能同步、執行期 UI 頁面與自訂 Agent 介面卡、Copilot 登入、`smart`/巢狀/意圖路由或 WebDAV/S3 同步時，請保留原版 `yetone/magpie` 並與其共存。",
    "scopeKeepTitle": "外掛登入、Library、Copilot 與雲端同步",
    "scopeManualBadge": "需手動 / 部分支援",
    "scopeManualBody": "手動重建單層群組（`order`→`failover`、`rotate`→`round-robin`；確認 `usage`/`pace`）。支援 Codex/Claude/Gemini OAuth、6 用戶端 `mcp-client` 與 MCP stdio/Hub，以及按需啟用的本地 Bun 工具外掛、Chat 供應商宿主與回送 Chat 中介軟體（僅執行本地外掛時需 Bun）。",
    "scopeManualTitle": "群組、OAuth、MCP 與本地 Bun 外掛",
    "seeDesktopSteps": "查看電腦端步驟",
    "skip": "跳到正文",
    "source": "用穩定版 Rust 和 Cargo 從原始碼建置",
    "stKeep": "保留原版",
    "stManual": "需手動 / 部分",
    "stMigratable": "可遷移",
    "starBannerBody": "Magpie-Rust 採 MIT 授權獨立開源，與 yetone/magpie 無官方隸屬關係。歡迎檢視開放的 PR、提出 Issue 或參與貢獻。",
    "starBannerTitle": "檢視原始碼、回報問題或提交 PR",
    "starCta": "Star",
    "starHero": "點個 Star",
    "startTitle": "一分鐘跑起來",
    "stream": "JSON 與 SSE 保持位元組順序。若 tool_calls 結束卻沒有工具增量或上游斷線，會以錯誤結束串流。串流開始後不重試。",
    "tabDashboard": "儀表板",
    "tabDesktop": "電腦 · 安裝",
    "tabPhone": "手機 · 配對",
    "tabSetup": "連接用戶端",
    "tests": "依賴安裝後，本地測試可離線回放真實用戶端請求，無需模型。",
    "themeToggle": "切換深色模式",
    "troubleCertBody": "手機必須信任簽發該憑證的 CA，且憑證 SAN 須包含電腦的私有 IPv4 位址（RFC 1918）。確認同區網後再重試。",
    "troubleCertBtn": "HTTPS / 憑證遭封鎖",
    "troubleCertHead": "憑證不受信任或區網 IP 不符",
    "troubleControlBody": "未同時指定相同 --control-dir 時不會顯示控制鈕。若出現「操作未確認 (503)」，請停止 companion.py，將 magpie-rust.gate 重設為 active 0 並重啟。",
    "troubleControlBtn": "沒有暫停鈕 / 操作未確認",
    "troubleControlHead": "目前為唯讀模式，或閘控檔未確認",
    "troubleExpiredBody": "QR 片段僅限 120 秒內單次兌換。請在電腦端重新啟動 companion.py 取得新 QR，勿先在其他瀏覽器開啟連結。",
    "troubleExpiredBtn": "QR 過期 / 請重新配對",
    "troubleExpiredHead": "一次性連結已過期或已使用",
    "troubleTitle": "配對或控制失敗？點選你看到的狀態：",
    "tryDemoCta": "體驗模擬展示",
    "unofficialBadge": "獨立專案 · 非官方",
    "unofficialNotice": "無官方隸屬關係，也未獲其背書：",
    "usage": "預算只計算請求次數和請求本文位元組。輸出位元組和上游報告的 token 僅用於統計。估算用量不能作為帳單或節省金額的依據。",
    "v011ChDesktop": "桌面版 macOS",
    "v011ChScript": "安裝腳本",
    "v011ChWin": "Windows ZIP",
    "v011HybridDesc": "將支援的 OAuth 供應商排在同一路由群組的 API 金鑰供應商之前。遇 429、額度耗盡或刷新失敗時可切換至備援 API 金鑰並標註 x-magpie-provider（付費備援可能產生費用）。",
    "v011HybridTag": "混合容錯移轉 · 訂閱 → API",
    "v011HybridTitle": "先用訂閱額度，遇 429 再切 API 金鑰備援。",
    "v011Lead": "以 Rust 匯入本機已登入的 Codex、Claude 或 Gemini CLI 憑證，於路由群組設定訂閱優先與 API 金鑰備援，並檢視對應安裝管道的升級指令。",
    "v011MetaExpired": "API 備援生效中 · magpie-rust auth import gemini",
    "v011MetaExpiring": "臨近到期主動單飛更新",
    "v011MetaValid": "2 小時後到期 · 自動更新就緒",
    "v011OAuthDesc": "可將已登入的 CLI 憑證匯入 ~/.config/magpie-rust/magpie.json（Unix 權限 0600）。stdout、stderr、日誌、--json 與 /api/status 不會輸出權杖、電子郵件或帳號 ID。Copilot 與外掛登入請保留原版 Magpie。",
    "v011OAuthTag": "支援的 OAuth 憑證 · 脫敏狀態輸出",
    "v011OAuthTitle": "支援 Codex、Claude、Gemini 的臨期預刷新與單飛 401 刷新。",
    "v011StateExpired": "已過期",
    "v011StateExpiring": "即將到期",
    "v011StateValid": "有效",
    "v011Title": "支援的 OAuth 匯入、混合故障轉移與分管道升級",
    "v011UpgradeDesc": "每 24 小時檢查穩定版發行，不送出遙測、不靜默安裝，並保留 ~/.config/magpie-rust 設定。升級後若舊版背景閘道仍在執行，請執行 magpie-rust down && magpie-rust up。",
    "v011UpgradeNote": "隨時執行 magpie-rust update 查看偵測到的安裝管道；設定 MAGPIE_RUST_NO_UPDATE_CHECK=1 可停用背景檢查。",
    "v011UpgradeTag": "管道感知升級 · 絕不靜默安裝",
    "v011UpgradeTitle": "magpie-rust update 自動偵測安裝管道，提供對應升級指令。",
    "verified": "本機實測",
    "verifiedDetail": "本機基線：v0.14.2 macOS arm64 local baseline carried forward through v0.14.13: CLI 7.78 MiB (8,154,656 B), idle RSS 5.4 MiB (12.3 MiB loaded), Apple M5 loopback mock JSON p50 +62 µs, SSE p50 +78 µs · historical local DMG measurement 7.79 MiB (8,168,253 B), not a public release artifact; public release DMG size varies by release.",
    "verifyStep1Body": "開啟 Magpie-Rust Desktop 後，確認頂部顯示 Running on 127.0.0.1:8787。關閉視窗後系統匣選單仍會維持執行。",
    "verifyStep1Title": "桌面視窗與系統匣",
    "verifyStep2Body": "執行 curl http://127.0.0.1:8787/healthz，回傳 200 ok 表示本機閘道正在監聽（不會連線到上游）。",
    "verifyStep2Title": "檢查 /healthz",
    "verifyStep3Body": "檢查連接埠連通性、TCP 延遲、舊版閘道版本提示，以及 Claude Code、Codex、OpenCode 或 Gemini CLI 接線狀態。",
    "verifyStep3Title": "執行 magpie-rust doctor",
    "whyLead": "切換前請對照固定版本 yetone/magpie v0.1.7847。Magpie-Rust 現已涵蓋純 Rust MCP 路由與按需本地 Bun 外掛，並可與原版 yetone/magpie 共存，保留外掛登入、Library 同步、Copilot 或意圖路由。",
    "whyTitle": "哪些功能可以遷移？",
    "window": "時間視窗內，方法、路徑、查詢串、認證資訊、任務和請求本文都相同的請求超過上限時，轉發前即攔截（duplicate_request）。",
    "windows": "下載 ZIP 和 .sha256，用 Get-FileHash 驗證。",
    "wiring": "桌面端與 CLI 使用相同的端點設定方式。操作前先關閉用戶端。連線時會備份原檔為 .magpie-rust.bak 並寫入 .magpie-rust.json 標記；中斷會還原原用戶端檔案或移除新建檔案（連線後若有手動編輯請先合併）。已匯入的供應商設定保留於 ~/.config/magpie-rust/magpie.json。可用 --home DIR 隔離執行。",
    "wizardTitle": "設定 Magpie-Rust"
  },
  "ja": {
    "agentLead": "この一文を Claude Code・Codex・OpenCode に貼り付けてください。",
    "agentPrompt": "github.com/wnzai/magpie-rust から magpie-rust をインストールし（brew trust wnzai/tap && brew install wnzai/tap/magpie-rust またはチェックサム検証付きインストーラー）、magpie-rust provider add でプロバイダーを追加、フェイルオーバーグループを作成して magpie-rust claude group/<name> を設定し、magpie-rust up と magpie-rust doctor を実行した後、課金リクエストを発生させずに magpie-rust quota を表示してください。",
    "agentTitle": "エージェントにインストールさせる",
    "allPlatforms": "全プラットフォーム ↓",
    "androidTestBadge": "Android APK · 正式オフライン署名",
    "androidTestLink": "Android APK をダウンロード ↗",
    "androidTestNote": "ローカル固定鍵で署名された正式 APK です（ストア配信ではありません）。導入前に .sha256 と固定証明書指紋を確認するか、LAN PWA をご利用ください。",
    "archControl": "デスクトップトレイ / Android 伴侶（LAN HTTPS）",
    "archGate": "一時停止 / 再開ゲート（magpie-rust.gate · HTTP 503）",
    "archGateway": "Magpie-Rust ローカルゲートウェイ（127.0.0.1:8787 · 上限＋重複遮断＋双方向変換）",
    "archUpstream": "主 / バックアップ上流 API",
    "architecture": "仕組み",
    "artifacts": "macOS では、まず同じリリースの SHA256SUMS.txt と DMG の SHA-256 を照合してください。DMG は未署名です。マウント後、内部の .app に対して codesign --verify --deep --strict を実行します。アプリと 2 つの実行ファイルは ad-hoc 署名のみで、Apple Developer ID による署名も Apple の公証もありません。この署名は開発者の身元を証明できず、Gatekeeper が起動を許可する保証もありません。",
    "b2Desc": "API キーやローカルモデルを追加し、単層グループの作成、対応 CLI との接続、プロファイル保存、トークン台帳の確認を行えます。台帳は過去のリクエストを自動的に圧縮し、バックアップを保持します。",
    "b2Tag": "CLI ワークフロー",
    "b2Title": "ローカルゲートウェイ向けの簡潔なコマンド。",
    "b4Desc": "重複ウィンドウ内の同一リクエストや X-Magpie-Task-Id の上限超過は、上流へ送る前にローカルで HTTP 400（x-should-retry: false）として拒否します。任意の LAN HTTPS コンパニオンで PAUSE を押すと、処理中の応答を完了しつつ新規リクエストを HTTP 503 で停止します。",
    "b4Tag": "ローカル保護と LAN 一時停止ゲート",
    "b4Title": "重複ループは HTTP 400 で遮断。スマホから LAN 経由で 503 停止。",
    "bridgeDesc": "同一プロトコルはそのまま転送し、明示的な /bridge/v1/* で認証情報を分離しつつ Messages ↔ Chat と Responses → Messages を変換します。5xx POST の自動再送は既定で無効です。",
    "bridgeTitle": "OpenAI ↔ Anthropic 変換と 503 既定非再送",
    "budget": "利用上限",
    "cAgents": "エージェント → provider/model",
    "cAgentsHint": "クリックで切替",
    "cBreakerHint": "押してみてください。新しいリクエストはローカルで HTTP 503、処理中のターンは完了します。",
    "cBudget": "タスク上限 · refactor-42",
    "cLog503Client": "503 を返却 · 予備への送信は 0 件",
    "cLog503Skip": "ambiguous_5xx_post · 有料 POST は既定で再送しない",
    "cLogBind": "{route} に割り当て",
    "cLogBridged": "{from} → {to} に変換",
    "cLogBudget": "task_requests_exceeded · ローカルで拒否",
    "cLogDup": "duplicate_request · ループをローカルで遮断",
    "cLogFailover": "フェイルオーバー → {to}",
    "cLogLimited": "レート制限 · 次のアカウントを試行",
    "cLogPauseOn": "スマホ遮断が有効 · 処理中のターンは完了まで継続",
    "cLogPaused": "一時停止中 · ローカルで拒否、上流は呼びません",
    "cLogProfile": "プロファイル {profile} を有効化 · 全エージェントを再割り当て",
    "cLogReset": "シミュレーションをリセット",
    "cLogResume": "再開 · 転送を再開",
    "cLogRouted": "{route} へルーティング",
    "cLoop": "ループを再現 ×4",
    "cPause": "スマホで遮断",
    "cPaused": "❚❚ 一時停止",
    "cPoolStat": "503 POST 再送",
    "cQuota": "クォータ · トークン",
    "cReset": "リセット",
    "cResume": "再開",
    "cRunning": "● 稼働中",
    "cSend": "リクエスト送信",
    "cSim429": "429 を模擬",
    "cSim503": "503 を模擬",
    "caps": "本文のバイト数をリクエストごとに、合計バイト数と回数を X-Magpie-Task-Idごとに制限します。",
    "chg0127Body": "Unix と Windows の `up`・`down`・`status`・`doctor`・`quota` で `SIGKILL` 後に残った `live-gateways/` と古いリースファイルを自動整理。`OPENCODE_CONFIG` なしで `~/.config/opencode/opencode.jsonc` を自動検出し `disconnect` でバイト単位に復元、APK の `SHA256SUMS.txt` アップロード競合も解消。OAuth singleflight リフレッシュ、ハイブリッドフェイルオーバー、サブスクリプション更新状態の可視性を強化。",
    "chg0127Title": "前回パッチ · v0.14.9",
    "chg0130Body": "v0.14.13 では、制限付き Codex Responses デコード、Antigravity ツール結果の保持、任意のアカウント割当表示、WebSocket probe 処理、プロバイダーレジストリ経由のルーティングとダッシュボード修正を行いました。",
    "chg0130Title": "v0.14.13 の変更点",
    "cliKeyOnly": "未設定（CLI／環境変数のみ）",
    "cmpColDecision": "移行判断（yetone/magpie v0.1.7847 との比較）",
    "cmpColStatus": "対応状況",
    "cmpColWorkflow": "機能",
    "cmpRefLink": "本家リファレンス（v0.1.7847）",
    "cmpTableLabel": "比較表",
    "cmpScrollHint": "左右にスワイプして列を比較",
    "cmpTestLink": "移行テストコード",
    "companion": "スマホから状態確認とローカル一時停止ゲートを操作するための任意の LAN HTTPS コンパニオンです。オフラインモードは UI のみ保持します。",
    "contribBody": "公開済みの変更履歴を確認し、バグや互換性の課題を報告、進行中の Pull Request を確認したり貢献ガイドを参照できます。",
    "contribTag": "コミュニティ · PR と ISSUE",
    "contribTitle": "Issue・PR・コントリビューション",
    "copied": "コピー済み",
    "copiedLink": "✓ コピーしました",
    "copyInstall": "コピー",
    "copyPrompt": "プロンプトをコピー",
    "copyReleaseLink": "PC 向けリンクをコピー",
    "custom": "Codex のカスタムプロバイダー",
    "default": "既定値",
    "demoBadge": "ブラウザ内シミュレーション · 模擬データのみ · ローカル接続なし",
    "demoTag": "シミュレーション",
    "desktopMockCaption": "デスクトップ画面サンプル · ローカル模擬データ",
    "desktopStartSub": "OS を選んで Magpie-Rust Desktop v0.14.13 または Homebrew / CLI を導入し、接続前にローカルで確認してください。",
    "desktopStartTitle": "お使いの OS 向けに入手し、稼働を確認",
    "desktopText": "Tauri 2 から同じ magpie-rust を起動・停止し、magpie-rust init と同じ設定を書き込めます。接続コマンドのコピーや上限・重複判定期間の変更が可能です。ダッシュボードは毎秒 GET /api/status で予算・接続性・p50/p99 レイテンシ・直近リクエストを表示し、拒否時は理由を示します。オフライン優先の拡張機能タブでは MCP バックエンドとローカルプラグインの信頼状態を確認し、確認付きで有効/無効を切り替え、明示的な読み取り専用接続チェックを実行できます。テーマは OS に連動し 8 言語に対応します。",
    "disabled": "2,000 (0 で無効)",
    "dlAndroid": "LAN コンパニオン · 署名済み .apk",
    "dlTitle": "v0.14.13 をダウンロード",
    "dockerText": "Compose はホストのループバック（127.0.0.1:8787）にのみ公開します。コンテナから届く転送先を指定し、外部公開前に認証と TLS を追加してください。",
    "duplicates": "重複の防止",
    "encoding": "使用量の解析対象は非圧縮 JSON の先頭 1 MiB までです。SSE は各イベント最大 1 MiB で、圧縮時は unsupported_sse_encoding を返します。",
    "env": "環境変数",
    "exCase429": "429 の場合、予備 `p2/m2` が `200` と `x-magpie-provider: p2` を返します。実運用で有料の予備へ切り替えると課金が発生する場合があります。",
    "exCase503": "503 の場合、クライアントは `503`（`x-magpie-failover-skipped` 付き）を受け取り、予備 `p2/m2` への送信は 0 件です。`--shared-idempotency` + `Idempotency-Key` または `--failover-on-5xx` を明示しない限り 5xx POST は再送されません。",
    "exLead": "実際のゲートウェイとローカル模擬サーバーの動作例、および 1 クライアントだけ試した際の復元範囲を示します。",
    "exMockDesc": "以下の結合テストでは、`POST /v1/messages`（モデル `group/safe-g`）をローカル模擬上流 `p1/m1` に送信します（実課金なし）：",
    "exMockTag": "実際のゲートウェイ · ローカル模擬上流",
    "exMockTitle": "429 は予備へ切替。503 は既定で有料 POST を再送しません。",
    "exRevDesc": "先に Claude Code を終了し、`--dry-run --no-logins` で警告を確認します。`--no-logins` を付けない場合、`import-magpie` は `logins.json` の対応ログイン情報もコピーします。",
    "exRevRevert": "**可逆範囲:** `magpie-rust disconnect claude` はクライアント設定の復元（`.magpie-rust.bak` の復元または新規作成ファイルの削除、接続後の手動編集は先に調整）のみを行います。`magpie-rust down` は今回の試用で自らゲートウェイを起動し、他のクライアントが使っていない場合のみ任意で実行してください。既存の `~/.config/magpie-rust/magpie.json` は保持され、不要なら今回追加した項目だけを削除できます。",
    "exRevTag": "クライアントを 1 つ試す · 可逆な移行範囲",
    "exRevTitle": "プレビュー後に 1 クライアントだけ接続し、切断時の復元範囲を確認。",
    "exSimBoundary": "上のブラウザコンソールと下のデスクトップ GIF は模擬データによるデモであり、実際のプロバイダー通信は行いません。",
    "exTitle": "429 切替・503 有料 POST 非再送と可逆な試用範囲",
    "extBoundMoreSummary": "詳細な技術境界を開く（OpenWork 範囲・SSE 制限・対象外機能）",
    "extBoundTag": "競合 · ツールごと確認 · 本家共存",
    "extBoundTitle": "接続前に押さえる境界",
    "extCopyConnect": "接続をコピー",
    "extCopyDisable": "無効化をコピー",
    "extCopyDisconnect": "解除をコピー",
    "extCopyEnable": "有効化をコピー",
    "extCopyInspect": "検査をコピー",
    "extCopyPreview": "プレビューをコピー",
    "extCopyRollback": "戻し確認をコピー",
    "extCopyTrust": "承認をコピー",
    "extCopyUpdate": "更新確認をコピー",
    "extLead": "パスを差し替えて使える短いステップ別コマンド例です。この静的ページは PC へのアクセス、外部ランタイムの読み込み、自動実行を行いません。端末で確認・置換のうえ手順ごとに実行してください。",
    "extMcpDesc": "下でクライアントを選びます。`--home /abs/path/demo` は Magpie-Rust 自身の `mcp.json` を分離し、`--project` は単一ワークスペースのみを対象とします（`--global` 明示時のみ実ホーム編集可、ツール自動承認なし）。",
    "extMcpDisconnectTitle": "接続解除（\"magpie-rust\" のみ削除し他サーバーとコメント保持）",
    "extMcpMoreSummary": "状態確認・カタログ探索 と 接続解除（個別操作）",
    "extMcpRegisterTitle": "1. Magpie-Rust の mcp.json にバックエンドを登録",
    "extCopyRegister": "登録をコピー",
    "extMcpStep1": "2. 書き込まずに変更をプレビュー",
    "extMcpStatusTitle": "クライアントの設定状況を表示",
    "extCopyStatus": "状態をコピー",
    "extMcpCheckTitle": "local を起動してツール一覧のみ取得（実行なし）",
    "extCopyCheck": "一覧取得をコピー",
    "extMcpStep2": "3. プレビュー確認後に個別接続",
    "extMcpTag": "MCP クライアント接続 · 純 RUST（BUN 不要）",
    "extMcpTitle": "クライアントを選択: まずプレビューし、別手順で接続",
    "extNoteClaude": "**承認と範囲:** プロジェクト `.mcp.json` は Claude Code で `Pending approval` のまま維持され、`enableAllProjectMcpServers` は設定しません。`~/.claude/settings.json` とは分離されます。",
    "extNoteCodex": "**承認と範囲:** プロジェクト `.codex/config.toml` は Codex で信頼済みにしてから読み込まれます（`approval_policy`・`sandbox_mode` 未設定）。`args` 内の `#` コメントも保持します。",
    "extNoteCursor": "**承認と範囲:** Cursor 既定のツールごと確認を維持します。`disconnect` は既存・編集済みファイルで `\"mcpServers\": {}` を残します。",
    "extNoteGemini": "**承認と範囲:** ツールごとの確認を保つため `trust` は省略し、別名 `magpie-rust` には `_` を使いません。グローバル `~/.gemini/settings.json` に `.magpie-rust.json` プロキシ印がある場合は `--project` を使用してください。",
    "extNoteOpencode": "**競合と承認:** OpenCode v2 の入れ子 `mcp.servers[\"magpie-rust\"]` を使い、`permission: \"allow\"` は設定しません。OpenWork（フラット `mcp.<name>`）と `<DIR>/opencode.jsonc` が重複するため同一ディレクトリで混在できません（`all --project` が競合を停止）。",
    "extNoteOpenwork": "**OpenWork の範囲・競合・確認:** OpenWork の接続先には `--project <WORKSPACE>` が必須です（`--home` 単体や `--global` は非対応。先頭の `--home /abs/path/demo` は Magpie-Rust 自身の `mcp.json` 分離用です）。UTF-8 BOM を拒否し `runtime.sqlite` には触れず、`opencode.jsonc` で OpenCode v2 `mcp.servers` と競合します。接続後は **Reload engine** を実行し各ツールを個別確認してください。",
    "extPlugDesc": "基本ゲートウェイと MCP ルーティングに **Bun は不要** です。ローカル JS/TS プラグイン使用時のみ Bun を別途導入してください（OS ユーザー権限で動作、非サンドボックス）。`inspect` を `trust` へ盲目的に連結せず手順ごとに確認してください。",
    "extPlugDisableTitle": "プラグインを無効化（ソースディレクトリ保持）",
    "extPlugMoreSummary": "バージョン切替・ロールバック・無効化（個別操作）",
    "extPlugNote": "`update` と `rollback` は先に `--json` で確認ダイジェストを出し、手動の `--accept REVIEW` と再 `enable` が必要です（旧セッションは無効化）。`disable`/`uninstall` はソースを削除せず停止します。npm tarball は `plugin host unpack` で先に SHA-512 を検証できます。",
    "extPlugRollbackTitle": "1 段階ロールバックをプレビュー（読み取り専用）",
    "extPlugStep1": "1. ソース検査（読み取り専用・JS 実行なし）",
    "extPlugStep2": "2. コードとハッシュ確認後に手動承認（まだ無効）",
    "extPlugStep3": "3. 有効化して選択中の MCP クライアントへ公開",
    "extPlugTag": "ローカル BUN プラグイン · BUN は必要時のみ",
    "extPlugTitle": "検査・SHA-256 の手動承認・有効化を分離実行",
    "extPlugUpdateTitle": "バージョン更新をプレビュー（読み取り専用）",
    "extRuleBun": "**Bun は必要時のみ・SSE フック境界:** 純 Rust がゲートウェイ・`mcp serve`・任意 `mcp hub`・`--on-demand`・`mcp-client`・ネイティブ `block-patterns` を担います。ローカル Bun は監査済み MCP ツール、`plugin host serve` Chat プロバイダー、オフライン `check-middleware`、単一モデル・ループバック `POST /v1/chat/completions` ミドルウェア（既定オフ: バッファ JSON の `request`/`response`/`both` テキスト、または別の SSE `event` フックで `choices[].delta.content` テキスト差分のみ書換）を追加します。",
    "extRuleCoexist": "**本家 Magpie との共存:** プラグイン認証や Library、未対応フックは本家 `yetone/magpie` を別ループバックポート（例: `127.0.0.1:3425`）で併用し、選択した Chat/SSE モデルを `plugin add` で橋渡しできます。`--home` で Magpie-Rust 登録を分離し、有効な `.magpie-rust.json` プロキシ印があるグローバル設定は `mcp-client` が書き換えを拒否します。",
    "extRuleConfirm": "**ツールごと確認と MCP Hub SSE:** `mcp-client` は `trust: true`・`permission: \"allow\"`・`approval_policy`・`enableAllProjectMcpServers` を一切書きません。`--on-demand` の `find_tools` はツールを実行せず、`mcp hub --on-demand` は GET SSE で `notifications/tools/list_changed` を配信します（1 セッション 1 ストリーム、イベント再生・進捗転送・リソース購読・MCP OAuth 非対応）。",
    "extRuleConflict": "**OpenWork / OpenCode ファイル競合とツールごと確認:** 両者とも `opencode.jsonc` を使いますが、OpenWork はフラット `mcp.<name>`（UTF-8 BOM 不可）、OpenCode v2 は入れ子 `mcp.servers.<name>` です。`mcp-client` は混在を拒否し（`all --project` で競合停止）、自動承認フラグを書かず各ツール呼び出しはクライアント側の個別確認を保ちます。",
    "extRuleOpenworkScope": "**OpenWork --project と Magpie-Rust --home の違い:** OpenWork のクライアント設定は常に `--project <WORKSPACE>` が必須です（`--home` 単体や `--global` は非対応）。先頭の `--home /abs/path/demo` は Magpie-Rust 自身の `mcp.json` を分離するだけです。`runtime.sqlite` には触れず、接続後は **Reload engine** を実行してください。",
    "extRuleSseLimit": "**ゲートウェイ SSE フックとプラグインの制限:** `--middleware-hook event` はイベントのフィルタ/破棄、choice index・finish reason・ツール引数の書換、非テキスト・他プロトコル、`request` フックとの併用には非対応です。自動ダウンロード・プラグイン OAuth・Library/スキル同期・実行時 UI ページ・独自エージェント連携・複数ルート/アカウント/使用量 JS フック・クラウド同期は対象外です。",
    "extTargetClaude": "対象ファイル: <DIR>/.mcp.json (--project) · または <HOME>/.claude.json (--home / --global)",
    "extTargetCodex": "対象ファイル: <DIR>/.codex/config.toml (--project) · または <HOME>/.codex/config.toml (--home / --global)",
    "extTargetCursor": "対象ファイル: <DIR>/.cursor/mcp.json (--project) · または <HOME>/.cursor/mcp.json (--home / --global)",
    "extTargetGemini": "対象ファイル: <DIR>/.gemini/settings.json (--project) · または <HOME>/.gemini/settings.json (--home / --global)",
    "extTargetOpencode": "対象ファイル: <DIR>/opencode.jsonc (v2 mcp.servers) · または <HOME>/.config/opencode/opencode.jsonc",
    "extTargetOpenwork": "対象ファイル: <WORKSPACE>/opencode.jsonc (--project 必須・フラット mcp.<name>・UTF-8 BOM なし)",
    "extTitle": "ローカルプラグインと MCP クイックスタート",
    "features": "機能",
    "flag": "オプション",
    "focus": "Magpie よりも機能を絞った理由",
    "footer": "独立したオープンソースプロジェクトであり、yetone/magpie とは提携・関連ありません。外部フォント・トラッカー不使用。",
    "guide": "デプロイ手順",
    "headline": "HTTP 429 では予備へ切り替え、503 の有料 POST は既定で再送しません。純 Rust の MCP ルーティングと任意導入のローカル Bun プラグインを備え、plugin host login の後に plugin host serve --oauth で保存済みセッションを読み込みます。Library 同期と意図ルーティングは別の互換領域です。",
    "health": "GET /healthz の 200 ok はゲートウェイの稼働のみを示し、転送先や認証情報は検証しません。",
    "heroValue": "1 つのローカル Rust ゲートウェイで、Claude Code・Codex・OpenCode・Gemini CLI の API キー、ローカルモデル、対応 OAuth ログインを束ねます。デスクトップ版または provider update でプロバイダーを個別に編集できます。",
    "install": "インストール",
    "installer": "Homebrew（brew trust wnzai/tap && brew install wnzai/tap/magpie-rust）またはインストールスクリプト（v0.14.13 の .sha256 を検証し ~/.local/bin へ導入）。",
    "intro": "Magpie-Rust は独立した Rust 製ローカルゲートウェイ（yetone/magpie 非公式・無関係）です。Claude Code、Codex、OpenCode、Gemini CLI 向けに API キー、ローカルモデル、対応 OAuth ログインを束ね、429 での予備切替と 503 POST の既定非再送を提供します。",
    "keys": "信頼できる転送先のみ指定してください。各転送先に元の本文と Authorization または x-api-key が送られます。テレメトリはありません。",
    "language": "言語",
    "limits": "再起動でリセットされ、最大 4096 タスクと 4096 件のダイジェストを保持します。組み込み認証と負荷分散はありません。",
    "linkChangelog": "CHANGELOG 全文",
    "linkContribute": "貢献ガイド",
    "linkDiscussions": "ディスカッション",
    "linkIssues": "未解決の Issue",
    "linkPrs": "未マージの PR",
    "linkReleaseNotes": "v0.14.13 リリースノート",
    "linkReleaseNotesPrev": "v0.14.9 リリースノート",
    "linkReportBug": "バグを報告",
    "linkRequestFeat": "機能を提案",
    "logs": "stderr の JSON ログ（request、response_usage）にクエリ、本文、プロンプト、モデル出力、認証情報、生のタスク ID は残しません。",
    "mRowClientPlugins": "クライアントプラグイン",
    "mRowClientPluginsDesc": "Claude プラグインや Pi パッケージの Library 同期および自動ダウンロードはありません。クライアント側拡張は個別に管理するか本家 Magpie と共存させてください。",
    "mRowClients": "クライアント設定",
    "mRowClientsDesc": "ゲートウェイプロキシは Claude Code・Codex・OpenCode・Gemini CLI に対応し、mcp-client は OpenWork と Cursor も含め 6 クライアントを既定で分離接続します。Pi 等のその他連携は本家 Magpie を維持してください。",
    "mRowExt": "プラグインツールと拡張",
    "mRowExtDesc": "任意導入のローカル Bun プラグインホスト（`plugin host inspect`/`trust`/`enable`/`mcp`、および `update`/`rollback`）が監査済み JS/TS ツールを MCP stdio で公開します（Bun は必要時のみ。OS ユーザー権限で動作しサンドボックスではありません）。実行時 UI ページ・独自エージェント連携・共有 JS セッション・常駐サービスは本家 Magpie を維持してください。",
    "mRowGroups": "グループルーティング",
    "mRowGroupsDesc": "単層グループを作り直します。`order` は `failover`、`rotate` は `round-robin` に変更し、`usage` と `pace` を確認します。`smart`、入れ子、意図分類は未対応です。",
    "mRowKeys": "API キーとモデル",
    "mRowKeysDesc": "`import-magpie` で対応する Anthropic Messages、OpenAI Chat、Responses プロバイダー、キープール、モデル一覧、`quotaGroups` を取り込めます。除外された項目を確認してください。デスクトップ版または `provider update` でプロバイダーを個別に編集できます。",
    "mRowMcp": "MCP とライブラリ",
    "mRowMcpDesc": "純 Rust 内蔵の MCP stdio ルーター（`mcp serve`）、任意起動の認証付きループバック MCP Hub（`mcp hub`、`--share-stateless` は明示指定）、`--on-demand` 発見、`mcp doctor --probe`、`mcp pin`、6 クライアント `mcp-client`、デスクトップ拡張機能タブに対応（Bun 不要）。Library 共有スキル・MCP OAuth・イベント再生・リソース購読は本家 Magpie を維持してください。",
    "mRowMiddleware": "ゲートウェイのミドルウェア",
    "mRowMiddlewareDesc": "ネイティブ `block-patterns`（`guard on rules.json`）は Bun 不要の純 Rust で動作します。任意導入のローカル Bun ミドルウェアはオフラインの `plugin host check-middleware`（`onRequest`/`onProvider`/`onEvent`/`onResponse`）と明示的な単一モデル・ループバック Chat フック（既定オフ: バッファ JSON の `request`/`response`/`both` テキスト、または別の SSE `event` フックで `choices[].delta.content` テキスト差分のみ書換。イベント除外や `request` との併用不可）に対応。複数プロトコル/ルートやアカウント・使用量 JS フックは本家 Magpie を維持してください。",
    "mRowOAuth": "OAuth とログイン",
    "mRowOAuthDesc": "Codex、Claude、Gemini の認証情報を取り込めます（`auth import` または `import-magpie`、`--no-logins` で除外可）。モデルとプロトコルを確認してください。Copilot とプラグインログインには原版 Magpie を使います。",
    "mRowProvPlugins": "プロバイダープラグイン",
    "mRowProvPluginsDesc": "任意導入のローカル Bun プロバイダーホスト（`plugin host serve`、Bun は必要時のみ）が、監査・SHA-256 承認済みの OpenAI 互換 Chat Completions と SSE プラグインを実行します。プラグイン OAuth 認証・トークン更新・pi パッケージ・非 Chat SDK は本家 Magpie と共存し `plugin add` のループバック橋渡しを使ってください。",
    "mRowShare": "共有と同期",
    "mRowShareDesc": "LAN の利用者キーに日次トークンと月次米ドル上限を設定できます。リモート設定と WebDAV/S3 同期には原版 Magpie を使います。",
    "mock": "ローカル模擬サーバーで録画したデモ",
    "navChanges": "変更点",
    "navCompare": "移行比較",
    "navDemo": "模擬デモ",
    "navDownload": "ダウンロード",
    "navExample": "429 と 503",
    "navExtensions": "プラグインと MCP",
    "noPcBody": "下の安全なデモで一時停止と再開をすぐ試すか、macOS / Windows / Linux 用のダウンロードリンクをコピーできます。",
    "noPcTitle": "まだ PC に Magpie-Rust がありませんか？",
    "oauthMockCaption": "秘匿済み OAuth 状態のサンプル · 模擬データのみ",
    "offline": "オフラインデモ",
    "osDetected": "現在の OS 向け",
    "osDetectedUnknown": "全プラットフォーム",
    "osDownloadAndroid": "Android コンパニオン APK をダウンロード (v0.14.13)",
    "osDownloadIos": "LAN HTTPS でペアリング (PWA)",
    "osDownloadLinux": "Linux x64 版をダウンロード (.AppImage)",
    "osDownloadMac": "macOS arm64 版をダウンロード (.dmg)",
    "osDownloadUnknown": "プラットフォームを選択 (v0.14.13)",
    "osDownloadWin": "Windows x64 版をダウンロード (.msi)",
    "osMetaAndroid": "署名済み Android LAN コンパニオン APK（macOS・Windows・Linux 上のデスクトップ／CLI ゲートウェイが必要）。導入前に .sha256 を検証してください。",
    "osMetaIos": "iOS は LAN HTTPS コンパニオン PWA を利用します（App Store 版はありません。macOS・Windows・Linux 上のゲートウェイが必要です）。",
    "osMetaLinux": "v0.14.13 AppImage（Releases に .deb / CLI .tar.gz あり）· SHA256SUMS.txt で検証。",
    "osMetaMac": "まず DMG を SHA256SUMS.txt と照合してください。DMG は未署名で、内部の .app は ad-hoc 署名のみです。Apple Developer ID 署名も公証もありません。開発者の身元は証明できず、Gatekeeper が起動を拒否する場合があります。",
    "osMetaUnknown": "下から macOS・Windows・Linux・Android を選び、導入前に SHA256SUMS.txt を確認してください。",
    "osMetaWin": "v0.14.13 未署名インストーラー（Releases に .exe / CLI .zip あり）· Get-FileHash で検証。",
    "pageTitle": "Magpie-Rust · 独立した Rust 製ローカル CLI ゲートウェイ",
    "phoneBadge": "PWA · LAN HTTPS",
    "phoneMockCaption": "コンパニオン UI サンプル · mock.local",
    "phoneStep1Body": "同じ PC で companion.py（HTTPS :9443）を起動します。スマホが信頼する証明書で、SAN に PC のプライベート IP を含める必要があります。",
    "phoneStep1Title": "信頼済み HTTPS 証明書",
    "phoneStep2Body": "120 秒以内に端末の QR を読み取るか HTTPS リンクを一度貼り付けます。API キーは含まれず、24 時間の HttpOnly セッションのみ作成されます。",
    "phoneStep2Title": "使い捨てリンクまたは QR",
    "phoneStep3Body": "既定は読み取り専用です。スマホから一時停止・再開するには、ゲートウェイと companion で同じ --control-dir を指定します。",
    "phoneStep3Title": "任意の操作権限",
    "phoneSub": "ゲートウェイは PC の 127.0.0.1 に置いたまま、信頼できる LAN 上で次の 3 つの前提を満たして接続します。",
    "phoneTitle": "導入済みゲートウェイとペアリング",
    "platforms": "対応環境",
    "privacy": "プライバシーと制限",
    "ps1Desc": "magpie-rust privacy on で有効化。API キー、秘密鍵、トークン、メール、チェックサム有効なカード・ID 番号を安定した {{API_KEY_xxxx}} に置換し、JSON・SSE・プロトコル変換の応答で復元します。原文はメモリ内のみに保持されます。",
    "ps1Tag": "メモリ内マスキング",
    "ps1Title": "送信前に機密情報を置換、応答で正確に復元。",
    "ps2Desc": "既定ではオフ（127.0.0.1 のみ）。share on 後に SHA-256 ハッシュ化した利用者キーを発行し、日次トークン・月次 USD・モデル上限を設定できます。リモート設定や WebDAV/S3 同期は原版 Magpie の範囲です。",
    "ps2Tag": "LAN 共有 + 呼び出し元上限",
    "ps2Title": "プロバイダーの生キーを渡さず LAN 共有。",
    "psLead": "機密情報はメモリ内のみで置換・復元し、呼び出し元別の上限付きで LAN 共有、pace ルーティングでリセット間近の枠を優先消化します。",
    "psTitle": "プライバシー保護と LAN 共有",
    "release": "リリース",
    "required": "必須",
    "retry": "既定では接続失敗、HTTP 429、明示的な上限到達（402/422）時のみ予備を試します。5xx やタイムアウトの POST は --shared-idempotency + Idempotency-Key または --failover-on-5xx がない限り再送しません。ストリーム開始後や空の HTTP 200 では再試行しません。",
    "scene429": "429 予備切替",
    "scene503": "503 非再送",
    "sceneBridge": "プロトコル変換",
    "sceneLoop": "ループ遮断",
    "scenePause": "スマホ一時停止",
    "scope": "Magpie-Rust はローカルルーティング、単層フェイルオーバー、プロトコル橋渡し、予算・LAN 一時停止に加え、純 Rust の MCP ルーティング/Hub と任意導入のローカル Bun プラグインホストに焦点を絞っています（Bun は JS/TS プラグイン使用時のみ必要）。プラグイン認証・Library 同期・実行時 UI ページ・意図ルーティング・クラウド同期は省いており、本家 yetone/magpie と共存できます。",
    "scopeCanBadge": "移行可能",
    "scopeCanBody": "`import-magpie` で対応する Anthropic Messages、OpenAI Chat、Responses プロバイダー、キープール、モデル一覧、`quotaGroups` を取り込めます（`--no-logins` で OAuth 除外可能）。",
    "scopeCanTitle": "対応プロバイダーとキープールを取り込み",
    "scopeKeepBadge": "本家と共存 / 維持",
    "scopeKeepBody": "プラグインの OAuth 認証や自動更新、Library によるクライアントプラグイン/共有スキル同期、実行時 UI ページや独自エージェント連携、Copilot 認証、`smart`/ネスト/意図ルーティング、WebDAV/S3 同期には本家 `yetone/magpie` を維持・併用してください。",
    "scopeKeepTitle": "プラグイン認証・Library・Copilot・同期",
    "scopeManualBadge": "手動設定 / 一部対応",
    "scopeManualBody": "単層グループを手動で再作成します（`order`→`failover`、`rotate`→`round-robin`、`usage`/`pace` を確認）。Codex/Claude/Gemini の OAuth、6 クライアント向け `mcp-client` と MCP stdio/Hub に加え、任意導入のローカル Bun ツール・Chat プロバイダー・ループバック Chat ミドルウェアに対応（Bun は必要時のみ）。",
    "scopeManualTitle": "グループ・OAuth・MCP・ローカル Bun プラグイン",
    "seeDesktopSteps": "PC 手順を見る",
    "skip": "本文へ移動",
    "source": "安定版 Rust と Cargo でソースからビルド",
    "stKeep": "原版を維持",
    "stManual": "手動 / 一部",
    "stMigratable": "移行可",
    "starBannerBody": "Magpie-Rust は MIT ライセンスの独立プロジェクトであり、yetone/magpie とは無関係です。未マージの PR の確認、Issue 報告、コントリビューションを歓迎します。",
    "starBannerTitle": "コードを確認する・Issue や PR を開く",
    "starCta": "Star",
    "starHero": "GitHub で Star",
    "startTitle": "1 分で動かす",
    "stream": "JSON と SSE はバイト順を保ちます。ツール差分なしの tool_calls 終了や上流切断時はエラーで終了し、開始済みストリームは再試行しません。",
    "tabDashboard": "ダッシュボード",
    "tabDesktop": "PC · インストール",
    "tabPhone": "スマホ · ペアリング",
    "tabSetup": "クライアント接続",
    "tests": "依存関係の導入後はモデルやネット接続なしで実際のクライアントのリクエストを再生できます。",
    "themeToggle": "ダークモード切替",
    "troubleCertBody": "スマホ側で発行元 CA を信頼し、証明書の SAN に PC のプライベート IPv4（RFC 1918）が含まれているか確認してください。",
    "troubleCertBtn": "HTTPS / 証明書エラー",
    "troubleCertHead": "証明書が未信頼、または LAN IP が不一致",
    "troubleControlBody": "同じ --control-dir を指定しない限り操作ボタンは出ません。503 未確認が出る場合は companion.py を止め、magpie-rust.gate を active 0 に戻して再起動します。",
    "troubleControlBtn": "停止ボタンなし / 未確認",
    "troubleControlHead": "読み取り専用、またはゲートファイル異常",
    "troubleExpiredBody": "QR は 120 秒以内に 1 回のみ有効です。PC 側で companion.py を再起動して新しい QR を出し、別ブラウザで先に開かないでください。",
    "troubleExpiredBtn": "QR 期限切れ / 再ペアリング",
    "troubleExpiredHead": "使い捨てリンクの期限切れまたは使用済み",
    "troubleTitle": "うまく接続・操作できない場合は状態を選択：",
    "tryDemoCta": "模擬デモを試す",
    "unofficialBadge": "独立プロジェクト · 非公式",
    "unofficialNotice": "公式提携や承認はありません：",
    "usage": "上限はリクエスト数と本文のバイト数で判定します。出力バイト数と報告されたトークン数は統計専用です。推定値は請求額や削減額を示すものではありません。",
    "v011ChDesktop": "Desktop macOS",
    "v011ChScript": "CLI スクリプト",
    "v011ChWin": "Windows ZIP",
    "v011HybridDesc": "対応 OAuth プロバイダーを API キーより先に並べます。429、上限到達、更新失敗時は x-magpie-provider を付与して予備 API キーへ切り替えられます（有料予備は課金対象になります）。",
    "v011HybridTag": "ハイブリッド切替 · サブスク → API",
    "v011HybridTitle": "サブスク枠を先に使い、429 で API キー予備へ切替。",
    "v011Lead": "ログイン済みの Codex、Claude、Gemini CLI 認証情報を Rust で取り込み、API キー予備と組み合わせたグループ構成や導入チャネル別の更新コマンドを確認できます。",
    "v011MetaExpired": "API 待機へ切替中 · magpie-rust auth import gemini",
    "v011MetaExpiring": "期限前シングル・フライト更新",
    "v011MetaValid": "残り 2 時間 · 自動更新に対応",
    "v011OAuthDesc": "認証情報は ~/.config/magpie-rust/magpie.json（Unix 権限 0600）に保存され、トークン・メールアドレス・アカウント ID は stdout、stderr、ログ、--json、/api/status に出力しません。Copilot やプラグインログインは原版 Magpie を使います。",
    "v011OAuthTag": "対応 OAuth 認証情報 · 秘匿ステータス出力",
    "v011OAuthTitle": "Codex・Claude・Gemini の期限前更新と単一実行 401 リフレッシュ。",
    "v011StateExpired": "期限切れ",
    "v011StateExpiring": "まもなく期限切れ",
    "v011StateValid": "有効",
    "v011Title": "対応 OAuth 取り込み・ハイブリッド切替・チャネル別更新",
    "v011UpgradeDesc": "24 時間ごとに安定版を確認します。テレメトリ送信やサイレントインストールは行わず、~/.config/magpie-rust 設定を維持します。更新後に旧デーモンが残る場合は magpie-rust down && magpie-rust up を実行してください。",
    "v011UpgradeNote": "magpie-rust update で検出チャネルをいつでも確認できます。MAGPIE_RUST_NO_UPDATE_CHECK=1 で自動確認を無効化できます。",
    "v011UpgradeTag": "チャネル対応アップグレード · 非サイレント",
    "v011UpgradeTitle": "magpie-rust update が導入チャネルを判定し正確なコマンドを提示。",
    "verified": "ローカル計測",
    "verifiedDetail": "ローカル基準：v0.14.2 macOS arm64 local baseline carried forward through v0.14.13: CLI 7.78 MiB (8,154,656 B), idle RSS 5.4 MiB (12.3 MiB loaded), Apple M5 loopback mock JSON p50 +62 µs, SSE p50 +78 µs · historical local DMG measurement 7.79 MiB (8,168,253 B), not a public release artifact; public release DMG size varies by release.",
    "verifyStep1Body": "起動後、上部に Running on 127.0.0.1:8787 と表示されることを確認します。ウィンドウを閉じてもトレイで稼働します。",
    "verifyStep1Title": "ウィンドウとトレイ表示",
    "verifyStep2Body": "curl http://127.0.0.1:8787/healthz が 200 ok を返せばローカル稼働中です（転送先には接続しません）。",
    "verifyStep2Title": "/healthz を確認",
    "verifyStep3Body": "ポート疎通、TCP レイテンシ、旧デーモンのバージョン不一致警告、および Claude Code・Codex・OpenCode・Gemini CLI の接続状態を確認します。",
    "verifyStep3Title": "magpie-rust doctor を実行",
    "whyLead": "移行前に固定版 yetone/magpie v0.1.7847 と比較してください。Magpie-Rust は純 Rust の MCP ルーティングと任意導入のローカル Bun プラグインに対応し、プラグイン認証・Library 同期・Copilot・意図ルーティングは本家 yetone/magpie と共存できます。",
    "whyTitle": "移行できる機能と原版を残すべき領域",
    "window": "メソッド、パス、クエリ、認証情報、タスク、本文が同じリクエストが一定期間内の上限を超えると、転送前に拒否します（duplicate_request）。",
    "windows": "ZIP と .sha256 をダウンロードし、Get-FileHash で検証します。",
    "wiring": "Desktop と CLI は同じ接続先上書き方式を使います。操作前にクライアントを終了してください。接続時に .magpie-rust.bak と .magpie-rust.json を作成し、切断時に元のクライアント設定を復元（または新規ファイルを削除）します。取り込んだプロバイダー設定は ~/.config/magpie-rust/magpie.json に残ります。",
    "wizardTitle": "Magpie-Rust の初期設定"
  },
  "ko": {
    "agentLead": "이 문장을 Claude Code, Codex 또는 OpenCode에 붙여 넣으세요.",
    "agentPrompt": "github.com/wnzai/magpie-rust에서 magpie-rust를 설치하고(brew trust wnzai/tap && brew install wnzai/tap/magpie-rust 또는 체크섬 검증 설치 스크립트), magpie-rust provider add로 제공자를 추가하고, 페일오버 그룹을 만든 뒤 magpie-rust claude group/<name>으로 에이전트를 연결하고, magpie-rust up과 magpie-rust doctor를 실행한 다음 유료 요청 없이 magpie-rust quota를 보여 주세요.",
    "agentTitle": "에이전트에게 설치 맡기기",
    "allPlatforms": "모든 플랫폼 ↓",
    "androidTestBadge": "Android APK · 정식 오프라인 서명",
    "androidTestLink": "Android APK 다운로드 ↗",
    "androidTestNote": "로컬 고정 키로 서명된 정식 APK입니다(스토어 배포 아님). 설치 전 .sha256과 고정 인증서 지문을 확인하거나 LAN PWA를 사용하세요.",
    "archControl": "데스크톱 트레이 / Android 컴패니언 (LAN HTTPS)",
    "archGate": "일시정지 / 재개 게이트 (magpie-rust.gate · HTTP 503)",
    "archGateway": "Magpie-Rust 로컬 게이트웨이 (127.0.0.1:8787 · 예산 + 중복 차단 + 양방향 변환)",
    "archUpstream": "주 / 백업 업스트림 API",
    "architecture": "아키텍처",
    "artifacts": "macOS에서는 먼저 DMG의 SHA-256을 같은 릴리스의 SHA256SUMS.txt와 대조하세요. DMG는 미서명입니다. 마운트한 뒤 내부 .app에 codesign --verify --deep --strict를 실행하세요. .app과 실행 파일 두 개에는 ad-hoc 서명만 있으며 Apple Developer ID 서명과 Apple 공증은 없습니다. 이 서명은 개발자 신원을 증명하지 못하며 Gatekeeper의 실행 허용을 보장하지 않습니다.",
    "b2Desc": "API 키 계정이나 로컬 모델을 추가하고 단일 단계 그룹 생성, 지원 CLI 연결, 프로필 저장, 요청·토큰 원장을 확인할 수 있습니다. 원장은 이전 요청을 자동으로 압축하고 백업을 보관합니다.",
    "b2Tag": "CLI 워크플로",
    "b2Title": "핵심 로컬 게이트웨이 명령.",
    "b4Desc": "중복 창 내 동일 요청과 X-Magpie-Task-Id 한도 초과 작업은 업스트림에 도달하기 전 로컬에서 HTTP 400(x-should-retry: false)으로 거부합니다. 선택형 LAN HTTPS 컴패니언에서 PAUSE를 누르면 진행 중인 턴은 마치고 새 요청은 HTTP 503으로 차단합니다.",
    "b4Tag": "로컬 가드레일 및 LAN 일시정지 게이트",
    "b4Title": "중복 루프는 HTTP 400으로 차단, 휴대폰 LAN 일시정지는 HTTP 503.",
    "bridgeDesc": "동일 프로토콜은 그대로 전달하고 명시적 /bridge/v1/* 경로는 자격 증명을 격리한 채 Messages ↔ Chat과 Responses → Messages를 변환합니다. 5xx POST 재전송은 기본 비활성화입니다.",
    "bridgeTitle": "OpenAI ↔ Anthropic 브리지 및 503 기본 비재전송",
    "budget": "사용 한도",
    "cAgents": "에이전트 → provider/model",
    "cAgentsHint": "클릭해 전환",
    "cBreakerHint": "눌러 보세요. 새 요청은 로컬에서 HTTP 503, 진행 중인 턴은 끝까지 처리됩니다.",
    "cBudget": "작업 예산 · refactor-42",
    "cLog503Client": "503 반환 · 예비 서버 요청 0건",
    "cLog503Skip": "ambiguous_5xx_post · 유료 POST 기본 재전송 안 함",
    "cLogBind": "{route}에 연결",
    "cLogBridged": "{from} → {to} 변환",
    "cLogBudget": "task_requests_exceeded · 로컬에서 차단",
    "cLogDup": "duplicate_request · 루프를 로컬에서 차단",
    "cLogFailover": "페일오버 → {to}",
    "cLogLimited": "속도 제한 · 다음 계정 시도",
    "cLogPauseOn": "휴대폰 차단기 작동 · 진행 중인 턴은 끝까지 처리",
    "cLogPaused": "일시 중지 · 로컬에서 차단, 업스트림 호출 없음",
    "cLogProfile": "프로필 {profile} 활성 · 모든 에이전트 재연결",
    "cLogReset": "시뮬레이션 초기화",
    "cLogResume": "재개 · 다시 전달",
    "cLogRouted": "{route}(으)로 라우팅",
    "cLoop": "루프 재현 ×4",
    "cPause": "휴대폰 차단: 일시 중지",
    "cPaused": "❚❚ 일시 중지",
    "cPoolStat": "503 POST 재전송",
    "cQuota": "할당량 · 토큰",
    "cReset": "초기화",
    "cResume": "재개",
    "cRunning": "● 실행 중",
    "cSend": "요청 보내기",
    "cSim429": "429 모의 실행",
    "cSim503": "503 모의 실행",
    "caps": "요청별 바이트와 X-Magpie-Task-Id별 누적 바이트·횟수를 제한합니다.",
    "chg0127Body": "Unix·Windows의 `up`, `down`, `status`, `doctor`, `quota`에서 `SIGKILL` 이후 남은 `live-gateways/` 항목과 오래된 리스 파일을 정리합니다. `OPENCODE_CONFIG` 없이 `~/.config/opencode/opencode.jsonc`를 자동 탐색하고 `disconnect` 시 바이트 단위로 복원하며 APK `SHA256SUMS.txt` 업로드 경쟁 상태를 해소했습니다. OAuth singleflight 토큰 갱신, 하이브리드 페일오버, 구독 갱신 상태 가시성도 강화했습니다.",
    "chg0127Title": "이전 패치 · v0.14.9",
    "chg0130Body": "v0.14.13은 제한된 Codex Responses 디코딩, Antigravity 도구 결과 보존, 선택적 계정 할당량 표시, WebSocket probe 처리, 공급자 레지스트리 라우팅과 대시보드 수정을 포함합니다.",
    "chg0130Title": "v0.14.13 변경 사항",
    "cliKeyOnly": "미설정 (CLI/환경 변수 전용)",
    "cmpColDecision": "마이그레이션 판단 (yetone/magpie v0.1.7847 기준)",
    "cmpColStatus": "지원 범위",
    "cmpColWorkflow": "기능",
    "cmpRefLink": "원본 참고 문서 (v0.1.7847)",
    "cmpTableLabel": "비교표",
    "cmpScrollHint": "가로로 밀어 열 비교",
    "cmpTestLink": "이전 테스트 코드",
    "companion": "휴대폰에서 상태를 보고 로컬 일시정지 게이트를 전환하는 선택형 LAN HTTPS 컴패니언입니다. 오프라인 모드에서는 화면만 유지합니다.",
    "contribBody": "출시된 변경 이력을 확인하고 버그나 호환성 차이를 제보하거나, 열린 PR을 검토하고 기여 가이드를 참고할 수 있습니다.",
    "contribTag": "커뮤니티 · PR 및 이슈",
    "contribTitle": "이슈, PR 및 기여 안내",
    "copied": "복사됨",
    "copiedLink": "✓ 링크 복사됨",
    "copyInstall": "복사",
    "copyPrompt": "프롬프트 복사",
    "copyReleaseLink": "PC 다운로드 링크 복사",
    "custom": "Codex 사용자 지정 공급자",
    "default": "기본값",
    "demoBadge": "브라우저 내 시뮬레이션 · 모의 데이터 전용 · 로컬 게이트웨이 미연결",
    "demoTag": "모의 실행",
    "desktopMockCaption": "데스크톱 대시보드 예시 · 로컬 모의 데이터",
    "desktopStartSub": "OS에 맞는 Magpie-Rust Desktop v0.14.13 또는 Homebrew / CLI를 설치하고 로컬에서 먼저 확인하세요.",
    "desktopStartTitle": "운영체제에 맞게 설치하고 실행 상태를 확인하세요",
    "desktopText": "Tauri 2에서 같은 magpie-rust 실행 파일을 시작·중지하고 magpie-rust init과 같은 설정을 저장합니다. 연결 명령 복사와 한도·중복 감지 기간 조정이 가능하며, 대시보드는 매초 GET /api/status로 작업별 예산·연결 상태·p50/p99 지연·최근 요청과 차단 사유를 표시합니다. 오프라인 우선 확장 탭에서는 MCP 백엔드와 로컬 플러그인 신뢰 상태를 확인하고, 인라인 확인 후 활성/비활성 전환 및 읽기 전용 연결 점검을 실행할 수 있습니다. 시스템 테마를 따르며 8개 언어를 지원합니다.",
    "disabled": "2,000 (0이면 해제)",
    "dlAndroid": "LAN 컴패니언 · 오프라인 서명 .apk",
    "dlTitle": "v0.14.13 다운로드",
    "dockerText": "Compose는 호스트 루프백(127.0.0.1:8787)에만 포트를 엽니다. 컨테이너에서 연결 가능한 업스트림을 지정하세요. 외부 공개 전에는 인증과 TLS를 추가하세요.",
    "duplicates": "중복 차단",
    "encoding": "사용량 분석은 압축하지 않은 JSON의 첫 1 MiB까지만 수행합니다. SSE 이벤트는 최대 1 MiB이며 압축 시 unsupported_sse_encoding을 반환합니다.",
    "env": "환경 변수",
    "exCase429": "429가 반환되면 예비 `p2/m2`가 `200`과 `x-magpie-provider: p2`를 반환합니다. 실제 사용 시 유료 예비 서버로 전환하면 비용이 발생할 수 있습니다.",
    "exCase503": "503이 반환되면 클라이언트가 `503`(`x-magpie-failover-skipped` 포함)을 받고 예비 `p2/m2`는 요청을 0건 받습니다. `--shared-idempotency` + `Idempotency-Key` 또는 `--failover-on-5xx`를 명시하지 않으면 5xx POST는 재전송되지 않습니다.",
    "exLead": "실제 게이트웨이와 로컬 모의 서버 테스트 예시를 통해 429와 503 동작 차이 및 단일 클라이언트 시험의 복원 범위를 확인하세요.",
    "exMockDesc": "아래 통합 테스트에서 `POST /v1/messages`(모델 `group/safe-g`)는 로컬 모의 업스트림 `p1/m1`로 전송됩니다(실제 과금 없음):",
    "exMockTag": "실제 게이트웨이 · 로컬 모의 서버",
    "exMockTitle": "429는 예비로 전환합니다. 503은 기본적으로 유료 POST를 재전송하지 않습니다.",
    "exRevDesc": "먼저 Claude Code를 닫고 `--dry-run --no-logins`로 경고를 확인하세요. `--no-logins`를 빼면 `import-magpie`가 `logins.json`의 지원 로그인 정보도 복사할 수 있습니다.",
    "exRevRevert": "**복원 범위:** `magpie-rust disconnect claude`는 해당 클라이언트 설정만 되돌립니다(`.magpie-rust.bak` 복원 또는 새 파일 제거, 연결 후 수동 편집은 먼저 병합). `magpie-rust down`은 이번 시험에서 직접 게이트웨이를 시작했고 다른 클라이언트가 쓰지 않을 때만 선택적으로 실행하세요. 기존 `~/.config/magpie-rust/magpie.json`은 그대로 보존되며 필요 시 이번 시험에서 추가한 항목만 제거하세요.",
    "exRevTag": "클라이언트 하나로 시작 · 되돌릴 수 있는 범위",
    "exRevTitle": "미리 보기 후 클라이언트 하나만 연결하고 복원 범위를 확인하세요.",
    "exSimBoundary": "위 브라우저 콘솔과 아래 데스크톱 GIF는 모의 데이터 시뮬레이션이며 실제 제공자에 요청을 보내지 않습니다.",
    "exTitle": "429 전환, 503 유료 POST 보호 및 되돌릴 수 있는 시험 범위",
    "extBoundMoreSummary": "추가 기술 경계 펼치기 (OpenWork 범위, SSE 제한, 미지원 기능)",
    "extBoundTag": "충돌 · 도구별 확인 · 원본 공존",
    "extBoundTitle": "연결 전 확인할 핵심 경계",
    "extCopyConnect": "연결 복사",
    "extCopyDisable": "비활성화 복사",
    "extCopyDisconnect": "해제 복사",
    "extCopyEnable": "활성화 복사",
    "extCopyInspect": "검사 복사",
    "extCopyPreview": "미리보기 복사",
    "extCopyRollback": "롤백 복사",
    "extCopyTrust": "신뢰 복사",
    "extCopyUpdate": "업데이트 복사",
    "extLead": "경로를 치환해 쓰는 짧은 단계별 템플릿입니다. 이 정적 페이지는 사용자 컴퓨터에 접근하거나 외부 런타임을 불러오거나 명령을 자동 실행하지 않습니다. 터미널에서 경로를 확인·치환해 단계별로 실행하세요.",
    "extMcpDesc": "아래에서 클라이언트를 선택하세요. `--home /abs/path/demo`는 Magpie-Rust 자체 `mcp.json`을 격리하고, `--project`는 전역 클라이언트 설정을 건드리지 않고 한 워크스페이스만 대상으로 합니다(`--global` 명시 시에만 전역 허용, 자동 승인 없음).",
    "extMcpDisconnectTitle": "연결 해제 (\"magpie-rust\"만 제거하고 다른 서버·주석 유지)",
    "extMcpMoreSummary": "상태 확인 / 카탈로그 프로브 및 연결 해제 (개별 작업)",
    "extMcpRegisterTitle": "1. Magpie-Rust의 mcp.json에 백엔드 등록",
    "extCopyRegister": "등록 복사",
    "extMcpStep1": "2. 파일 변경 없이 미리보기",
    "extMcpStatusTitle": "클라이언트 설정 상태 보기",
    "extCopyStatus": "상태 복사",
    "extMcpCheckTitle": "local을 시작해 도구를 호출하지 않고 목록만 조회",
    "extCopyCheck": "조회 복사",
    "extMcpStep2": "3. 미리보기 확인 후 별도로 연결",
    "extMcpTag": "MCP 클라이언트 바인딩 · 순수 RUST (BUN 불필요)",
    "extMcpTitle": "클라이언트 선택: 먼저 미리 보고 별도로 연결",
    "extNoteClaude": "**승인 및 범위:** 프로젝트 `.mcp.json`은 Claude Code에서 `Pending approval` 상태로 유지되며 `enableAllProjectMcpServers`는 설정하지 않습니다. `~/.claude/settings.json`과 분리됩니다.",
    "extNoteCodex": "**승인 및 범위:** 프로젝트 `.codex/config.toml`은 Codex에서 프로젝트를 신뢰함으로 표시한 뒤 로드됩니다(`approval_policy`·`sandbox_mode` 미설정). `args` 내부 `#` 주석도 보존합니다.",
    "extNoteCursor": "**승인 및 범위:** Cursor 기본 도구별 확인을 유지합니다. `disconnect`는 기존 또는 수정된 파일에 `\"mcpServers\": {}`를 남깁니다.",
    "extNoteGemini": "**승인 및 범위:** Gemini CLI 도구별 확인을 위해 `trust`를 생략하고 정책 파싱에 맞춰 별칭 `magpie-rust`에 `_`를 쓰지 않습니다. 전역 `~/.gemini/settings.json`에 `.magpie-rust.json` 프록시 마커가 있으면 `--project`를 쓰세요.",
    "extNoteOpencode": "**충돌 및 승인:** OpenCode v2 중첩 `mcp.servers[\"magpie-rust\"]`를 쓰며 `permission: \"allow\"`를 기록하지 않습니다. OpenWork(평면 `mcp.<name>`)와 `<DIR>/opencode.jsonc`를 공유하므로 같은 디렉터리에 혼용할 수 없습니다(`all --project`가 충돌 차단).",
    "extNoteOpenwork": "**OpenWork 범위·충돌·확인:** OpenWork 클라이언트 대상에는 `--project <WORKSPACE>`가 필수입니다(`--home` 단독이나 `--global` 미지원; 앞의 `--home /abs/path/demo`는 Magpie-Rust 자체 `mcp.json` 격리용입니다). UTF-8 BOM을 거부하고 `runtime.sqlite`는 건드리지 않으며 `opencode.jsonc`에서 OpenCode v2 `mcp.servers`와 충돌합니다. 연결 후 **Reload engine**을 누르고 도구별로 확인하세요.",
    "extPlugDesc": "기본 게이트웨이와 MCP 라우팅에는 **Bun이 전혀 필요 없습니다**. 로컬 JS/TS 플러그인 사용 시에만 Bun을 별도 설치하세요(OS 사용자 권한으로 실행, 샌드박스 아님). `inspect`를 `trust`로 맹목 연결하지 말고 단계별로 실행하세요.",
    "extPlugDisableTitle": "플러그인 비활성화 (소스 디렉터리 보존)",
    "extPlugMoreSummary": "버전 전환, 롤백 또는 비활성화 (개별 작업)",
    "extPlugNote": "`update`와 `rollback`은 먼저 `--json`으로 검토 다이제스트를 출력한 뒤 수동 `--accept REVIEW`와 재 `enable`이 필요합니다(기존 세션 무효화). `disable`/`uninstall`은 소스 파일을 지우지 않고 호출만 중지합니다. npm tarball은 `plugin host unpack`으로 SHA-512를 먼저 검증하세요.",
    "extPlugRollbackTitle": "단일 단계 롤백 미리보기 (읽기 전용)",
    "extPlugStep1": "1. 소스 검사 (읽기 전용, JS 실행 없음)",
    "extPlugStep2": "2. 코드와 다이제스트 검토 후 수동 신뢰 (비활성 유지)",
    "extPlugStep3": "3. 활성화 후 선택한 MCP 클라이언트에 연결",
    "extPlugTag": "로컬 BUN 플러그인 · BUN은 필요 시에만",
    "extPlugTitle": "검사, SHA-256 수동 신뢰 후 별도 활성화",
    "extPlugUpdateTitle": "버전 전환 미리보기 (읽기 전용)",
    "extRuleBun": "**필요 시 Bun 및 SSE 훅 경계:** 순수 Rust가 게이트웨이, `mcp serve`, 선택적 `mcp hub`, `--on-demand`, `mcp-client`, 네이티브 `block-patterns`를 담당합니다. 로컬 Bun은 검토된 MCP 도구, 루프백 Chat 제공자(`plugin host serve`), 오프라인 `check-middleware`, 명시적 단일 모델 루프백 `POST /v1/chat/completions` 미들웨어(기본 꺼짐: 버퍼 JSON의 `request`/`response`/`both` 순수 텍스트 또는 별도 SSE `event` 훅으로 `choices[].delta.content` 텍스트 델타만 치환)를 추가합니다.",
    "extRuleCoexist": "**원본 Magpie와 공존:** 플러그인 로그인, Library, 미지원 훅은 원본 `yetone/magpie`를 별도 루프백 포트(예: `127.0.0.1:3425`)에 유지한 채 선택적 Chat/SSE 모델만 `plugin add`로 브리지하세요. `--home`으로 Magpie-Rust 레지스트리를 격리하며, 활성 `.magpie-rust.json` 프록시 마커가 있으면 `mcp-client`가 전역 편집을 거부합니다.",
    "extRuleConfirm": "**도구별 확인 및 MCP Hub SSE:** `mcp-client`는 `trust: true`, `permission: \"allow\"`, `approval_policy`, `enableAllProjectMcpServers`를 절대 기록하지 않습니다. `--on-demand` `find_tools`는 도구를 실행하지 않으며 `mcp hub --on-demand`는 GET SSE로 `notifications/tools/list_changed`를 전송합니다(세션당 1 스트림, 이벤트 재생·진행률 전달·리소스 구독·MCP OAuth 미지원).",
    "extRuleConflict": "**OpenWork vs OpenCode 충돌 및 도구별 확인:** 둘 다 `opencode.jsonc`를 쓰지만 OpenWork는 평면 `mcp.<name>`(UTF-8 BOM 불가), OpenCode v2는 중첩 `mcp.servers.<name>`을 씁니다. `mcp-client`는 혼용을 거부하고(`all --project` 충돌 차단) 자동 승인 플래그를 절대 쓰지 않아 모든 도구 호출은 클라이언트 도구별 확인을 거칩니다.",
    "extRuleOpenworkScope": "**OpenWork --project vs Magpie-Rust --home:** OpenWork 클라이언트 설정은 항상 `--project <WORKSPACE>`가 필수이며 `--home` 단독 또는 `--global`은 지원하지 않습니다. 앞의 `--home /abs/path/demo`는 Magpie-Rust 자체 `mcp.json`만 격리합니다. `runtime.sqlite`는 건드리지 않으며 연결 후 **Reload engine**을 눌러야 합니다.",
    "extRuleSseLimit": "**게이트웨이 SSE 훅 및 플러그인 제한:** `--middleware-hook event`는 이벤트 필터/드롭, choice index·finish reason·도구 인자 치환, 비텍스트 콘텐츠·기타 프로토콜 및 `request` 훅 조합을 지원하지 않습니다. 자동 다운로드, 플러그인 OAuth, Library/스킬 동기화, 런타임 UI 페이지, 커스텀 에이전트 어댑터, 다중 경로/계정/사용량 JS 훅, 클라우드 동기화는 범위 밖입니다.",
    "extTargetClaude": "클라이언트 대상: <DIR>/.mcp.json (--project) · 또는 <HOME>/.claude.json (--home / --global)",
    "extTargetCodex": "클라이언트 대상: <DIR>/.codex/config.toml (--project) · 또는 <HOME>/.codex/config.toml (--home / --global)",
    "extTargetCursor": "클라이언트 대상: <DIR>/.cursor/mcp.json (--project) · 또는 <HOME>/.cursor/mcp.json (--home / --global)",
    "extTargetGemini": "클라이언트 대상: <DIR>/.gemini/settings.json (--project) · 또는 <HOME>/.gemini/settings.json (--home / --global)",
    "extTargetOpencode": "클라이언트 대상: <DIR>/opencode.jsonc (v2 mcp.servers) · 또는 <HOME>/.config/opencode/opencode.jsonc",
    "extTargetOpenwork": "클라이언트 대상: <WORKSPACE>/opencode.jsonc (--project 필수 · 평면 mcp.<name>, UTF-8 BOM 없음)",
    "extTitle": "로컬 플러그인과 MCP 빠른 시작",
    "features": "기능",
    "flag": "옵션",
    "focus": "Magpie보다 범위를 좁힌 이유",
    "footer": "독립 오픈소스 프로젝트이며 yetone/magpie와 제휴 관계가 없습니다. 외부 글꼴·추적기 없음.",
    "guide": "배포 안내",
    "headline": "HTTP 429에서는 예비 서버로 전환하고 503 유료 POST는 기본적으로 재전송하지 않습니다. 순수 Rust MCP 라우팅과 선택적 로컬 Bun 플러그인을 제공하며, plugin host login 후 plugin host serve --oauth로 저장된 세션을 읽습니다. Library 동기화와 의도 라우팅은 별도 호환 영역입니다.",
    "health": "GET /healthz의 200 ok는 게이트웨이 실행 상태만 나타냅니다. 업스트림과 인증 정보는 검사하지 않습니다.",
    "heroValue": "하나의 로컬 Rust 게이트웨이로 Claude Code, Codex, OpenCode, Gemini CLI의 API 키, 로컬 모델, 지원 OAuth 로그인을 통합합니다. 데스크톱 앱이나 provider update로 제공자 하나를 편집합니다.",
    "install": "설치",
    "installer": "Homebrew(brew trust wnzai/tap && brew install wnzai/tap/magpie-rust) 또는 스크립트(v0.14.13 .sha256 검증 후 ~/.local/bin 설치).",
    "intro": "Magpie-Rust는 독립적인 Rust 로컬 게이트웨이(yetone/magpie와 무관한 비공식 프로젝트)입니다. Claude Code, Codex, OpenCode, Gemini CLI에서 API 키, 로컬 모델 또는 지원 OAuth 로그인을 연결하며 429 예비 전환과 503 유료 POST 기본 비재전송을 제공합니다.",
    "keys": "신뢰하는 서버만 지정하세요. 시도하는 각 서버에 원래 본문과 Authorization 또는 x-api-key가 전달됩니다. 원격 측정은 없습니다.",
    "language": "언어",
    "limits": "재시작하면 초기화됩니다. 작업과 활성 해시를 각각 최대 4096개 보관합니다. 자체 인증이나 부하 분산은 없습니다.",
    "linkChangelog": "전체 CHANGELOG",
    "linkContribute": "기여하기",
    "linkDiscussions": "토론",
    "linkIssues": "열린 이슈",
    "linkPrs": "열린 PR",
    "linkReleaseNotes": "v0.14.13 릴리스 노트",
    "linkReleaseNotesPrev": "v0.14.9 릴리스 노트",
    "linkReportBug": "버그 신고",
    "linkRequestFeat": "기능 제안",
    "logs": "stderr JSON 로그(request, response_usage)에 쿼리, 본문, 프롬프트, 모델 텍스트, 인증 정보, 원본 작업 ID를 남기지 않습니다.",
    "mRowClientPlugins": "클라이언트 플러그인",
    "mRowClientPluginsDesc": "Claude 플러그인이나 Pi 패키지용 Library 동기화 및 자동 다운로드는 없습니다. 클라이언트 확장은 별도로 관리하거나 원본 Magpie와 공존하세요.",
    "mRowClients": "클라이언트 설정",
    "mRowClientsDesc": "게이트웨이 프록시는 Claude Code, Codex, OpenCode, Gemini CLI를 지원하고 mcp-client는 OpenWork와 Cursor까지 총 6개 클라이언트를 기본 격리 모드로 연결합니다. Pi 등 기타 통합은 원본 Magpie를 유지하세요.",
    "mRowExt": "플러그인 도구와 확장",
    "mRowExtDesc": "선택적 로컬 Bun 플러그인 호스트(`plugin host inspect`/`trust`/`enable`/`mcp` 및 `update`/`rollback`)가 검토된 JS/TS 도구를 MCP stdio로 노출합니다(Bun은 필요 시에만; OS 사용자 권한으로 실행되며 샌드박스 아님). 런타임 UI 페이지, 커스텀 에이전트 어댑터, 공유 JS 세션, 백그라운드 서비스는 원본 Magpie를 유지하세요.",
    "mRowGroups": "그룹 라우팅",
    "mRowGroupsDesc": "단일 단계 그룹을 수동으로 다시 만드세요. `order`는 `failover`로, `rotate`는 `round-robin`으로 바꾸고 `usage`와 `pace` 설정을 확인하세요. `smart`, 중첩 그룹, 의도 분류는 지원하지 않습니다.",
    "mRowKeys": "API 키와 모델",
    "mRowKeysDesc": "`import-magpie`로 지원하는 Anthropic Messages, OpenAI Chat, Responses 제공자, 키 풀, 모델 목록, `quotaGroups`를 가져옵니다. 건너뛴 항목을 확인하세요. 데스크톱 앱이나 `provider update`로 제공자 하나를 편집합니다.",
    "mRowMcp": "MCP와 라이브러리",
    "mRowMcpDesc": "내장 순수 Rust MCP stdio 라우터(`mcp serve`), 선택적 인증 루프백 MCP Hub(`mcp hub`, `--share-stateless` 명시적 옵션), `--on-demand` 탐색, `mcp doctor --probe` 능동 점검, `mcp pin` 도구 고정, 6개 클라이언트 `mcp-client`, 데스크톱 확장 탭을 Bun 없이 지원합니다. Library 공유 스킬, MCP OAuth, 이벤트 재생, 리소스 구독은 원본 Magpie를 유지하세요.",
    "mRowMiddleware": "게이트웨이 미들웨어",
    "mRowMiddlewareDesc": "네이티브 `block-patterns`(`guard on rules.json`)는 Bun 없이 순수 Rust로 실행됩니다. 선택적 로컬 Bun 미들웨어는 오프라인 `plugin host check-middleware`(`onRequest`/`onProvider`/`onEvent`/`onResponse`)와 명시적 단일 모델 루프백 Chat 훅(기본 꺼짐: 버퍼 JSON의 `request`/`response`/`both` 순수 텍스트, 또는 별도 SSE `event` 훅으로 `choices[].delta.content` 텍스트 델타만 치환 — 이벤트 필터/드롭 및 `request` 조합 불가)을 지원합니다. 다중 프로토콜/경로 또는 계정·사용량 JS 훅은 원본 Magpie를 유지하세요.",
    "mRowOAuth": "OAuth와 로그인",
    "mRowOAuthDesc": "Codex, Claude, Gemini 자격 증명을 가져올 수 있습니다(`auth import` 또는 `import-magpie`, `--no-logins`로 제외 가능). 모델과 프로토콜을 확인하세요. Copilot과 플러그인 로그인에는 원본 Magpie를 유지하세요.",
    "mRowProvPlugins": "제공자 플러그인",
    "mRowProvPluginsDesc": "선택적 로컬 Bun 제공자 호스트(`plugin host serve`, Bun은 필요 시에만 설치)가 검토 및 SHA-256 승인된 OpenAI 호환 Chat Completions와 SSE 플러그인을 실행합니다. 플러그인 OAuth 로그인, 토큰 갱신, pi 패키지, 비-Chat SDK는 원본 Magpie와 공존하며 `plugin add` 루프백 브리지를 사용하세요.",
    "mRowShare": "공유와 동기화",
    "mRowShareDesc": "LAN 호출자 키에 일일 토큰과 월간 USD 한도를 설정할 수 있습니다. 원격 설정과 WebDAV 또는 S3 동기화에는 원본 Magpie를 유지하세요.",
    "mock": "로컬 모의 서버로 녹화한 데모",
    "navChanges": "변경 사항",
    "navCompare": "이전 비교",
    "navDemo": "모의 데모",
    "navDownload": "다운로드",
    "navExample": "429 및 503",
    "navExtensions": "플러그인과 MCP",
    "noPcBody": "아래 안전한 데모에서 일시 중지와 재개를 바로 체험하거나, macOS·Windows·Linux용 다운로드 링크를 복사해 두세요.",
    "noPcTitle": "아직 PC에 Magpie-Rust이 없나요?",
    "oauthMockCaption": "마스킹된 OAuth 상태 예시 · 모의 데이터 전용",
    "offline": "오프라인 데모",
    "osDetected": "현재 OS에 맞춤",
    "osDetectedUnknown": "전체 플랫폼",
    "osDownloadAndroid": "Android 컴패니언 APK 다운로드 (v0.14.13)",
    "osDownloadIos": "LAN HTTPS로 페어링 (PWA)",
    "osDownloadLinux": "Linux x64 다운로드 (.AppImage)",
    "osDownloadMac": "macOS arm64 다운로드 (.dmg)",
    "osDownloadUnknown": "플랫폼 선택 (v0.14.13)",
    "osDownloadWin": "Windows x64 다운로드 (.msi)",
    "osMetaAndroid": "서명된 Android LAN 컴패니언 APK(macOS, Windows 또는 Linux 데스크톱/CLI 게이트웨이 필요). 설치 전 .sha256을 검증하세요.",
    "osMetaIos": "iOS는 LAN HTTPS 컴패니언 PWA를 사용합니다(App Store 앱 없음; macOS, Windows 또는 Linux 게이트웨이 필요).",
    "osMetaLinux": "v0.14.13 AppImage(Releases에 .deb / CLI .tar.gz 포함) · SHA256SUMS.txt 검증.",
    "osMetaMac": "먼저 DMG를 SHA256SUMS.txt와 대조하세요. DMG는 미서명이고 내부 .app에는 ad-hoc 서명만 있습니다. Apple Developer ID 서명과 공증은 없습니다. 개발자 신원을 증명할 수 없으며 Gatekeeper가 실행을 차단할 수 있습니다.",
    "osMetaUnknown": "아래에서 macOS, Windows, Linux 또는 Android를 선택하고 설치 전 SHA256SUMS.txt를 확인하세요.",
    "osMetaWin": "v0.14.13 미서명 설치 파일(Releases에 .exe / CLI .zip 포함) · Get-FileHash 검증.",
    "pageTitle": "Magpie-Rust · 독립 Rust 로컬 코딩 CLI 게이트웨이",
    "phoneBadge": "PWA · LAN HTTPS",
    "phoneMockCaption": "컴패니언 화면 예시 · mock.local",
    "phoneStep1Body": "같은 PC에서 companion.py(HTTPS :9443)를 실행하세요. 휴대폰이 신뢰하는 인증서와 사설 LAN IP가 SAN에 포함되어야 합니다.",
    "phoneStep1Title": "신뢰할 수 있는 HTTPS",
    "phoneStep2Body": "120초 안에 터미널 QR을 스캔하거나 HTTPS 링크를 한 번 붙여넣으세요. API 키는 포함되지 않으며 24시간 HttpOnly 세션만 생성됩니다.",
    "phoneStep2Title": "일회용 링크 또는 QR",
    "phoneStep3Body": "기본은 읽기 전용입니다. 휴대폰에서 일시 중지·재개하려면 게이트웨이와 companion 모두 같은 --control-dir로 실행해야 합니다.",
    "phoneStep3Title": "선택적 제어",
    "phoneSub": "게이트웨이는 PC의 127.0.0.1에 유지합니다. 신뢰하는 LAN에서 아래 세 가지 실제 조건을 갖추면 바로 페어링할 수 있습니다.",
    "phoneTitle": "설치된 게이트웨이와 페어링",
    "platforms": "지원 플랫폼",
    "privacy": "개인정보 보호 및 제한",
    "ps1Desc": "magpie-rust privacy on으로 선택 활성화합니다. API 키, 개인 키, 토큰, 이메일, 체크섬이 유효한 카드·ID 번호를 {{API_KEY_xxxx}} 자리표시자로 치환하고 JSON·SSE·프로토콜 변환 응답에서 복원합니다. 원본은 프로세스 메모리에만 남습니다.",
    "ps1Tag": "메모리 내 마스킹",
    "ps1Title": "외부 전송 전 비밀 값을 치환하고 응답에서 복원.",
    "ps2Desc": "기본 비활성화(127.0.0.1 전용). share on 후 SHA-256 해시 호출자 키를 발급해 일일 토큰, 월간 USD, 모델 제한을 적용합니다. 원격 설정 및 WebDAV/S3 동기화는 원본 Magpie를 사용하세요.",
    "ps2Tag": "LAN 공유 + 호출자 한도",
    "ps2Title": "원본 공급자 키를 노출하지 않고 LAN 공유.",
    "psLead": "민감 정보는 메모리에만 보관하고, 호출자별 한도로 LAN에서 안전하게 공유하며, pace 라우팅으로 리셋이 임박한 한도를 먼저 소진합니다.",
    "psTitle": "프라이버시 보호 & LAN 공유",
    "release": "릴리스",
    "required": "필수",
    "retry": "기본적으로 연결 실패, HTTP 429 또는 명시적 한도 소진(402/422) 시에만 예비 서버를 순서대로 시도합니다. 5xx/시간 초과 POST는 --shared-idempotency + Idempotency-Key 또는 --failover-on-5xx가 없으면 재전송하지 않습니다. 스트리밍 시작 후나 빈 HTTP 200에서는 재시도하지 않습니다.",
    "scene429": "429 예비 전환",
    "scene503": "503 재전송 안 함",
    "sceneBridge": "프로토콜 브리지",
    "sceneLoop": "루프 차단",
    "scenePause": "휴대폰 일시정지",
    "scope": "Magpie-Rust는 로컬 라우팅, 단일 단계 페일오버 그룹, 프로토콜 브리지, 예산·LAN 일시정지 제어에 더해 내장 순수 Rust MCP 라우팅/Hub 및 선택적 로컬 Bun 플러그인 호스트(JS/TS 플러그인 사용 시에만 Bun 필요)에 집중합니다. 플러그인 로그인, Library/스킬 동기화, 런타임 UI 페이지, 의도 라우팅, 클라우드 동기화는 의도적으로 제외하며 원본 yetone/magpie와 공존할 수 있습니다.",
    "scopeCanBadge": "이전 가능",
    "scopeCanBody": "`import-magpie`로 지원하는 Anthropic Messages, OpenAI Chat, Responses 제공자, 키 풀, 모델 목록, `quotaGroups`를 가져올 수 있습니다(`--no-logins`로 OAuth 제외 가능).",
    "scopeCanTitle": "지원 제공자 및 키 풀 가져오기",
    "scopeKeepBadge": "원본 유지 / 공존",
    "scopeKeepBody": "플러그인 OAuth 로그인과 자동 업데이트, Library 클라이언트 플러그인·공유 스킬 동기화, 런타임 UI 페이지와 커스텀 에이전트 어댑터, Copilot 로그인, `smart`/중첩/의도 라우팅, WebDAV/S3 동기화는 원본 `yetone/magpie`를 유지하거나 함께 실행하세요.",
    "scopeKeepTitle": "플러그인 로그인, Library, Copilot 및 동기화",
    "scopeManualBadge": "수동 설정 / 부분 지원",
    "scopeManualBody": "단일 단계 그룹을 수동으로 재구성합니다(`order`→`failover`, `rotate`→`round-robin`; `usage`/`pace` 확인). Codex/Claude/Gemini OAuth, 6개 클라이언트 `mcp-client`와 MCP stdio/Hub, 그리고 필요 시에만 Bun을 사용하는 로컬 Bun 도구 플러그인·Chat 제공자 호스트·루프백 Chat 미들웨어를 지원합니다.",
    "scopeManualTitle": "그룹, OAuth, MCP 및 로컬 Bun 플러그인",
    "seeDesktopSteps": "PC 설치 단계 보기",
    "skip": "본문으로 이동",
    "source": "안정 버전 Rust와 Cargo로 소스 빌드",
    "stKeep": "원본 유지",
    "stManual": "수동 / 부분",
    "stMigratable": "이전 가능",
    "starBannerBody": "Magpie-Rust는 MIT 라이선스로 독립 개발되며 yetone/magpie와 제휴 관계가 없습니다. 열린 PR 확인, 이슈 제보 및 기여를 환영합니다.",
    "starBannerTitle": "코드 확인, 이슈 제보 또는 PR 참여",
    "starCta": "Star",
    "starHero": "GitHub Star 누르기",
    "startTitle": "1분 만에 시작",
    "stream": "JSON과 SSE는 바이트 순서를 유지합니다. 도구 델타 없는 tool_calls 종료나 업스트림 끊김은 오류로 종료되며 시작된 스트림은 재시도하지 않습니다.",
    "tabDashboard": "대시보드",
    "tabDesktop": "데스크톱 · 설치",
    "tabPhone": "휴대폰 · 페어링",
    "tabSetup": "클라이언트 연결",
    "tests": "의존성을 설치하면 인터넷이나 모델 없이 실제 클라이언트 요청을 재생해 테스트합니다.",
    "themeToggle": "다크 모드 전환",
    "troubleCertBody": "휴대폰이 인증서 CA를 신뢰해야 하며 SAN에 PC의 사설 IPv4(RFC 1918)가 들어 있어야 합니다. 같은 LAN인지 확인 후 다시 시도하세요.",
    "troubleCertBtn": "HTTPS / 인증서 차단",
    "troubleCertHead": "인증서 미신뢰 또는 LAN IP 불일치",
    "troubleControlBody": "두 프로세스가 같은 --control-dir을 쓰지 않으면 제어 버튼이 숨겨집니다. 503 미확인이 뜨면 companion.py를 중지하고 magpie-rust.gate를 active 0으로 되돌린 뒤 재시작하세요.",
    "troubleControlBtn": "일시 중지 없음 / 미확인",
    "troubleControlHead": "읽기 전용 모드 또는 게이트 파일 오류",
    "troubleExpiredBody": "QR 토큰은 120초 동안 한 번만 사용할 수 있습니다. PC에서 companion.py를 다시 시작해 새 QR을 만들고 다른 브라우저에서 먼저 열지 마세요.",
    "troubleExpiredBtn": "QR 만료 / 다시 페어링",
    "troubleExpiredHead": "일회용 링크가 만료되었거나 이미 사용됨",
    "troubleTitle": "페어링 또는 제어가 안 되나요? 화면의 상태를 선택하세요:",
    "tryDemoCta": "모의 데모 체험",
    "unofficialBadge": "독립 프로젝트 · 비공식",
    "unofficialNotice": "공식 제휴나 승인이 없는 별개 프로젝트:",
    "usage": "한도는 요청 수와 본문 바이트로 계산합니다. 출력 바이트와 보고된 토큰은 통계에만 사용합니다. 추정치는 청구액이나 절감액을 뜻하지 않습니다.",
    "v011ChDesktop": "Desktop macOS",
    "v011ChScript": "CLI 스크립트",
    "v011ChWin": "Windows ZIP",
    "v011HybridDesc": "지원 OAuth 제공자를 같은 그룹의 API 키 제공자 앞에 두세요. 429, 한도 소진 또는 갱신 실패 시 x-magpie-provider 표시와 함께 예비 API 키로 전환할 수 있습니다(유료 예비는 비용이 발생할 수 있음).",
    "v011HybridTag": "하이브리드 장애 조치 · 구독 → API",
    "v011HybridTitle": "구독 한도를 먼저 쓰고 429 시 API 키 예비로 전환.",
    "v011Lead": "로그인된 Codex, Claude, Gemini CLI 자격 증명을 Rust로 가져오고, API 키 예비와 함께 그룹에 배치하며 설치 채널별 업그레이드 명령을 확인하세요.",
    "v011MetaExpired": "API 폴백 활성 · magpie-rust auth import gemini",
    "v011MetaExpiring": "만료 전 단일 비행 갱신",
    "v011MetaValid": "2시간 후 만료 · 자동 갱신 준비됨",
    "v011OAuthDesc": "자격 증명은 ~/.config/magpie-rust/magpie.json(Unix 0600)에 저장되며 토큰, 이메일, 계정 ID는 stdout, stderr, 로그, --json, /api/status에 출력되지 않습니다. Copilot 및 플러그인 로그인은 원본 Magpie를 유지하세요.",
    "v011OAuthTag": "지원 OAuth 자격 증명 · 마스킹된 상태 출력",
    "v011OAuthTitle": "Codex, Claude, Gemini 만료 전 갱신 및 단일 401 리프레시.",
    "v011StateExpired": "만료됨",
    "v011StateExpiring": "곧 만료",
    "v011StateValid": "유효",
    "v011Title": "지원 OAuth 가져오기, 하이브리드 전환 및 채널별 업그레이드",
    "v011UpgradeDesc": "텔레메트리 없이 24시간마다 안정 버전을 확인하며 자동 설치하지 않고 ~/.config/magpie-rust 설정을 유지합니다. 업그레이드 후 이전 데몬이 실행 중이면 magpie-rust down && magpie-rust up을 실행하세요.",
    "v011UpgradeNote": "언제든 magpie-rust update로 감지된 채널을 확인하고, MAGPIE_RUST_NO_UPDATE_CHECK=1로 자동 확인을 끌 수 있습니다.",
    "v011UpgradeTag": "채널 인식 업그레이드 · 비자동 설치",
    "v011UpgradeTitle": "magpie-rust update가 설치 채널을 감지해 정확한 명령을 안내합니다.",
    "verified": "로컬 측정",
    "verifiedDetail": "로컬 기준:v0.14.2 macOS arm64 local baseline carried forward through v0.14.13: CLI 7.78 MiB (8,154,656 B), idle RSS 5.4 MiB (12.3 MiB loaded), Apple M5 loopback mock JSON p50 +62 µs, SSE p50 +78 µs · historical local DMG measurement 7.79 MiB (8,168,253 B), not a public release artifact; public release DMG size varies by release.",
    "verifyStep1Body": "실행 후 상단에 Running on 127.0.0.1:8787이 표시되는지 확인하세요. 창을 닫아도 트레이 메뉴는 계속 실행됩니다.",
    "verifyStep1Title": "데스크톱 창 및 트레이",
    "verifyStep2Body": "curl http://127.0.0.1:8787/healthz가 200 ok를 반환하면 로컬 게이트웨이가 정상 대기 중입니다(업스트림 미호출).",
    "verifyStep2Title": "/healthz 확인",
    "verifyStep3Body": "포트 연결, TCP 지연 시간, 구버전 데몬 경고, 그리고 Claude Code, Codex, OpenCode, Gemini CLI 연결 상태를 점검합니다.",
    "verifyStep3Title": "magpie-rust doctor 실행",
    "whyLead": "전환 전에 고정 버전 yetone/magpie v0.1.7847과 비교하세요. Magpie-Rust는 이제 순수 Rust MCP 라우팅과 선택적 로컬 Bun 플러그인을 지원하며, 플러그인 로그인·Library 동기화·Copilot·의도 라우팅은 원본 yetone/magpie와 공존할 수 있습니다.",
    "whyTitle": "어떤 기능을 이전할 수 있나요?",
    "window": "일정 시간 안에 메서드, 경로, 쿼리, 인증 정보, 작업, 본문이 같은 요청이 한도를 넘으면 전달 전에 차단합니다(duplicate_request).",
    "windows": "ZIP과 .sha256을 내려받아 Get-FileHash로 검증하세요.",
    "wiring": "Desktop과 CLI는 동일한 엔드포인트 재정의 방식을 사용합니다. 먼저 클라이언트를 닫으세요. 연결 시 .magpie-rust.bak 백업과 .magpie-rust.json 표식을 기록하고, 해제 시 원래 클라이언트 설정을 복원하거나 새 파일을 제거합니다. 가져온 제공자 설정은 ~/.config/magpie-rust/magpie.json에 유지됩니다.",
    "wizardTitle": "Magpie-Rust 초기 설정"
  },
  "es": {
    "agentLead": "Pega esta frase en Claude Code, Codex u OpenCode.",
    "agentPrompt": "Instala magpie-rust desde github.com/wnzai/magpie-rust (con brew trust wnzai/tap && brew install wnzai/tap/magpie-rust o el instalador verificado), añade mis proveedores con magpie-rust provider add, crea un grupo de respaldo, vincula mi agente con magpie-rust claude group/<name>, ejecuta magpie-rust up y magpie-rust doctor y muestra magpie-rust quota sin realizar una solicitud de pago.",
    "agentTitle": "Deja que tu agente lo instale",
    "allPlatforms": "Todas las plataformas ↓",
    "androidTestBadge": "APK Android · Firma oficial offline",
    "androidTestLink": "Descargar APK Android ↗",
    "androidTestNote": "APK firmado offline con clave oficial (no publicado en tienda). Verifica su .sha256 y la huella del certificado antes de instalarlo, o usa la PWA en LAN.",
    "archControl": "Bandeja de escritorio / Android Companion (HTTPS LAN)",
    "archGate": "Compuerta Pausa / Reanudar (magpie-rust.gate · HTTP 503)",
    "archGateway": "Magpie-Rust (127.0.0.1:8787 · Presupuestos + Anti-bucles + OpenAI ↔ Anthropic)",
    "archUpstream": "APIs principal y de respaldo",
    "architecture": "Arquitectura",
    "artifacts": "En macOS, compara primero el SHA-256 del DMG con SHA256SUMS.txt de la misma versión. El DMG no está firmado. Tras montarlo, ejecuta codesign --verify --deep --strict sobre la .app que contiene. La app y sus dos ejecutables solo tienen firmas ad-hoc, sin firma de Apple Developer ID ni notarización de Apple. Estas firmas no acreditan la identidad del desarrollador ni garantizan que Gatekeeper permita la ejecución.",
    "b2Desc": "Añade cuentas con clave API o modelos locales, crea grupos planos, vincula las CLI compatibles, guarda perfiles y consulta los registros de uso. El registro comprime automáticamente las solicitudes antiguas y conserva una copia de seguridad.",
    "b2Tag": "FLUJO CLI",
    "b2Title": "Comandos enfocados en la pasarela local.",
    "b4Desc": "Las solicitudes repetidas dentro de la ventana y las tareas que superan los límites de X-Magpie-Task-Id se rechazan localmente con HTTP 400 (x-should-retry: false) antes de llegar al proveedor. Con la app LAN HTTPS opcional, PAUSE devuelve HTTP 503 a nuevas solicitudes mientras terminan las activas.",
    "b4Tag": "LÍMITES LOCALES Y PAUSA EN LAN",
    "b4Title": "Detiene bucles duplicados en HTTP 400. Pausa nuevo tráfico LAN en HTTP 503.",
    "bridgeDesc": "Las rutas del mismo protocolo pasan sin cambios. /bridge/v1/* traduce Messages ↔ Chat y Responses → Messages aislando credenciales y sin reenvío automático de POST 5xx por defecto.",
    "bridgeTitle": "Puente OpenAI ↔ Anthropic y 503 sin reenvío por defecto",
    "budget": "Límites de uso",
    "cAgents": "Agentes → provider/model",
    "cAgentsHint": "clic para cambiar",
    "cBreakerHint": "Púlsalo. Las nuevas solicitudes reciben HTTP 503 en local; los turnos en curso terminan.",
    "cBudget": "PRESUPUESTO · refactor-42",
    "cLog503Client": "503 devuelto · reserva recibió 0 solicitudes",
    "cLog503Skip": "ambiguous_5xx_post · POST de pago no reenviado",
    "cLogBind": "asignado a {route}",
    "cLogBridged": "traducida {from} → {to}",
    "cLogBudget": "task_requests_exceeded · bloqueada en local",
    "cLogDup": "duplicate_request · bucle bloqueado en local",
    "cLogFailover": "failover → {to}",
    "cLogLimited": "límite de tasa · probando la siguiente cuenta",
    "cLogPauseOn": "corte móvil activado · los turnos en curso terminan",
    "cLogPaused": "en pausa · bloqueada en local, sin llamar al upstream",
    "cLogProfile": "perfil {profile} activo · agentes reasignados",
    "cLogReset": "simulación reiniciada",
    "cLogResume": "reanudado · reenviando de nuevo",
    "cLogRouted": "enrutado a {route}",
    "cLoop": "Simular bucle ×4",
    "cPause": "Corte móvil: pausar",
    "cPaused": "❚❚ En pausa",
    "cPoolStat": "Reenvío POST 503",
    "cQuota": "Cuota · tokens",
    "cReset": "Reiniciar",
    "cResume": "Reanudar",
    "cRunning": "● En marcha",
    "cSend": "Enviar solicitud",
    "cSim429": "Simular 429",
    "cSim503": "Simular 503",
    "caps": "Limita bytes por solicitud y totales por X-Magpie-Task-Id.",
    "chg0127Body": "Limpia entradas huérfanas de `live-gateways/` y archivos de concesión obsoletos tras `SIGKILL` en `up`, `down`, `status`, `doctor` y `quota` (Unix y Windows); detecta automáticamente `~/.config/opencode/opencode.jsonc` sin `OPENCODE_CONFIG` (con restauración byte a byte en `disconnect`) y corrige la condición de carrera de `SHA256SUMS.txt` del APK; refuerza la renovación OAuth singleflight, el failover híbrido y la visibilidad del estado de renovación de suscripciones.",
    "chg0127Title": "Parche anterior · v0.14.9",
    "chg0130Body": "v0.14.13 corrige la decodificación acotada de Codex Responses, conserva resultados de herramientas Antigravity, añade cuota de cuenta opcional, gestiona probes WebSocket y ajusta el registro de proveedores y el panel.",
    "chg0130Title": "Qué ha cambiado en v0.14.13",
    "cliKeyOnly": "sin definir (solo CLI/entorno)",
    "cmpColDecision": "Decisión de migración (frente a yetone/magpie v0.1.7847)",
    "cmpColStatus": "Estado",
    "cmpColWorkflow": "Función",
    "cmpRefLink": "Referencia original (v0.1.7847)",
    "cmpTableLabel": "Tabla comparativa",
    "cmpScrollHint": "Desliza horizontalmente para comparar columnas",
    "cmpTestLink": "Pruebas de migración",
    "companion": "Complemento opcional HTTPS en LAN para consultar el estado y activar la pausa local desde el móvil. El modo sin conexión solo muestra la interfaz.",
    "contribBody": "Consulta los cambios publicados, informa de errores o diferencias de compatibilidad, revisa las Pull Requests abiertas y consulta la guía de contribución.",
    "contribTag": "COMUNIDAD · PR E INCIDENCIAS",
    "contribTitle": "Incidencias, PR y contribuciones",
    "copied": "Copiado",
    "copiedLink": "✓ Enlace copiado",
    "copyInstall": "Copiar",
    "copyPrompt": "Copiar prompt",
    "copyReleaseLink": "Copiar enlace de escritorio",
    "custom": "Proveedor personalizado de Codex",
    "default": "Valor predeterminado",
    "demoBadge": "SIMULADO EN NAVEGADOR · SOLO DATOS FICTICIOS · SIN CONEXIÓN LOCAL",
    "demoTag": "SIMULADO",
    "desktopMockCaption": "Panel de escritorio de ejemplo · datos locales simulados",
    "desktopStartSub": "Descarga Magpie-Rust Desktop v0.14.13 o usa Homebrew / CLI. Verifica la pasarela en local antes de conectar clientes.",
    "desktopStartTitle": "Instala para tu sistema y confirma que funciona",
    "desktopText": "La aplicación Tauri 2 inicia y detiene el mismo binario magpie-rust, configura como magpie-rust init, copia comandos de cliente y ajusta presupuestos y la ventana de duplicados. El panel consulta GET /api/status cada segundo para mostrar cuotas, conectividad, latencia p50/p99 y solicitudes bloqueadas con motivo. La pestaña Extensiones, offline por defecto, inspecciona backends MCP y confianza de plugins locales con confirmación en línea y comprobación de conexión de solo lectura. Sigue el tema del sistema y ofrece ocho idiomas.",
    "disabled": "2,000 (0 desactiva)",
    "dlAndroid": "Complemento LAN · .apk firmado",
    "dlTitle": "Descargar v0.14.13",
    "dockerText": "Compose solo publica en la interfaz local del host (127.0.0.1:8787). Elige un destino accesible desde el contenedor. Añade autenticación y TLS antes de exponer la pasarela al exterior.",
    "duplicates": "Bloqueo de duplicados",
    "encoding": "Se analiza hasta 1 MiB de JSON sin comprimir para medir el uso. Cada evento SSE admite hasta 1 MiB. El SSE comprimido devuelve unsupported_sse_encoding.",
    "env": "Variable de entorno",
    "exCase429": "Ante un 429, el respaldo `p2/m2` responde `200` con `x-magpie-provider: p2`. En uso real, cambiar a un respaldo de pago puede generar cargos.",
    "exCase503": "Ante un 503, el cliente recibe `503` (con `x-magpie-failover-skipped`) y el respaldo `p2/m2` recibe 0 solicitudes. El reenvío POST 5xx sigue desactivado salvo que habilites `--shared-idempotency` + `Idempotency-Key` o `--failover-on-5xx`.",
    "exLead": "Comprueba cómo trata la pasarela real un 429 frente a un 503 con servidores locales simulados, y qué escribe y revierte una prueba con un cliente.",
    "exMockDesc": "En la prueba de integración siguiente, `POST /v1/messages` con el modelo `group/safe-g` va primero a `p1/m1` en servidores locales simulados (sin cobros reales):",
    "exMockTag": "PASARELA REAL · SERVIDORES SIMULADOS",
    "exMockTitle": "El 429 prueba respaldo. El 503 no reenvía un POST de pago por defecto.",
    "exRevDesc": "Cierra Claude Code primero. Previsualiza con `--dry-run --no-logins` y revisa avisos. Sin `--no-logins`, `import-magpie` también puede copiar inicios de sesión compatibles desde `logins.json`.",
    "exRevRevert": "**Alcance reversible:** `magpie-rust disconnect claude` solo restaura la configuración de ese cliente (`.magpie-rust.bak` o elimina un archivo recién creado; integra antes tus ediciones manuales). Ejecuta `magpie-rust down` de forma opcional solo si iniciaste la pasarela para esta prueba y ningún otro cliente la usa. Tu `~/.config/magpie-rust/magpie.json` existente se conserva intacto; elimina solo las entradas añadidas en esta prueba si ya no las necesitas.",
    "exRevTag": "PROBAR UN CLIENTE · ALCANCE REVERSIBLE",
    "exRevTitle": "Previsualiza, conecta un cliente y verifica qué revierte disconnect.",
    "exSimBoundary": "La consola del navegador superior y el GIF de escritorio inferior son simulaciones con datos ficticios y no realizan llamadas reales.",
    "exTitle": "Respaldo 429, seguridad POST 503 y prueba reversible",
    "extBoundMoreSummary": "Más límites técnicos (alcance OpenWork, límites SSE y funciones fuera de alcance)",
    "extBoundTag": "CONFLICTOS · CONFIRMACIÓN · COEXISTENCIA",
    "extBoundTitle": "Límites clave antes de conectar",
    "extCopyConnect": "Copiar conexión",
    "extCopyDisable": "Copiar desactivación",
    "extCopyDisconnect": "Copiar desconexión",
    "extCopyEnable": "Copiar activación",
    "extCopyInspect": "Copiar inspección",
    "extCopyPreview": "Copiar vista previa",
    "extCopyRollback": "Copiar reversión",
    "extCopyTrust": "Copiar aprobación",
    "extCopyUpdate": "Copiar actualización",
    "extLead": "Plantillas breves por pasos con rutas sustituibles. Esta página estática nunca accede a tu equipo, carga motores externos ni ejecuta comandos: revisa y sustituye tus rutas paso a paso en tu terminal.",
    "extMcpDesc": "Elige un cliente abajo. `--home /abs/path/demo` aísla el `mcp.json` de Magpie-Rust; `--project` apunta a un espacio de trabajo sin tocar archivos globales (`--global` solo explícito) y nunca activa autoaprobación.",
    "extMcpDisconnectTitle": "Desconectar (quita solo \"magpie-rust\" y conserva otros servidores y comentarios)",
    "extMcpMoreSummary": "Comprobar estado / catálogo y Desconectar (acciones separadas)",
    "extMcpRegisterTitle": "1. Registrar el servidor en mcp.json de Magpie-Rust",
    "extCopyRegister": "Copiar registro",
    "extMcpStep1": "2. Previsualizar sin modificar archivos",
    "extMcpStatusTitle": "Ver el estado de la configuración del cliente",
    "extCopyStatus": "Copiar estado",
    "extMcpCheckTitle": "Iniciar local y listar herramientas sin ejecutarlas",
    "extCopyCheck": "Copiar sondeo",
    "extMcpStep2": "3. Conectar aparte tras revisar la vista previa",
    "extMcpTag": "VINCULACIÓN MCP · RUST PURO (SIN BUN)",
    "extMcpTitle": "Elige un cliente: primero previsualiza, luego conecta aparte",
    "extNoteClaude": "**Aprobación y alcance:** `.mcp.json` de proyecto permanece en `Pending approval` en Claude Code y nunca escribe `enableAllProjectMcpServers`. Independiente de `~/.claude/settings.json`.",
    "extNoteCodex": "**Aprobación y alcance:** `.codex/config.toml` de proyecto solo carga tras marcar el proyecto como confiable en Codex (`approval_policy` y `sandbox_mode` nunca se escriben). Conserva comentarios `#` en `args`.",
    "extNoteCursor": "**Aprobación y alcance:** Mantiene la confirmación por herramienta de Cursor. `disconnect` conserva `\"mcpServers\": {}` en archivos preexistentes o editados.",
    "extNoteGemini": "**Aprobación y alcance:** Omite `trust` para pedir confirmación por herramienta en Gemini CLI y el alias `magpie-rust` evita `_`. Si `~/.gemini/settings.json` tiene un marcador proxy `.magpie-rust.json`, usa `--project`.",
    "extNoteOpencode": "**Conflicto y aprobación:** Usa `mcp.servers[\"magpie-rust\"]` de OpenCode v2 sin `permission: \"allow\"`. Comparte `<DIR>/opencode.jsonc` con OpenWork (`mcp.<name>` plano): no mezcles ambos en la misma carpeta (`all --project` bloquea el conflicto).",
    "extNoteOpenwork": "**Alcance, conflicto y confirmación de OpenWork:** OpenWork exige `--project <WORKSPACE>` como destino del cliente (`--home` solo o `--global` no están soportados; `--home /abs/path/demo` antes de `mcp-client` solo aísla el `mcp.json` de Magpie-Rust). Rechaza UTF-8 con BOM, nunca modifica `runtime.sqlite` y colisiona con OpenCode v2 `mcp.servers` en `opencode.jsonc`. Tras conectar, pulsa **Reload engine** y confirma cada herramienta.",
    "extPlugDesc": "La pasarela base y el enrutamiento MCP necesitan **cero Bun**. Instala Bun aparte solo para plugins locales JS/TS (corre con privilegios de tu usuario, sin sandbox). Mantén cada paso separado: nunca encadenes `inspect` a `trust` a ciegas.",
    "extPlugDisableTitle": "Desactivar plugin (conserva la carpeta fuente)",
    "extPlugMoreSummary": "Cambiar versión, revertir o desactivar (acciones separadas)",
    "extPlugNote": "`update` y `rollback` muestran primero un digest de revisión (`--json`) y luego exigen `--accept REVIEW` manual y volver a `enable` (invalidando sesiones previas). `disable`/`uninstall` detienen llamadas sin borrar tu código. Para archivos npm, verifica antes SHA-512 con `plugin host unpack`.",
    "extPlugRollbackTitle": "Previsualizar reversión en un paso (solo lectura)",
    "extPlugStep1": "1. Inspeccionar código (solo lectura; nunca ejecuta JS)",
    "extPlugStep2": "2. Aprobar manualmente tras revisar código y SHA-256 (sigue desactivado)",
    "extPlugStep3": "3. Activar y exponer al cliente MCP seleccionado",
    "extPlugTag": "PLUGINS LOCALES BUN · BUN SOLO BAJO DEMANDA",
    "extPlugTitle": "Inspeccionar, aprobar SHA-256 manualmente y luego activar",
    "extPlugUpdateTitle": "Previsualizar cambio de versión (solo lectura)",
    "extRuleBun": "**Bun bajo demanda y hooks SSE:** Rust puro cubre pasarela, `mcp serve`, `mcp hub` opcional, `--on-demand`, `mcp-client` y `block-patterns` nativo. Bun local añade herramientas MCP revisadas, proveedores Chat loopback (`plugin host serve`), `check-middleware` offline y middleware loopback `POST /v1/chat/completions` para un modelo (apagado por defecto: JSON en búfer `request`/`response`/`both` de solo texto, o hook SSE `event` separado solo para deltas de texto en `choices[].delta.content`).",
    "extRuleCoexist": "**Coexiste con Magpie original:** Mantén `yetone/magpie` en su propio puerto loopback (p. ej. `127.0.0.1:3425`) para login de plugins, Library o hooks no cubiertos, y enlaza modelos Chat/SSE seleccionados con `plugin add`. `--home` aísla el registro de Magpie-Rust; `mcp-client` rechaza editar archivos globales con marcador `.magpie-rust.json` activo.",
    "extRuleConfirm": "**Confirmación por herramienta y SSE en MCP Hub:** `mcp-client` nunca escribe `trust: true`, `permission: \"allow\"`, `approval_policy` ni `enableAllProjectMcpServers`. `--on-demand` `find_tools` nunca ejecuta herramientas; `mcp hub --on-demand` emite `notifications/tools/list_changed` por GET SSE (1 flujo/sesión, sin repetición de eventos, progreso, suscripciones ni OAuth MCP).",
    "extRuleConflict": "**Conflicto OpenWork vs OpenCode y confirmación:** Ambos usan `opencode.jsonc`, pero OpenWork usa `mcp.<name>` plano (sin BOM UTF-8) y OpenCode v2 usa `mcp.servers.<name>` anidado. `mcp-client` rechaza mezclarlos (`all --project` bloquea colisiones) y nunca escribe autoaprobación: cada llamada requiere confirmación herramienta por herramienta.",
    "extRuleOpenworkScope": "**--project de OpenWork vs --home de Magpie-Rust:** OpenWork exige siempre `--project <WORKSPACE>` como destino del cliente (`--home` solo o `--global` no sirven); pasar `--home /abs/path/demo` antes de `mcp-client` únicamente aísla el `mcp.json` de Magpie-Rust. Nunca toca `runtime.sqlite`; pulsa **Reload engine** tras conectar.",
    "extRuleSseLimit": "**Límites de hooks SSE y plugins:** `--middleware-hook event` no puede filtrar/descartar eventos, reescribir índice/motivo de fin/argumentos de herramientas, manejar contenido no textual u otros protocolos ni combinarse con `request`. Fuera de alcance: descargas automáticas, OAuth de plugins, sincronización Library/skills, páginas UI, adaptadores personalizados, hooks JS multiruta/cuenta/uso y sincronización en la nube.",
    "extTargetClaude": "Archivo destino: <DIR>/.mcp.json (--project) · o <HOME>/.claude.json (--home / --global)",
    "extTargetCodex": "Archivo destino: <DIR>/.codex/config.toml (--project) · o <HOME>/.codex/config.toml (--home / --global)",
    "extTargetCursor": "Archivo destino: <DIR>/.cursor/mcp.json (--project) · o <HOME>/.cursor/mcp.json (--home / --global)",
    "extTargetGemini": "Archivo destino: <DIR>/.gemini/settings.json (--project) · o <HOME>/.gemini/settings.json (--home / --global)",
    "extTargetOpencode": "Archivo destino: <DIR>/opencode.jsonc (v2 mcp.servers) · o <HOME>/.config/opencode/opencode.jsonc",
    "extTargetOpenwork": "Archivo destino: <WORKSPACE>/opencode.jsonc (--project obligatorio; mcp.<name> plano, UTF-8 sin BOM)",
    "extTitle": "Inicio rápido de plugins locales y MCP",
    "features": "Funciones",
    "flag": "Opción",
    "focus": "Por qué un alcance menor que Magpie",
    "footer": "Proyecto independiente de código abierto; sin afiliación con yetone/magpie. Sin fuentes externas ni rastreadores.",
    "guide": "Despliegue",
    "headline": "Prueba respaldo ante HTTP 429, mantiene desactivado el reenvío de POST 503 por defecto y añade enrutamiento MCP en Rust puro más plugins locales Bun opcionales. Ejecuta primero plugin host login y después plugin host serve --oauth para leer la sesión guardada; Library e intención son áreas de compatibilidad separadas.",
    "health": "GET /healthz devuelve 200 ok si la pasarela funciona. No comprueba el servidor de destino ni las credenciales.",
    "heroValue": "Una pasarela local en Rust para Claude Code, Codex, OpenCode y Gemini CLI que unifica claves API, modelos locales y cuentas OAuth compatibles. Edita un proveedor en la aplicación de escritorio o con provider update.",
    "install": "Instalar",
    "installer": "Instala con Homebrew (brew trust wnzai/tap && brew install wnzai/tap/magpie-rust) o con el script (verifica v0.14.13 .sha256 en ~/.local/bin).",
    "intro": "Magpie-Rust es una pasarela local independiente en Rust (sin afiliación con yetone/magpie) para Claude Code, Codex, OpenCode y Gemini CLI con claves API, modelos locales o cuentas OAuth compatibles, con respaldo ante 429 y sin reenvío automático de POST 503.",
    "keys": "Usa solo destinos de confianza. Cada servidor al que se intenta conectar recibe el cuerpo original y Authorization o x-api-key. Sin telemetría.",
    "language": "Idioma",
    "limits": "La memoria se borra al reiniciar. Máximo de 4096 tareas y 4096 resúmenes activos. Sin autenticación integrada ni balanceo.",
    "linkChangelog": "CHANGELOG completo",
    "linkContribute": "Contribuir",
    "linkDiscussions": "Debates",
    "linkIssues": "Incidencias abiertas",
    "linkPrs": "PR abiertas",
    "linkReleaseNotes": "Notas de v0.14.13",
    "linkReleaseNotesPrev": "Notas de v0.14.9",
    "linkReportBug": "Reportar error",
    "linkRequestFeat": "Proponer función",
    "logs": "Los registros JSON de stderr (request, response_usage) omiten consultas, cuerpos, instrucciones, texto del modelo, credenciales e identificadores originales de tarea.",
    "mRowClientPlugins": "Plugins de cliente",
    "mRowClientPluginsDesc": "Sin sincronización Library para plugins de Claude o paquetes Pi ni descargas automáticas de plugins. Gestiona las extensiones del cliente aparte o coexiste con Magpie original.",
    "mRowClients": "Configuración de clientes",
    "mRowClientsDesc": "Los adaptadores proxy cubren Claude Code, Codex, OpenCode y Gemini CLI; mcp-client también vincula OpenWork y Cursor (6 clientes en total, aislados por defecto). Conserva Magpie original para Pi y otros adaptadores.",
    "mRowExt": "Herramientas y extensiones",
    "mRowExtDesc": "El host local opcional de plugins Bun (`plugin host inspect`/`trust`/`enable`/`mcp`, más `update`/`rollback`) expone herramientas JS/TS revisadas sobre MCP stdio (Bun solo bajo demanda; corre con privilegios de tu usuario, sin sandbox). Conserva Magpie original para páginas UI, adaptadores de agentes, sesiones JS compartidas o servicios en segundo plano.",
    "mRowGroups": "Grupos de enrutamiento",
    "mRowGroupsDesc": "Recrea grupos sin anidar: cambia `order` por `failover` y `rotate` por `round-robin`, y revisa `usage` y `pace`. No hay `smart`, grupos anidados ni clasificación por intención.",
    "mRowKeys": "Claves API y modelos",
    "mRowKeysDesc": "Importa proveedores compatibles de Anthropic Messages, OpenAI Chat y Responses, grupos de claves, listas de modelos y `quotaGroups` con `import-magpie`. Revisa las entradas omitidas. Edita un proveedor en la aplicación de escritorio o con `provider update`.",
    "mRowMcp": "MCP y biblioteca",
    "mRowMcpDesc": "Enrutador MCP stdio integrado en Rust puro (`mcp serve`), MCP Hub local autenticado opcional (`mcp hub`, `--share-stateless` explícito), descubrimiento `--on-demand`, `mcp doctor --probe`, `mcp pin`, `mcp-client` para 6 clientes y pestaña Extensiones en escritorio (sin Bun). Conserva Magpie original para Library/skills compartidas, OAuth MCP, repetición de eventos o suscripciones de recursos.",
    "mRowMiddleware": "Middleware de pasarela",
    "mRowMiddlewareDesc": "`block-patterns` nativo (`guard on rules.json`) corre en Rust puro sin Bun. El middleware local opcional en Bun ofrece `plugin host check-middleware` sin conexión (`onRequest`/`onProvider`/`onEvent`/`onResponse`) y hooks Chat en loopback para un modelo explícito (apagado por defecto: JSON en búfer `request`/`response`/`both` de solo texto, o un hook SSE `event` separado solo para deltas de texto en `choices[].delta.content`, sin filtrar/descartar eventos ni combinar con `request`). Conserva Magpie para hooks JS multiprotocolo o de cuenta/uso.",
    "mRowOAuth": "OAuth e inicios de sesión",
    "mRowOAuthDesc": "Importa credenciales de Codex, Claude o Gemini (`auth import` o `import-magpie`; usa `--no-logins` para omitirlas). Revisa el modelo y el protocolo. Conserva Magpie para Copilot y acceso por plugins.",
    "mRowProvPlugins": "Plugins de proveedor",
    "mRowProvPluginsDesc": "El host local opcional de proveedores en Bun (`plugin host serve`, Bun solo bajo demanda) ejecuta plugins compatibles con OpenAI Chat Completions y SSE previamente inspeccionados y aprobados por SHA-256. Coexiste con Magpie original (puente loopback `plugin add`) para OAuth/login de plugins, renovación de tokens, paquetes pi o SDKs ajenos a Chat.",
    "mRowShare": "Compartición y sincronización",
    "mRowShareDesc": "Las claves LAN admiten límites diarios de tokens y mensuales en USD. Conserva Magpie original para configuración remota y sincronización WebDAV o S3.",
    "mock": "Grabación simulada con servidor local de pruebas",
    "navChanges": "Cambios",
    "navCompare": "Migración",
    "navDemo": "Demo",
    "navDownload": "Descargar",
    "navExample": "429 y 503",
    "navExtensions": "Plugins y MCP",
    "noPcBody": "Prueba ahora la demo segura de Pausa y Reanudación abajo, o copia el enlace de descarga para abrirlo en macOS, Windows o Linux.",
    "noPcTitle": "¿Aún no tienes Magpie-Rust en un ordenador?",
    "oauthMockCaption": "Estados OAuth redactados de ejemplo · solo datos ficticios",
    "offline": "Demostración sin conexión",
    "osDetected": "Recomendado para tu sistema",
    "osDetectedUnknown": "Todas las plataformas",
    "osDownloadAndroid": "Descargar APK de Android (v0.14.13)",
    "osDownloadIos": "Emparejar por LAN HTTPS (PWA)",
    "osDownloadLinux": "Descargar para Linux x64 (.AppImage)",
    "osDownloadMac": "Descargar para macOS arm64 (.dmg)",
    "osDownloadUnknown": "Elegir plataforma (v0.14.13)",
    "osDownloadWin": "Descargar para Windows x64 (.msi)",
    "osMetaAndroid": "APK complementario firmado para LAN en Android (requiere una pasarela de escritorio en macOS, Windows o Linux). Verifica .sha256 antes de instalar.",
    "osMetaIos": "iOS usa la PWA complementaria por LAN HTTPS (sin app en App Store; requiere una pasarela ejecutándose en macOS, Windows o Linux).",
    "osMetaLinux": "v0.14.13 AppImage (.deb y CLI .tar.gz en Releases) · Verifica SHA256SUMS.txt.",
    "osMetaMac": "Comprueba primero el DMG con SHA256SUMS.txt. El DMG no está firmado. La .app incluida solo tiene firma ad-hoc, sin Apple Developer ID ni notarización. La firma no acredita la identidad del desarrollador. Gatekeeper puede bloquear el inicio.",
    "osMetaUnknown": "Elige macOS, Windows, Linux o Android abajo y verifica SHA256SUMS.txt antes de instalar.",
    "osMetaWin": "v0.14.13 instalador sin firmar (.exe y CLI .zip en Releases) · Verifica con Get-FileHash.",
    "pageTitle": "Magpie-Rust · Pasarela local independiente en Rust para CLI de código",
    "phoneBadge": "PWA · HTTPS en LAN",
    "phoneMockCaption": "Interfaz móvil de ejemplo · mock.local",
    "phoneStep1Body": "Ejecuta companion.py en el mismo equipo por HTTPS (:9443) con un certificado en el que confíe este teléfono y la IP privada en su SAN.",
    "phoneStep1Title": "HTTPS de confianza en LAN",
    "phoneStep2Body": "Escanea el QR del terminal en 120 segundos (o pega el enlace HTTPS una vez). No incluye claves de API; crea una sesión HttpOnly de 24 h.",
    "phoneStep2Title": "Enlace o QR de un solo uso",
    "phoneStep3Body": "Solo lectura por defecto. Para pausar o reanudar desde el móvil, inicia la pasarela y companion.py con el mismo --control-dir.",
    "phoneStep3Title": "Controles opcionales",
    "phoneSub": "Mantén la pasarela en 127.0.0.1. Vincula este teléfono en tu red local de confianza con tres requisitos reales.",
    "phoneTitle": "Vincular con tu pasarela instalada",
    "platforms": "Plataformas compatibles",
    "privacy": "Privacidad y límites",
    "ps1Desc": "Actívalo con magpie-rust privacy on. Claves API, claves privadas, tokens, correos y números de tarjeta o ID válidos se sustituyen por marcadores {{API_KEY_xxxx}} y se restauran en JSON, SSE y llamadas a herramientas entre protocolos. Los originales permanecen solo en memoria.",
    "ps1Tag": "ANONIMIZACIÓN EN MEMORIA",
    "ps1Title": "Enmascara secretos antes de salir de tu equipo.",
    "ps2Desc": "Desactivado por defecto (solo 127.0.0.1). Ejecuta share on y emite claves con hash SHA-256 y topes diarios de tokens, mensuales en USD y por modelo. La configuración remota y sincronización WebDAV/S3 permanecen en Magpie original.",
    "ps2Tag": "COMPARTICIÓN LAN + CUOTAS",
    "ps2Title": "Comparte en tu LAN sin entregar las claves reales.",
    "psLead": "Mantén los secretos solo en RAM, comparte una pasarela en tu LAN con cuotas por llamador y consume antes las cuentas próximas a reiniciarse con pace.",
    "psTitle": "Privacidad y compartición LAN",
    "release": "Versiones",
    "required": "obligatoria",
    "retry": "Por defecto solo intenta respaldos en orden ante fallo de conexión, HTTP 429 o cuota agotada (402/422). Los POST 5xx o tiempos de espera requieren --shared-idempotency + Idempotency-Key o --failover-on-5xx. No reintenta tras iniciar el streaming ni ante un HTTP 200 vacío.",
    "scene429": "Respaldo ante 429",
    "scene503": "503 sin reenvío POST",
    "sceneBridge": "Puente entre protocolos",
    "sceneLoop": "Bucle bloqueado",
    "scenePause": "Pausa desde móvil",
    "scope": "Magpie-Rust se centra en enrutamiento local, grupos planos de respaldo, puente de protocolos, presupuestos y pausa en LAN, además de enrutamiento/Hub MCP en Rust puro y host local opcional de plugins Bun (Bun solo bajo demanda). Omite deliberadamente login de plugins, sincronización Library/skills, páginas UI en ejecución, enrutamiento por intención y sincronización en la nube, y coexiste con yetone/magpie.",
    "scopeCanBadge": "MIGRABLE",
    "scopeCanBody": "`import-magpie` importa proveedores compatibles de Anthropic Messages, OpenAI Chat y Responses, grupos de claves, listas de modelos y `quotaGroups` (usa `--no-logins` para omitir tokens OAuth).",
    "scopeCanTitle": "Importa proveedores y claves compatibles",
    "scopeKeepBadge": "MANTENER / COEXISTIR",
    "scopeKeepBody": "Conserva o ejecuta junto a Magpie-Rust el `yetone/magpie` original para OAuth/inicio de sesión y actualizaciones automáticas de plugins, sincronización Library de plugins de cliente o skills compartidas, páginas UI y adaptadores personalizados, login de Copilot, enrutamiento `smart`/anidado/por intención y sincronización WebDAV/S3.",
    "scopeKeepTitle": "Login de plugins, Library, Copilot y sincronización",
    "scopeManualBadge": "MANUAL / PARCIAL",
    "scopeManualBody": "Reconstruye grupos planos (`order` → `failover`, `rotate` → `round-robin`; revisa `usage`/`pace`). Admite OAuth de Codex/Claude/Gemini, `mcp-client` para 6 clientes y MCP stdio/Hub, además de herramientas Bun locales, proveedor Chat y middleware Chat en loopback opcionales (Bun solo bajo demanda).",
    "scopeManualTitle": "Grupos, OAuth, MCP y plugins locales Bun",
    "seeDesktopSteps": "Ver pasos de escritorio",
    "skip": "Ir al contenido",
    "source": "Compilar con Rust estable y Cargo",
    "stKeep": "Conservar Magpie",
    "stManual": "Manual / Parcial",
    "stMigratable": "Migrable",
    "starBannerBody": "Magpie-Rust tiene licencia MIT y es un proyecto independiente, sin afiliación ni respaldo de yetone/magpie. Consulta PR abiertas, reporta incidencias o contribuye.",
    "starBannerTitle": "Revisa el código o abre una incidencia",
    "starCta": "Star",
    "starHero": "Dar Star en GitHub",
    "startTitle": "En marcha en un minuto",
    "stream": "JSON y SSE conservan el orden de bytes. Un cierre tool_calls sin deltas o una desconexión del proveedor termina el flujo con error. Los flujos iniciados no se reintentan.",
    "tabDashboard": "Panel",
    "tabDesktop": "Escritorio · Instalar",
    "tabPhone": "Móvil · Vincular",
    "tabSetup": "Conectar clientes",
    "tests": "Una vez instaladas las dependencias, las pruebas locales reproducen solicitudes reales sin modelo ni conexión a internet.",
    "themeToggle": "Cambiar modo oscuro",
    "troubleCertBody": "El teléfono debe confiar en la CA emisora y el SAN debe incluir la IPv4 privada (RFC 1918). Comprueba que estás en la misma LAN y reintenta.",
    "troubleCertBtn": "HTTPS / Certificado bloqueado",
    "troubleCertHead": "Certificado no confiable o IP de LAN distinta",
    "troubleControlBody": "Los botones se ocultan salvo que ambos procesos compartan --control-dir. Ante 503 sin confirmar, detén companion.py, restablece magpie-rust.gate a \"active 0\" y reinicia.",
    "troubleControlBtn": "Sin pausa / No confirmado",
    "troubleControlHead": "Modo solo lectura o archivo de control sin confirmar",
    "troubleExpiredBody": "Cada fragmento QR sirve una vez durante 120 segundos. Reinicia companion.py en el ordenador para generar uno nuevo y no lo abras antes en otro navegador.",
    "troubleExpiredBtn": "QR caducado / Volver a vincular",
    "troubleExpiredHead": "El enlace de un solo uso caducó o ya se usó",
    "troubleTitle": "¿Falló la vinculación o el control? Elige lo que ves:",
    "tryDemoCta": "Probar demo simulada",
    "unofficialBadge": "INDEPENDIENTE · NO OFICIAL",
    "unofficialNotice": "Sin afiliación ni respaldo de",
    "usage": "Los límites cuentan solicitudes y bytes del cuerpo. Los bytes de salida y los tokens declarados solo sirven para estadísticas. Las estimaciones no indican importes facturados ni ahorros.",
    "v011ChDesktop": "Desktop macOS",
    "v011ChScript": "Script CLI",
    "v011ChWin": "Windows ZIP",
    "v011HybridDesc": "Coloca proveedores OAuth compatibles delante de claves API en un grupo. Ante 429, cuota agotada o fallo de refresco, el tráfico puede pasar a tu clave API de respaldo con x-magpie-provider (un respaldo de pago puede generar cargos).",
    "v011HybridTag": "FAILOVER HÍBRIDO · SUB → API",
    "v011HybridTitle": "Usa primero la cuota de suscripción y pasa a clave API ante 429.",
    "v011Lead": "Importa credenciales locales de Codex, Claude o Gemini en Rust, colócalas antes de claves API en un grupo y consulta el comando exacto de actualización de tu canal.",
    "v011MetaExpired": "Respaldo API activo · magpie-rust auth import gemini",
    "v011MetaExpiring": "Renovación proactiva en vuelo único",
    "v011MetaValid": "expira en 2h · Renovación auto lista",
    "v011OAuthDesc": "Importa credenciales CLI en ~/.config/magpie-rust/magpie.json (permisos 0600 en Unix). Tokens, correos e IDs de cuenta se omiten de stdout, stderr, logs, --json y /api/status. Conserva Magpie original para Copilot o acceso por plugins.",
    "v011OAuthTag": "CREDENCIALES OAUTH COMPATIBLES · ESTADO REDACTADO",
    "v011OAuthTitle": "Renovación preventiva y refresco 401 serializado para Codex, Claude y Gemini.",
    "v011StateExpired": "Expirado",
    "v011StateExpiring": "Por expirar",
    "v011StateValid": "Válido",
    "v011Title": "Importación OAuth compatible, respaldo híbrido y actualización por canal",
    "v011UpgradeDesc": "Comprueba versiones estables cada 24 h sin telemetría, sin instalación silenciosa y conservando ~/.config/magpie-rust. Tras actualizar, ejecuta magpie-rust down && magpie-rust up si sigue activo un demonio anterior.",
    "v011UpgradeNote": "Ejecuta magpie-rust update cuando quieras ver tu canal detectado; desactiva avisos con MAGPIE_RUST_NO_UPDATE_CHECK=1.",
    "v011UpgradeTag": "ACTUALIZACIÓN POR CANAL · NO SILENCIOSA",
    "v011UpgradeTitle": "magpie-rust update detecta tu canal e imprime el comando exacto.",
    "verified": "Mediciones locales",
    "verifiedDetail": "Base local:v0.14.2 macOS arm64 local baseline carried forward through v0.14.13: CLI 7.78 MiB (8,154,656 B), idle RSS 5.4 MiB (12.3 MiB loaded), Apple M5 loopback mock JSON p50 +62 µs, SSE p50 +78 µs · historical local DMG measurement 7.79 MiB (8,168,253 B), not a public release artifact; public release DMG size varies by release.",
    "verifyStep1Body": "Al abrir Magpie-Rust Desktop, comprueba que el indicador superior muestre Running on 127.0.0.1:8787. Cerrar la ventana mantiene activa la bandeja.",
    "verifyStep1Title": "Ventana y bandeja",
    "verifyStep2Body": "Ejecuta curl http://127.0.0.1:8787/healthz — 200 ok confirma que la pasarela escucha en local (no contacta al destino).",
    "verifyStep2Title": "Comprueba /healthz",
    "verifyStep3Body": "Verifica el puerto, la latencia TCP, avisos de versión anterior y la conexión de Claude Code, Codex, OpenCode o Gemini CLI.",
    "verifyStep3Title": "Ejecuta magpie-rust doctor",
    "whyLead": "Compara con yetone/magpie v0.1.7847 antes de cambiar. Magpie-Rust ahora incluye enrutamiento MCP en Rust puro y plugins locales Bun opcionales, coexistiendo con el yetone/magpie original para inicio de sesión de plugins, Library, Copilot o enrutamiento por intención.",
    "whyTitle": "¿Qué se puede migrar desde Magpie?",
    "window": "Si se supera el límite del intervalo, se bloquean antes del envío las solicitudes con el mismo método, ruta, consulta, credenciales, tarea y cuerpo (duplicate_request).",
    "windows": "Descarga el ZIP y .sha256 y verifica con Get-FileHash.",
    "wiring": "Desktop y CLI usan los mismos ajustes de endpoint. Cierra los clientes antes. Al conectar se crea .magpie-rust.bak y .magpie-rust.json; al desconectar se restaura el archivo original del cliente o se elimina el archivo nuevo (integra antes tus ediciones manuales). El registro importado permanece en ~/.config/magpie-rust/magpie.json.",
    "wizardTitle": "Configurar Magpie-Rust"
  },
  "de": {
    "agentLead": "Füge diesen Satz in Claude Code, Codex oder OpenCode ein.",
    "agentPrompt": "Installiere magpie-rust von github.com/wnzai/magpie-rust (über brew trust wnzai/tap && brew install wnzai/tap/magpie-rust oder den geprüften Installer), füge meine Anbieter mit magpie-rust provider add hinzu, erstelle eine Failover-Gruppe, binde meinen Agenten mit magpie-rust claude group/<name> an, führe magpie-rust up und magpie-rust doctor aus und zeige dann magpie-rust quota ohne kostenpflichtige Anfrage.",
    "agentTitle": "Lass deinen Agenten installieren",
    "allPlatforms": "Alle Plattformen ↓",
    "androidTestBadge": "Android-APK · Offiziell offline signiert",
    "androidTestLink": "Android-APK herunterladen ↗",
    "androidTestNote": "Offline mit dem offiziellen Release-Schlüssel signiertes APK (kein Store-Listing). Prüfe .sha256 und Zertifikats-Fingerabdruck vor der Installation oder nutze die LAN-PWA.",
    "archControl": "Desktop-Tray / Android Companion (LAN-HTTPS)",
    "archGate": "Pause- / Fortsetzen-Gate (magpie-rust.gate · HTTP 503)",
    "archGateway": "Magpie-Rust (127.0.0.1:8787 · Budgets + Schleifenschutz + OpenAI ↔ Anthropic)",
    "archUpstream": "Primäre / Backup-Upstream-APIs",
    "architecture": "Architektur",
    "artifacts": "Vergleiche unter macOS zuerst den SHA-256-Wert des DMG mit SHA256SUMS.txt derselben Version. Das DMG ist unsigniert. Führe nach dem Einbinden codesign --verify --deep --strict für die enthaltene .app aus. Die App und ihre beiden ausführbaren Dateien tragen nur Ad-hoc-Signaturen. Eine Apple Developer ID-Signatur und eine Notarisierung durch Apple fehlen. Die Signaturen belegen weder die Identität des Entwicklers noch garantieren sie die Freigabe durch Gatekeeper.",
    "b2Desc": "Füge API-Schlüssel oder lokale Modelle hinzu, erstelle flache Gruppen, verbinde unterstützte CLIs, speichere Profile und prüfe Nutzungsprotokolle. Das Protokoll komprimiert ältere Anfragen automatisch und bewahrt eine Sicherungskopie auf.",
    "b2Tag": "CLI-WORKFLOW",
    "b2Title": "Klare Befehle für das lokale Gateway.",
    "b4Desc": "Wiederholte identische Anfragen im Zeitfenster und Tasks über den X-Magpie-Task-Id-Grenzen werden lokal mit HTTP 400 (x-should-retry: false) abgelehnt. Mit dem optionalen LAN-HTTPS-Companion blockiert PAUSE neue Anfragen mit HTTP 503, während laufende abgeschlossen werden.",
    "b4Tag": "LOKALE SCHUTZGRENZEN & LAN-PAUSE",
    "b4Title": "Doppelte Schleifen bei HTTP 400 stoppen. Neuen Verkehr per LAN bei HTTP 503 pausieren.",
    "bridgeDesc": "Routen im gleichen Protokoll bleiben unverändert. /bridge/v1/* übersetzt Messages ↔ Chat und Responses → Messages mit getrennten Zugangsdaten und standardmäßig deaktiviertem 5xx-POST-Replay.",
    "bridgeTitle": "OpenAI ↔ Anthropic-Brücke & 503 ohne Standard-Replay",
    "budget": "Budgets",
    "cAgents": "Agenten → provider/model",
    "cAgentsHint": "klicken zum Wechseln",
    "cBreakerHint": "Drück ihn. Neue Anfragen bekommen lokal HTTP 503, laufende Turns laufen zu Ende.",
    "cBudget": "AUFGABENBUDGET · refactor-42",
    "cLog503Client": "503 zurückgegeben · Ersatz erhielt 0 Anfragen",
    "cLog503Skip": "ambiguous_5xx_post · kostenpflichtiger POST nicht wiederholt",
    "cLogBind": "zugewiesen an {route}",
    "cLogBridged": "übersetzt {from} → {to}",
    "cLogBudget": "task_requests_exceeded · lokal blockiert",
    "cLogDup": "duplicate_request · Schleife lokal blockiert",
    "cLogFailover": "Failover → {to}",
    "cLogLimited": "Rate-Limit · nächstes Konto wird versucht",
    "cLogPauseOn": "Handy-Not-Aus aktiv · laufende Turns werden beendet",
    "cLogPaused": "pausiert · lokal blockiert, Upstream nicht aufgerufen",
    "cLogProfile": "Profil {profile} aktiv · alle Agenten neu zugewiesen",
    "cLogReset": "Simulation zurückgesetzt",
    "cLogResume": "fortgesetzt · leitet wieder weiter",
    "cLogRouted": "geroutet an {route}",
    "cLoop": "Schleife simulieren ×4",
    "cPause": "Handy-Not-Aus: pausieren",
    "cPaused": "❚❚ Pausiert",
    "cPoolStat": "503-POST-Replay",
    "cQuota": "Kontingent · Tokens",
    "cReset": "Zurücksetzen",
    "cResume": "Fortsetzen",
    "cRunning": "● Läuft",
    "cSend": "Anfrage senden",
    "cSim429": "429 simulieren",
    "cSim503": "503 simulieren",
    "caps": "Begrenzt Bytes pro Anfrage sowie Gesamtanfragen/-bytes pro X-Magpie-Task-Id.",
    "chg0127Body": "Bereinigt verwaiste `live-gateways/`-Einträge und veraltete Lease-Dateien nach `SIGKILL` in `up`, `down`, `status`, `doctor` und `quota` unter Unix und Windows; erkennt `~/.config/opencode/opencode.jsonc` automatisch ohne `OPENCODE_CONFIG` (bytegenaue Wiederherstellung bei `disconnect`) und behebt das APK-`SHA256SUMS.txt`-Upload-Race; härtet OAuth-Singleflight-Refresh, Hybrid-Failover und die Sichtbarkeit des Abo-Refresh-Status.",
    "chg0127Title": "Vorheriger Patch · v0.14.9",
    "chg0130Body": "v0.14.13 korrigiert die begrenzte Codex-Responses-Dekodierung, bewahrt Antigravity-Tool-Ergebnisse, ergänzt eine optionale Kontingentanzeige und behebt WebSocket-Probes, Provider-Registry-Routing und Dashboard-Probleme.",
    "chg0130Title": "Was in v0.14.13 neu ist",
    "cliKeyOnly": "nicht gesetzt (nur CLI/Umgebung)",
    "cmpColDecision": "Migrationsentscheidung (vs. yetone/magpie v0.1.7847)",
    "cmpColStatus": "Umfang",
    "cmpColWorkflow": "Funktion",
    "cmpRefLink": "Upstream-Referenz (v0.1.7847)",
    "cmpTableLabel": "Vergleichstabelle",
    "cmpScrollHint": "Horizontal wischen, um Spalten zu vergleichen",
    "cmpTestLink": "Migrations-Tests",
    "companion": "Optionaler LAN-HTTPS-Companion zur Statusanzeige und Steuerung des lokalen Pause-Gates vom Smartphone. Der Offline-Modus behält nur die Oberfläche.",
    "contribBody": "Prüfe veröffentlichte Änderungen, melde Fehler oder Kompatibilitätslücken, sieh dir offene Pull Requests an und lies vor Patches den Beitragsleitfaden.",
    "contribTag": "COMMUNITY · PR & ISSUES",
    "contribTitle": "Issues, PRs und Mitwirken",
    "copied": "Kopiert",
    "copiedLink": "✓ Link kopiert",
    "copyInstall": "Kopieren",
    "copyPrompt": "Prompt kopieren",
    "copyReleaseLink": "Desktop-Link kopieren",
    "custom": "Eigener Codex-Anbieter",
    "default": "Standardwert",
    "demoBadge": "IM BROWSER SIMULIERT · NUR TESTDATEN · KEINE LOKALE VERBINDUNG",
    "demoTag": "SIMULIERT",
    "desktopMockCaption": "Desktop-Dashboard-Beispiel · lokale Testdaten",
    "desktopStartSub": "Lade Magpie-Rust Desktop v0.14.13 oder nutze Homebrew / CLI. Prüfe das Gateway lokal vor dem Verbinden.",
    "desktopStartTitle": "Für dein System laden und Betrieb prüfen",
    "desktopText": "Die Tauri-2-App startet und stoppt dieselbe magpie-rust-Binärdatei, schreibt Konfiguration wie magpie-rust init, kopiert Client-Befehle und passt Budgets sowie Zeitfenster an. Die Übersicht fragt jede Sekunde GET /api/status für Budgets, Erreichbarkeit, p50/p99-Latenz und blockierte Anfragen samt Grund ab. Der Offline-first-Tab Erweiterungen zeigt MCP-Backends und lokale Plugin-Vertrauenszustände mit Inline-Bestätigung zum Umschalten und expliziter Nur-Lese-Verbindungsprüfung. Folgt dem Systemdesign und bietet acht Sprachen.",
    "disabled": "2,000 (0 deaktiviert)",
    "dlAndroid": "LAN-Companion · signierte .apk",
    "dlTitle": "v0.14.13 herunterladen",
    "dockerText": "Compose bindet nur an die Loopback-Adresse des Hosts (127.0.0.1:8787). Wähle ein vom Container erreichbares Ziel. Richte vor externem Zugriff Authentifizierung und TLS ein.",
    "duplicates": "Duplikaterkennung",
    "encoding": "Die Nutzungsanalyse liest bis zu 1 MiB unkomprimiertes JSON. SSE-Ereignisse dürfen höchstens 1 MiB groß sein. Komprimiertes SSE führt zu unsupported_sse_encoding.",
    "env": "Umgebungsvariable",
    "exCase429": "Bei 429 antwortet Ersatz `p2/m2` mit `200` und `x-magpie-provider: p2`. Im Echtbetrieb kann ein kostenpflichtiger Ersatz Kosten verursachen.",
    "exCase503": "Bei 503 erhält der Client `503` (mit `x-magpie-failover-skipped`) und Ersatz `p2/m2` erhält 0 Anfragen. 5xx-POST-Wiederholung bleibt aus, sofern nicht `--shared-idempotency` + `Idempotency-Key` oder `--failover-on-5xx` gesetzt wird.",
    "exLead": "Sieh, wie das echte Gateway 429 und 503 gegen lokale Testserver behandelt und welche Dateien ein Einzelclient-Test schreibt und wiederherstellt.",
    "exMockDesc": "Im Integrationstest unten geht `POST /v1/messages` mit Modell `group/safe-g` zuerst an `p1/m1` gegen lokale Testserver (keine echten Kosten):",
    "exMockTag": "ECHTES GATEWAY · LOKALE TESTSERVER",
    "exMockTitle": "429 nutzt Ersatz. 503 wiederholt kostenpflichtige POSTs standardmäßig nicht.",
    "exRevDesc": "Schließe Claude Code zuerst. Prüfe mit `--dry-run --no-logins` alle Warnungen. Ohne `--no-logins` kann `import-magpie` auch unterstützte Anmeldungen aus `logins.json` kopieren.",
    "exRevRevert": "**Umkehrbarer Umfang:** `magpie-rust disconnect claude` stellt nur die Konfiguration dieses Clients wieder her (`.magpie-rust.bak` oder entfernt neu erzeugte Dateien; spätere manuelle Änderungen vorher abgleichen). Führe `magpie-rust down` nur optional aus, wenn du das Gateway selbst für diesen Test gestartet hast und kein anderer Client es nutzt. Deine bestehende `~/.config/magpie-rust/magpie.json` bleibt unverändert; entferne bei Bedarf nur die neu hinzugefügten Einträge dieses Tests.",
    "exRevTag": "EINEN CLIENT TESTEN · UMKEHRBARER UMFANG",
    "exRevTitle": "Erst Vorschau prüfen, einen Client verbinden und Rückbauumfang kennen.",
    "exSimBoundary": "Die Browser-Konsole oben und das Desktop-GIF unten sind Simulationen mit Testdaten und senden keine echten Anfragen.",
    "exTitle": "429-Fallback, 503-POST-Schutz & umkehrbarer Test",
    "extBoundMoreSummary": "Weitere technische Grenzen (OpenWork-Bereich, SSE-Limits, außerhalb des Umfangs)",
    "extBoundTag": "KONFLIKTE · BESTÄTIGUNG · KOEXISTENZ",
    "extBoundTitle": "Wichtige Grenzen vor dem Verbinden",
    "extCopyConnect": "Verbinden kopieren",
    "extCopyDisable": "Deaktivieren kopieren",
    "extCopyDisconnect": "Trennen kopieren",
    "extCopyEnable": "Aktivieren kopieren",
    "extCopyInspect": "Prüfung kopieren",
    "extCopyPreview": "Vorschau kopieren",
    "extCopyRollback": "Rollback kopieren",
    "extCopyTrust": "Freigabe kopieren",
    "extCopyUpdate": "Update kopieren",
    "extLead": "Kurze, getrennte Schrittvorlagen mit ersetzbaren Pfaden. Diese statische Seite greift nie auf deinen Rechner zu, lädt keine externen Laufzeiten und führt nichts automatisch aus — prüfe und ersetze Pfade Schritt für Schritt im Terminal.",
    "extMcpDesc": "Wähle unten einen Client. `--home /abs/path/demo` isoliert nur Magpie-Rusts eigene `mcp.json`; `--project` zielt auf einen Workspace ohne globale Client-Dateien (`--global` nur explizit) und setzt nie Tool-Auto-Freigaben.",
    "extMcpDisconnectTitle": "Trennen (entfernt nur \"magpie-rust\", erhält andere Server & Kommentare)",
    "extMcpMoreSummary": "Status prüfen / Katalog testen & Trennen (einzelne Aktionen)",
    "extMcpRegisterTitle": "1. Backend in der mcp.json von Magpie-Rust eintragen",
    "extCopyRegister": "Eintrag kopieren",
    "extMcpStep1": "2. Änderungen ohne Schreiben anzeigen",
    "extMcpStatusTitle": "Client-Konfiguration prüfen",
    "extCopyStatus": "Status kopieren",
    "extMcpCheckTitle": "local starten und Tools auflisten, ohne sie aufzurufen",
    "extCopyCheck": "Abfrage kopieren",
    "extMcpStep2": "3. Nach Prüfung separat verbinden",
    "extMcpTag": "MCP-CLIENT-ANBINDUNG · REINES RUST (KEIN BUN NÖTIG)",
    "extMcpTitle": "Client wählen: erst Vorschau, dann separat verbinden",
    "extNoteClaude": "**Freigabe & Bereich:** Projekt-`.mcp.json` bleibt in Claude Code auf `Pending approval` (`enableAllProjectMcpServers` wird nie gesetzt). Getrennt von `~/.claude/settings.json`.",
    "extNoteCodex": "**Freigabe & Bereich:** Projekt-`.codex/config.toml` lädt erst, nachdem du das Projekt in Codex als vertrauenswürdig markiert hast (`approval_policy` und `sandbox_mode` nie gesetzt). Erhält `#`-Kommentare in `args`.",
    "extNoteCursor": "**Freigabe & Bereich:** Behält Cursors Bestätigung pro Tool bei. `disconnect` belässt `\"mcpServers\": {}` in bestehenden oder bearbeiteten Dateien.",
    "extNoteGemini": "**Freigabe & Bereich:** `trust` wird weggelassen, damit Gemini CLI pro Tool fragt; der Alias `magpie-rust` vermeidet `_`. Bei aktiver `.magpie-rust.json`-Proxy-Markierung in `~/.gemini/settings.json` bitte `--project` nutzen.",
    "extNoteOpencode": "**Konflikt & Freigabe:** Nutzt OpenCode v2 verschachteltes `mcp.servers[\"magpie-rust\"]` ohne `permission: \"allow\"`. Teilt `<DIR>/opencode.jsonc` mit OpenWork (flaches `mcp.<name>`) — nicht im selben Verzeichnis mischen (`all --project` blockiert den Konflikt).",
    "extNoteOpenwork": "**OpenWork-Bereich, Konflikt & Bestätigung:** OpenWork verlangt `--project <WORKSPACE>` als Client-Ziel (`--home` allein oder `--global` nicht unterstützt; `--home /abs/path/demo` vor `mcp-client` isoliert nur Magpie-Rusts `mcp.json`). Lehnt UTF-8-BOM ab, ändert `runtime.sqlite` nie und kollidiert auf `opencode.jsonc` mit OpenCode v2 `mcp.servers`. Danach **Reload engine** auslösen und jedes Tool einzeln bestätigen.",
    "extPlugDesc": "Kern-Gateway und MCP-Routing brauchen **kein Bun**. Installiere Bun nur separat für lokale JS/TS-Plugins (läuft mit OS-Benutzerrechten, keine Sandbox). Jeden Schritt getrennt ausführen — nie `inspect` blind an `trust` durchreichen.",
    "extPlugDisableTitle": "Plugin deaktivieren (Quellverzeichnis bleibt erhalten)",
    "extPlugMoreSummary": "Version wechseln, zurückrollen oder deaktivieren (einzelne Aktionen)",
    "extPlugNote": "`update` und `rollback` zeigen zuerst einen Prüfdigest (`--json`) und erfordern danach manuelles `--accept REVIEW` plus erneutes `enable` (alte Sitzungen werden ungültig). `disable`/`uninstall` stoppen Aufrufe ohne Quelldateien zu löschen; npm-Archive vorab mit `plugin host unpack` per SHA-512 prüfen.",
    "extPlugRollbackTitle": "Einstufigen Rollback vorab prüfen (nur lesen)",
    "extPlugStep1": "1. Quellcode prüfen (nur lesen; führt kein JS aus)",
    "extPlugStep2": "2. Nach Prüfung von Code & Digest manuell freigeben (bleibt deaktiviert)",
    "extPlugStep3": "3. Aktivieren & für den gewählten MCP-Client registrieren",
    "extPlugTag": "LOKALE BUN-PLUGINS · BUN NUR BEI BEDARF",
    "extPlugTitle": "Prüfen, per SHA-256 manuell freigeben, dann aktivieren",
    "extPlugUpdateTitle": "Versionswechsel vorab prüfen (nur lesen)",
    "extRuleBun": "**Bun bei Bedarf & SSE-Hooks:** Reines Rust deckt Gateway, `mcp serve`, optionalen `mcp hub`, `--on-demand`, `mcp-client` und native `block-patterns` ab. Lokales Bun ergänzt geprüfte MCP-Tools, Loopback-Chat-Provider (`plugin host serve`), Offline-`check-middleware` und Einzelmodell-Loopback-`POST /v1/chat/completions`-Middleware (standardmäßig aus: gepuffertes Text-JSON `request`/`response`/`both` oder ein separater SSE-`event`-Hook nur für Text-Deltas in `choices[].delta.content`).",
    "extRuleCoexist": "**Koexistenz mit Original-Magpie:** Betreibe `yetone/magpie` weiter auf eigenem Loopback-Port (z. B. `127.0.0.1:3425`) für Plugin-Login, Library oder nicht abgedeckte Hooks und brücke ausgewählte Chat/SSE-Modelle per `plugin add`. `--home` trennt Magpie-Rusts Registry; bei aktiver `.magpie-rust.json`-Proxy-Markierung verweigert `mcp-client` globale Dateiänderungen.",
    "extRuleConfirm": "**Bestätigung pro Tool & MCP Hub SSE:** `mcp-client` schreibt nie `trust: true`, `permission: \"allow\"`, `approval_policy` oder `enableAllProjectMcpServers`. `--on-demand` `find_tools` führt kein Tool aus; `mcp hub --on-demand` sendet `notifications/tools/list_changed` per GET-SSE (1 Stream/Sitzung, kein Event-Replay, kein Fortschritts-Forwarding, keine Ressourcen-Abos, kein MCP-OAuth).",
    "extRuleConflict": "**Konflikt OpenWork vs. OpenCode & Bestätigung:** Beide nutzen `opencode.jsonc`, aber OpenWork nutzt flaches `mcp.<name>` (kein UTF-8-BOM) und OpenCode v2 verschachteltes `mcp.servers.<name>`. `mcp-client` lehnt Mischung ab (`all --project` stoppt Kollisionen) und schreibt nie Auto-Freigaben — jeder Tool-Aufruf bleibt pro Tool zu bestätigen.",
    "extRuleOpenworkScope": "**OpenWork --project vs. Magpie-Rust --home:** OpenWork verlangt immer `--project <WORKSPACE>` als Client-Ziel (`--home` allein oder `--global` nicht unterstützt); `--home /abs/path/demo` vor `mcp-client` isoliert nur Magpie-Rusts eigene `mcp.json`. Ändert `runtime.sqlite` nie; nach dem Verbinden **Reload engine** auslösen.",
    "extRuleSseLimit": "**Gateway-SSE-Hook- & Plugin-Grenzen:** `--middleware-hook event` kann keine Events filtern/verwerfen, Choice-Index/Finish-Reason/Tool-Args ändern, Nicht-Text oder andere Protokolle verarbeiten oder mit `request` kombiniert werden. Außerhalb: Auto-Downloads, Plugin-OAuth, Library-/Skill-Sync, Laufzeit-UI-Seiten, eigene Agent-Adapter, Multirouten-/Konto-/Nutzungs-JS-Hooks und Cloud-Sync.",
    "extTargetClaude": "Client-Ziel: <DIR>/.mcp.json (--project) · oder <HOME>/.claude.json (--home / --global)",
    "extTargetCodex": "Client-Ziel: <DIR>/.codex/config.toml (--project) · oder <HOME>/.codex/config.toml (--home / --global)",
    "extTargetCursor": "Client-Ziel: <DIR>/.cursor/mcp.json (--project) · oder <HOME>/.cursor/mcp.json (--home / --global)",
    "extTargetGemini": "Client-Ziel: <DIR>/.gemini/settings.json (--project) · oder <HOME>/.gemini/settings.json (--home / --global)",
    "extTargetOpencode": "Client-Ziel: <DIR>/opencode.jsonc (v2 mcp.servers) · oder <HOME>/.config/opencode/opencode.jsonc",
    "extTargetOpenwork": "Client-Ziel: <WORKSPACE>/opencode.jsonc (--project Pflicht; flaches mcp.<name>, UTF-8 ohne BOM)",
    "extTitle": "Schnellstart für lokale Plugins & MCP",
    "features": "Funktionen",
    "flag": "Option",
    "focus": "Warum weniger Funktionen als bei Magpie?",
    "footer": "Unabhängiges Open-Source-Projekt; nicht mit yetone/magpie verbunden. Keine externen Fonts oder Tracker.",
    "guide": "Bereitstellung",
    "headline": "Wechselt bei HTTP 429 auf Ersatz, wiederholt 503-POSTs standardmäßig nicht und ergänzt reines Rust-MCP-Routing sowie optionale lokale Bun-Plugins. Zuerst plugin host login und danach plugin host serve --oauth ausführen, um die gespeicherte Sitzung zu lesen; Library-Sync und Absichtsrouting bleiben separate Kompatibilitätsbereiche.",
    "health": "GET /healthz meldet 200 ok, wenn das Gateway läuft. Zielserver und Zugangsdaten werden nicht geprüft.",
    "heroValue": "Ein lokales Rust-Gateway für Claude Code, Codex, OpenCode und Gemini CLI – vereint API-Schlüssel, lokale Modelle und unterstützte OAuth-Konten. Bearbeite einen einzelnen Anbieter in der Desktop-App oder mit provider update.",
    "install": "Installation",
    "installer": "Via Homebrew (brew trust wnzai/tap && brew install wnzai/tap/magpie-rust) oder Skript (prüft v0.14.13 .sha256 nach ~/.local/bin).",
    "intro": "Magpie-Rust ist ein unabhängiges lokales Rust-Gateway (nicht verbunden mit yetone/magpie) für Claude Code, Codex, OpenCode und Gemini CLI mit API-Schlüsseln, lokalen Modellen oder unterstützten OAuth-Anmeldungen – mit 429-Fallback und standardmäßig deaktivierter 503-POST-Wiederholung.",
    "keys": "Nur vertrauenswürdige Ziele eintragen. Jeder angefragte Server erhält den ursprünglichen Inhalt und Authorization oder x-api-key. Keine Telemetrie.",
    "language": "Sprache",
    "limits": "Beim Neustart wird der Speicher geleert. Maximal 4096 Aufgaben und 4096 aktive Hashwerte. Keine integrierte Authentifizierung oder Lastverteilung.",
    "linkChangelog": "Vollständiges CHANGELOG",
    "linkContribute": "Mitwirken",
    "linkDiscussions": "Diskussionen",
    "linkIssues": "Offene Issues",
    "linkPrs": "Offene PRs",
    "linkReleaseNotes": "v0.14.13 Hinweise",
    "linkReleaseNotesPrev": "v0.14.9 Hinweise",
    "linkReportBug": "Fehler melden",
    "linkRequestFeat": "Funktion vorschlagen",
    "logs": "Die JSON-Protokolle auf stderr (request, response_usage) enthalten weder Abfrageparameter, Inhalte, Prompts oder Modelltext noch Zugangsdaten oder ursprüngliche Aufgaben-IDs.",
    "mRowClientPlugins": "Client-Plugins",
    "mRowClientPluginsDesc": "Kein Library-Sync für Claude-Plugins oder Pi-Pakete und keine automatischen Plugin-Downloads. Client-Erweiterungen separat verwalten oder mit Original-Magpie koexistieren.",
    "mRowClients": "Clientkonfiguration",
    "mRowClientsDesc": "Gateway-Proxy-Adapter decken Claude Code, Codex, OpenCode und Gemini CLI ab; mcp-client bindet zusätzlich OpenWork und Cursor an (6 Clients insgesamt, standardmäßig isoliert). Für Pi und weitere Adapter bleibt Original-Magpie.",
    "mRowExt": "Plugin-Tools & Erweiterungen",
    "mRowExtDesc": "Optionaler lokaler Bun-Plugin-Host (`plugin host inspect`/`trust`/`enable`/`mcp` sowie `update`/`rollback`) stellt geprüfte JS/TS-Tools über MCP stdio bereit (Bun nur bei Bedarf; läuft mit OS-Benutzerrechten, keine Sandbox). Für Laufzeit-UI-Seiten, eigene Agent-Adapter, geteilte JS-Sitzungen oder Hintergrunddienste bleibt Original-Magpie.",
    "mRowGroups": "Gruppenrouting",
    "mRowGroupsDesc": "Flache Gruppen manuell neu erstellen: `order` wird `failover`, `rotate` wird `round-robin`; `usage` und `pace` prüfen. Kein `smart`, keine verschachtelten Gruppen und keine Absichtserkennung.",
    "mRowKeys": "API-Schlüssel & Modelle",
    "mRowKeysDesc": "Importiere unterstützte Anthropic-Messages-, OpenAI-Chat- und Responses-Anbieter, Schlüsselgruppen, Modelllisten und `quotaGroups` mit `import-magpie`. Übersprungene Einträge prüfen. Bearbeite einen einzelnen Anbieter in der Desktop-App oder mit `provider update`.",
    "mRowMcp": "MCP & Bibliothek",
    "mRowMcpDesc": "Integrierter reiner Rust-MCP-stdio-Router (`mcp serve`), optionaler authentifizierter Loopback-MCP Hub (`mcp hub`, `--share-stateless` explizit), `--on-demand`-Erkennung, aktives `mcp doctor --probe` & `mcp pin`, 6-Client-`mcp-client` und Desktop-Erweiterungen-Tab (kein Bun nötig). Für Library/geteilte Skills, MCP-OAuth, Event-Replay oder Ressourcen-Abos bleibt Original-Magpie.",
    "mRowMiddleware": "Gateway-Middleware",
    "mRowMiddlewareDesc": "Native `block-patterns` (`guard on rules.json`) laufen in reinem Rust ohne Bun. Optionale lokale Bun-Middleware bietet Offline-`plugin host check-middleware` (`onRequest`/`onProvider`/`onEvent`/`onResponse`) und explizite Einzelmodell-Loopback-Chat-Hooks (standardmäßig aus: gepuffertes Text-JSON `request`/`response`/`both` oder ein separater SSE-`event`-Hook nur für Text-Deltas in `choices[].delta.content` — kein Filtern/Verwerfen von Events und keine Kombination mit `request`). Für Multiprotokoll-/Multirouten- oder Konto-/Nutzungs-JS-Hooks bleibt Original-Magpie.",
    "mRowOAuth": "OAuth & Anmeldungen",
    "mRowOAuthDesc": "Importiere Codex-, Claude- oder Gemini-Zugangsdaten (`auth import` oder `import-magpie`; `--no-logins` überspringt sie). Modell und Protokoll prüfen. Behalte Original-Magpie für Copilot und Plugin-Anmeldungen.",
    "mRowProvPlugins": "Anbieter-Plugins",
    "mRowProvPluginsDesc": "Optionaler lokaler Bun-Provider-Host (`plugin host serve`, Bun nur bei Bedarf) bedient explizit geprüfte und per SHA-256 freigegebene OpenAI-kompatible Chat Completions- und SSE-Plugins. Für Plugin-OAuth/Login, Token-Refresh, pi-Pakete oder Nicht-Chat-SDKs mit Original-Magpie (`plugin add`-Loopback-Brücke) koexistieren.",
    "mRowShare": "Freigabe & Synchronisierung",
    "mRowShareDesc": "LAN-Schlüssel unterstützen tägliche Token- und monatliche USD-Limits. Behalte Original-Magpie für Fernkonfiguration sowie WebDAV- oder S3-Sync.",
    "mock": "Simulierte Aufnahme gegen lokalen Testserver",
    "navChanges": "Änderungen",
    "navCompare": "Migration",
    "navDemo": "Demo",
    "navDownload": "Download",
    "navExample": "429 & 503",
    "navExtensions": "Plugins und MCP",
    "noPcBody": "Teste unten direkt die sichere Pause-&-Fortsetzen-Demo oder kopiere den Desktop-Link für macOS, Windows oder Linux.",
    "noPcTitle": "Noch kein Rechner mit Magpie-Rust eingerichtet?",
    "oauthMockCaption": "Redaktierte OAuth-Beispielzustände · nur Testdaten",
    "offline": "Offline-Demo",
    "osDetected": "Passend zu deinem System",
    "osDetectedUnknown": "Alle Plattformen",
    "osDownloadAndroid": "Android-Companion-APK laden (v0.14.13)",
    "osDownloadIos": "Per LAN-HTTPS koppeln (PWA)",
    "osDownloadLinux": "Für Linux x64 laden (.AppImage)",
    "osDownloadMac": "Für macOS arm64 laden (.dmg)",
    "osDownloadUnknown": "Plattform wählen (v0.14.13)",
    "osDownloadWin": "Für Windows x64 laden (.msi)",
    "osMetaAndroid": "Signierte Android-LAN-Companion-APK (erfordert ein laufendes Desktop-/CLI-Gateway auf macOS, Windows oder Linux). Vor dem Sideload .sha256 prüfen.",
    "osMetaIos": "iOS nutzt die LAN-HTTPS-Companion-PWA (keine App-Store-App; erfordert ein laufendes Gateway auf macOS, Windows oder Linux).",
    "osMetaLinux": "v0.14.13 AppImage (.deb & CLI .tar.gz in Releases) · SHA256SUMS.txt prüfen.",
    "osMetaMac": "Prüfe zuerst das DMG anhand von SHA256SUMS.txt. Das DMG ist unsigniert. Die enthaltene .app hat nur eine Ad-hoc-Signatur ohne Apple Developer ID oder Notarisierung. Die Signatur belegt die Identität des Entwicklers nicht. Gatekeeper kann den Start blockieren.",
    "osMetaUnknown": "Wähle unten macOS, Windows, Linux oder Android und prüfe SHA256SUMS.txt vor der Installation.",
    "osMetaWin": "v0.14.13 unsignierter Installer (.exe & CLI .zip in Releases) · Mit Get-FileHash prüfen.",
    "pageTitle": "Magpie-Rust · Unabhängiges lokales Rust-Gateway für Coding-CLIs",
    "phoneBadge": "PWA · LAN-HTTPS",
    "phoneMockCaption": "Companion-Beispielansicht · mock.local",
    "phoneStep1Body": "Starte companion.py auf demselben Rechner über HTTPS (:9443) mit einem vom Handy vertrauten Zertifikat samt privater LAN-IP im SAN.",
    "phoneStep1Title": "Vertrauenswürdiges HTTPS im LAN",
    "phoneStep2Body": "Scanne den Terminal-QR innerhalb von 120 Sekunden (oder füge den HTTPS-Link einmal ein). Enthält keinen API-Schlüssel; erstellt eine 24h-HttpOnly-Sitzung.",
    "phoneStep2Title": "Einmal-Link oder QR-Code",
    "phoneStep3Body": "Standardmäßig schreibgeschützt. Zum Pausieren/Fortsetzen müssen Gateway und companion.py dasselbe --control-dir nutzen.",
    "phoneStep3Title": "Optionale Steuerung",
    "phoneSub": "Das Gateway bleibt auf 127.0.0.1. Mit diesen drei realen Voraussetzungen koppelst du das Handy sicher im lokalen Netzwerk.",
    "phoneTitle": "Mit installiertem Gateway koppeln",
    "platforms": "Unterstützte Plattformen",
    "privacy": "Datenschutz und Grenzen",
    "ps1Desc": "Optional mit magpie-rust privacy on aktivieren. API-Schlüssel, private Schlüssel, Tokens, E-Mails und prüfsummenfähige Nummern werden durch {{API_KEY_xxxx}} ersetzt und in JSON, SSE sowie Tool-Calls wiederhergestellt. Originale bleiben nur im RAM.",
    "ps1Tag": "IN-MEMORY-SCHWÄRZUNG",
    "ps1Title": "Sensible Daten maskieren, bevor sie den Rechner verlassen.",
    "ps2Desc": "Standardmäßig aus (nur 127.0.0.1). Mit share on SHA-256-gehashte Aufrufer-Schlüssel mit täglichen Token-, monatlichen USD- und Modelllimits vergeben. Fernkonfiguration und WebDAV/S3-Sync bleiben bei Original-Magpie.",
    "ps2Tag": "LAN-FREIGABE + AUFRUFER-QUOTAS",
    "ps2Title": "Im LAN teilen, ohne Provider-Keys herauszugeben.",
    "psLead": "Geheimnisse bleiben strikt im RAM, ein Gateway lässt sich mit Aufrufer-Limits im LAN teilen und pace nutzt bald zurückgesetzte Kontingente zuerst.",
    "psTitle": "Datenschutz & LAN-Freigabe",
    "release": "Versionen",
    "required": "erforderlich",
    "retry": "Standardmäßig werden Backups nur bei Verbindungsfehler, HTTP 429 oder eindeutigem Kontingentende (402/422) getestet. Mehrdeutige POST-5xx/Timeouts erfordern --shared-idempotency + Idempotency-Key oder --failover-on-5xx. Kein Wiederholen nach Stream-Start oder leerem HTTP 200.",
    "scene429": "429-Fallback",
    "scene503": "503 kein POST-Replay",
    "sceneBridge": "Protokollbrücke",
    "sceneLoop": "Schleife blockiert",
    "scenePause": "Mobil-Pause",
    "scope": "Magpie-Rust konzentriert sich auf lokales Routing, flache Failover-Gruppen, Protokollbrücken, Budgets und LAN-Pause sowie integriertes reines Rust-MCP-Routing/Hub und optionales lokales Bun-Plugin-Hosting (Bun nur bei Bedarf). Bewusst ausgeklammert bleiben Plugin-OAuth/Login, Library/Skill-Sync, Laufzeit-UI-Seiten, Absichtsrouting und Cloud-Sync — es koexistiert sauber mit Original yetone/magpie.",
    "scopeCanBadge": "ÜBERNEHMBAR",
    "scopeCanBody": "`import-magpie` importiert unterstützte Anthropic-Messages-, OpenAI-Chat- und Responses-Anbieter, Schlüsselpools, Modelllisten und `quotaGroups` (mit `--no-logins` ohne OAuth-Tokens).",
    "scopeCanTitle": "Unterstützte Anbieter & Schlüssel importieren",
    "scopeKeepBadge": "BEHALTEN / KOEXISTENZ",
    "scopeKeepBody": "Original `yetone/magpie` behalten oder parallel nutzen für Plugin-OAuth/Login und Auto-Updates, Library-Sync für Client-Plugins oder geteilte Skills, Laufzeit-UI-Seiten und eigene Agent-Adapter, Copilot-Login, `smart`/verschachteltes/Absichtsrouting sowie WebDAV/S3-Sync.",
    "scopeKeepTitle": "Plugin-Login, Library, Copilot & Sync",
    "scopeManualBadge": "MANUELL / TEILWEISE",
    "scopeManualBody": "Flache Gruppen manuell neu anlegen (`order` → `failover`, `rotate` → `round-robin`; `usage`/`pace` prüfen). Unterstützt Codex/Claude/Gemini-OAuth, `mcp-client` für 6 Clients sowie MCP stdio/Hub und optionale lokale Bun-Tool-Plugins, Chat-Provider-Host und Loopback-Chat-Middleware (Bun nur bei Bedarf).",
    "scopeManualTitle": "Gruppen, OAuth, MCP & lokale Bun-Plugins",
    "seeDesktopSteps": "Desktop-Schritte zeigen",
    "skip": "Zum Inhalt",
    "source": "Mit stabilem Rust und Cargo aus dem Quellcode bauen",
    "stKeep": "Magpie behalten",
    "stManual": "Manuell / Teilweise",
    "stMigratable": "Übernehmbar",
    "starBannerBody": "Magpie-Rust steht unter MIT-Lizenz und wird unabhängig entwickelt – keine Verbindung zu yetone/magpie. Offene PRs prüfen, Issues melden oder mitwirken.",
    "starBannerTitle": "Code prüfen oder Issue öffnen",
    "starCta": "Star",
    "starHero": "Star auf GitHub",
    "startTitle": "In einer Minute startklar",
    "stream": "JSON und SSE behalten ihre Bytefolge. Ein tool_calls-Ende ohne Deltas oder ein Verbindungsabbruch beendet den Stream mit Fehler. Begonnene Streams werden nicht wiederholt.",
    "tabDashboard": "Übersicht",
    "tabDesktop": "Desktop · Installieren",
    "tabPhone": "Handy · Koppeln",
    "tabSetup": "Clients verbinden",
    "tests": "Nach Installation der Abhängigkeiten spielen lokale Tests echte Clientanfragen ohne Modell und Internetzugang nach.",
    "themeToggle": "Dunkelmodus umschalten",
    "troubleCertBody": "Das Handy muss der ausstellenden CA vertrauen und die private IPv4 (RFC 1918) muss im Zertifikats-SAN stehen. Prüfe das LAN und versuche es erneut.",
    "troubleCertBtn": "HTTPS / Zertifikat blockiert",
    "troubleCertHead": "Zertifikat nicht vertraut oder LAN-IP stimmt nicht",
    "troubleControlBody": "Steuerbuttons erscheinen nur mit gemeinsamem --control-dir. Bei 503 Unbestätigt stoppe companion.py, setze magpie-rust.gate auf \"active 0\" und starte neu.",
    "troubleControlBtn": "Kein Pause-Button / Unbestätigt",
    "troubleControlHead": "Schreibschutz aktiv oder Gate-Datei unbestätigt",
    "troubleExpiredBody": "Jeder QR-Link gilt einmalig für 120 Sekunden. Starte companion.py auf dem Rechner neu für einen frischen QR und öffne ihn nicht zuerst in einem anderen Browser.",
    "troubleExpiredBtn": "QR abgelaufen / Neu koppeln",
    "troubleExpiredHead": "Einmal-Link abgelaufen oder bereits verwendet",
    "troubleTitle": "Koppeln oder Steuerung fehlgeschlagen? Wähle die Meldung:",
    "tryDemoCta": "Simulierte Demo testen",
    "unofficialBadge": "UNABHÄNGIG · INOFFIZIELL",
    "unofficialNotice": "Keine Verbindung oder Unterstützung durch",
    "usage": "Budgets zählen Anfragen und Bytes des Anfragekörpers. Ausgabebytes und gemeldete Tokens dienen nur der Statistik. Schätzwerte geben weder Kosten noch Einsparungen an.",
    "v011ChDesktop": "Desktop macOS",
    "v011ChScript": "CLI-Skript",
    "v011ChWin": "Windows-ZIP",
    "v011HybridDesc": "Setze unterstützte OAuth-Anbieter vor API-Schlüssel in einer Gruppe. Bei 429, erschöpftem Kontingent oder Refresh-Fehler kann Verkehr mit x-magpie-provider auf den API-Ersatz wechseln (kostenpflichtiger Ersatz kann Kosten verursachen).",
    "v011HybridTag": "HYBRID-FAILOVER · ABO → API",
    "v011HybridTitle": "Erst Abo-Kontingent nutzen, bei 429 auf API-Schlüssel wechseln.",
    "v011Lead": "Importiere lokale Codex-, Claude- oder Gemini-CLI-Zugangsdaten in Rust, kombiniere sie mit API-Schlüssel-Backups und prüfe den Upgrade-Befehl deines Installationskanals.",
    "v011MetaExpired": "API-Fallback aktiv · magpie-rust auth import gemini",
    "v011MetaExpiring": "Proaktiver Single-Flight-Refresh",
    "v011MetaValid": "läuft in 2h ab · Auto-Refresh bereit",
    "v011OAuthDesc": "Importiert CLI-Zugangsdaten in ~/.config/magpie-rust/magpie.json (Unix 0600). Tokens, E-Mails und Konto-IDs erscheinen nicht in stdout, stderr, Logs, --json oder /api/status. Behalte Original-Magpie für Copilot- oder Plugin-Logins.",
    "v011OAuthTag": "UNTERSTÜTZTE OAUTH-DATEN · REDAKTIERT",
    "v011OAuthTitle": "Vorbeugende Erneuerung & serialisierter 401-Refresh für Codex, Claude und Gemini.",
    "v011StateExpired": "Abgelaufen",
    "v011StateExpiring": "Läuft bald ab",
    "v011StateValid": "Gültig",
    "v011Title": "Unterstützter OAuth-Import, Hybrid-Fallback & Kanal-Upgrades",
    "v011UpgradeDesc": "Prüft alle 24 h auf stabile Releases ohne Telemetrie, installiert nicht still und lässt ~/.config/magpie-rust unangetastet. Nach dem Upgrade bei laufendem altem Daemon magpie-rust down && magpie-rust up ausführen.",
    "v011UpgradeNote": "Führe jederzeit magpie-rust update aus, um deinen erkannten Kanal zu prüfen; mit MAGPIE_RUST_NO_UPDATE_CHECK=1 abschaltbar.",
    "v011UpgradeTag": "KANALBEWUSSTE UPGRADES · NICHT SILENT",
    "v011UpgradeTitle": "magpie-rust update erkennt deinen Installationskanal und zeigt den exakten Befehl.",
    "verified": "Lokale Messungen",
    "verifiedDetail": "Lokale Basis:v0.14.2 macOS arm64 local baseline carried forward through v0.14.13: CLI 7.78 MiB (8,154,656 B), idle RSS 5.4 MiB (12.3 MiB loaded), Apple M5 loopback mock JSON p50 +62 µs, SSE p50 +78 µs · historical local DMG measurement 7.79 MiB (8,168,253 B), not a public release artifact; public release DMG size varies by release.",
    "verifyStep1Body": "Prüfe nach dem Start oben auf Running on 127.0.0.1:8787. Schließt du das Fenster, bleibt das Tray-Menü aktiv.",
    "verifyStep1Title": "Desktop-Fenster & Tray",
    "verifyStep2Body": "curl http://127.0.0.1:8787/healthz liefert 200 ok, wenn das lokale Gateway lauscht (ruft keinen Zielserver auf).",
    "verifyStep2Title": "/healthz prüfen",
    "verifyStep3Body": "Prüfe Port-Erreichbarkeit, TCP-Latenz, Hinweise auf ältere Daemons und die Anbindung von Claude Code, Codex, OpenCode oder Gemini CLI.",
    "verifyStep3Title": "magpie-rust doctor ausführen",
    "whyLead": "Vor dem Wechsel mit dem fixierten Stand yetone/magpie v0.1.7847 vergleichen. Magpie-Rust bietet nun reines Rust-MCP-Routing und optionale lokale Bun-Plugins und lässt sich für Plugin-Login, Library-Sync, Copilot oder Absichtsrouting neben yetone/magpie betreiben.",
    "whyTitle": "Was lässt sich von Magpie übernehmen?",
    "window": "Stimmen Methode, Pfad, Abfrage, Zugangsdaten, Aufgabe und Inhalt überein, blockiert Magpie-Rust weitere Anfragen über dem Limit im Zeitfenster vor der Weiterleitung (duplicate_request).",
    "windows": "Lade ZIP und .sha256 herunter und prüfe die Datei mit Get-FileHash.",
    "wiring": "Desktop und CLI nutzen dieselben Endpunkt-Einstellungen. Clients zuerst schließen. Beim Verbinden entstehen .magpie-rust.bak und .magpie-rust.json; beim Trennen wird die gesicherte Client-Datei wiederhergestellt oder eine neue entfernt (spätere manuelle Änderungen vorher abgleichen). Die importierte Registry bleibt in ~/.config/magpie-rust/magpie.json.",
    "wizardTitle": "Magpie-Rust einrichten"
  },
  "fr": {
    "agentLead": "Collez cette phrase dans Claude Code, Codex ou OpenCode.",
    "agentPrompt": "Installe magpie-rust depuis github.com/wnzai/magpie-rust (via brew trust wnzai/tap && brew install wnzai/tap/magpie-rust ou l’installeur vérifié), ajoute mes fournisseurs avec magpie-rust provider add, crée un groupe de bascule, lie mon agent avec magpie-rust claude group/<name>, exécute magpie-rust up et magpie-rust doctor, puis affiche magpie-rust quota sans effectuer de requête payante.",
    "agentTitle": "Laissez votre agent l’installer",
    "allPlatforms": "Toutes plateformes ↓",
    "androidTestBadge": "APK Android · Signature officielle hors ligne",
    "androidTestLink": "Télécharger l’APK Android ↗",
    "androidTestNote": "APK signé hors ligne avec la clé officielle (hors boutique). Vérifiez son .sha256 et l’empreinte du certificat avant installation, ou utilisez la PWA LAN.",
    "archControl": "Zone de notification / Android Companion (HTTPS LAN)",
    "archGate": "Porte Pause / Reprendre (magpie-rust.gate · HTTP 503)",
    "archGateway": "Magpie-Rust (127.0.0.1:8787 · Quotas + Anti-boucles + OpenAI ↔ Anthropic)",
    "archUpstream": "APIs cible principale et de secours",
    "architecture": "Architecture",
    "artifacts": "Sur macOS, comparez d’abord le SHA-256 du DMG à celui de SHA256SUMS.txt pour la même version. Le DMG est non signé. Après montage, exécutez codesign --verify --deep --strict sur la .app qu’il contient. L’app et ses deux exécutables ont uniquement des signatures ad-hoc, sans signature Apple Developer ID ni notarisation par Apple. Ces signatures ne prouvent pas l’identité du développeur et ne garantissent pas l’autorisation de Gatekeeper.",
    "b2Desc": "Ajoutez des clés API ou modèles locaux, créez des groupes plats, liez les CLI compatibles, enregistrez des profils et consultez les journaux d’usage. Le registre compresse automatiquement les anciennes requêtes et conserve une copie de sauvegarde.",
    "b2Tag": "FLUX CLI",
    "b2Title": "Commandes ciblées pour la passerelle locale.",
    "b4Desc": "Les requêtes identiques répétées et les tâches dépassant les plafonds X-Magpie-Task-Id sont rejetées localement en HTTP 400 (x-should-retry: false). Avec le compagnon LAN HTTPS optionnel, PAUSE renvoie HTTP 503 aux nouvelles requêtes tout en laissant les tours en cours se terminer.",
    "b4Tag": "GARDE-FOUS LOCAUX ET PAUSE LAN",
    "b4Title": "Bloque les boucles répétées en HTTP 400. Met en pause le nouveau trafic LAN en HTTP 503.",
    "bridgeDesc": "Les routes de même protocole passent telles quelles. /bridge/v1/* traduit Messages ↔ Chat et Responses → Messages avec isolation des identifiants et sans renvoi automatique des POST 5xx par défaut.",
    "bridgeTitle": "Pont OpenAI ↔ Anthropic et 503 sans renvoi par défaut",
    "budget": "Quotas",
    "cAgents": "Agents → provider/model",
    "cAgentsHint": "cliquer pour changer",
    "cBreakerHint": "Appuyez. Les nouvelles requêtes reçoivent HTTP 503 en local ; les tours en cours se terminent.",
    "cBudget": "QUOTA DE TÂCHE · refactor-42",
    "cLog503Client": "503 renvoyé · le secours a reçu 0 requête",
    "cLog503Skip": "ambiguous_5xx_post · POST payant non renvoyé",
    "cLogBind": "attribué à {route}",
    "cLogBridged": "traduite {from} → {to}",
    "cLogBudget": "task_requests_exceeded · bloquée localement",
    "cLogDup": "duplicate_request · boucle bloquée localement",
    "cLogFailover": "basculement → {to}",
    "cLogLimited": "limite de débit · compte suivant",
    "cLogPauseOn": "coupe-circuit mobile activé · les tours en cours se terminent",
    "cLogPaused": "en pause · bloquée localement, upstream non appelé",
    "cLogProfile": "profil {profile} actif · agents réattribués",
    "cLogReset": "simulation réinitialisée",
    "cLogResume": "reprise · transmission rétablie",
    "cLogRouted": "routé vers {route}",
    "cLoop": "Simuler une boucle ×4",
    "cPause": "Coupe-circuit : pause",
    "cPaused": "❚❚ En pause",
    "cPoolStat": "Renvoi POST 503",
    "cQuota": "Quota · tokens",
    "cReset": "Réinitialiser",
    "cResume": "Reprendre",
    "cRunning": "● En marche",
    "cSend": "Envoyer une requête",
    "cSim429": "Simuler 429",
    "cSim503": "Simuler 503",
    "caps": "Limite la taille par requête et les totaux par X-Magpie-Task-Id.",
    "chg0127Body": "Nettoie les entrées orphelines de `live-gateways/` et les fichiers de bail obsolètes après `SIGKILL` dans `up`, `down`, `status`, `doctor` et `quota` sous Unix et Windows ; détecte automatiquement `~/.config/opencode/opencode.jsonc` sans `OPENCODE_CONFIG` (restauration octet par octet avec `disconnect`) et corrige la concurrence d’envoi `SHA256SUMS.txt` de l’APK ; renforce le rafraîchissement OAuth singleflight, le basculement hybride et la visibilité de santé des abonnements.",
    "chg0127Title": "Correctif précédent · v0.14.9",
    "chg0130Body": "v0.14.13 corrige le décodage borné de Codex Responses, conserve les résultats d’outils Antigravity, ajoute l’affichage facultatif des quotas et corrige les probes WebSocket, le registre des fournisseurs et le tableau de bord.",
    "chg0130Title": "Changements dans v0.14.13",
    "cliKeyOnly": "non défini (CLI/env uniquement)",
    "cmpColDecision": "Décision de migration (face à yetone/magpie v0.1.7847)",
    "cmpColStatus": "Statut",
    "cmpColWorkflow": "Fonction",
    "cmpRefLink": "Référence d’origine (v0.1.7847)",
    "cmpTableLabel": "Tableau comparatif",
    "cmpScrollHint": "Faites glisser horizontalement pour comparer les colonnes",
    "cmpTestLink": "Suite de tests de migration",
    "companion": "Compagnon HTTPS LAN optionnel pour consulter l’état et basculer la pause locale depuis votre téléphone. Le mode hors ligne conserve uniquement l’interface.",
    "contribBody": "Consultez les versions publiées, signalez des bugs ou écarts de compatibilité, parcourez les Pull Requests ouvertes et lisez le guide de contribution.",
    "contribTag": "COMMUNAUTÉ · PR ET ISSUES",
    "contribTitle": "Issues, PR et contributions",
    "copied": "Copié",
    "copiedLink": "✓ Lien copié",
    "copyInstall": "Copier",
    "copyPrompt": "Copier le prompt",
    "copyReleaseLink": "Copier le lien ordinateur",
    "custom": "Fournisseur Codex personnalisé",
    "default": "Valeur par défaut",
    "demoBadge": "SIMULÉ DANS LE NAVIGATEUR · DONNÉES FICTIVES · AUCUNE CONNEXION LOCALE",
    "demoTag": "SIMULÉ",
    "desktopMockCaption": "Exemple de tableau de bord · données simulées locales",
    "desktopStartSub": "Téléchargez Magpie-Rust Desktop v0.14.13 ou utilisez Homebrew / CLI, puis vérifiez localement.",
    "desktopStartTitle": "Installez pour votre système puis vérifiez l’exécution",
    "desktopText": "L’application Tauri 2 démarre et arrête le même binaire magpie-rust, écrit la configuration comme magpie-rust init, copie les commandes clients et ajuste budgets et fenêtre anti-doublons. Le tableau de bord interroge GET /api/status chaque seconde pour quotas, connectivité, latence p50/p99 et refus motivés. L’onglet Extensions, hors ligne par défaut, inspecte les backends MCP et l’état de confiance des plugins locaux avec confirmation en ligne et test de connexion en lecture seule. Suit le thème système et propose huit langues.",
    "disabled": "2,000 (0 pour désactiver)",
    "dlAndroid": "Compagnon LAN · .apk signé",
    "dlTitle": "Télécharger v0.14.13",
    "dockerText": "Compose publie uniquement sur la boucle locale de l’hôte (127.0.0.1:8787). Choisissez une cible accessible depuis le conteneur. Ajoutez une authentification et TLS avant toute exposition externe.",
    "duplicates": "Blocage des doublons",
    "encoding": "L’analyse de l’usage lit au plus 1 MiB de JSON non compressé. Chaque événement SSE est limité à 1 MiB. Un flux compressé entraîne unsupported_sse_encoding.",
    "env": "Variable d’environnement",
    "exCase429": "Sur 429, le secours `p2/m2` répond `200` avec `x-magpie-provider: p2`. En usage réel, basculer vers un secours payant peut engendrer des frais.",
    "exCase503": "Sur 503, le client reçoit `503` (avec `x-magpie-failover-skipped`) et le secours `p2/m2` reçoit 0 requête. Le renvoi POST 5xx reste désactivé sauf activation explicite via `--shared-idempotency` + `Idempotency-Key` ou `--failover-on-5xx`.",
    "exLead": "Observez le comportement réel sur 429 et 503 face à des serveurs simulés locaux, ainsi que la portée exacte d’un essai sur un seul client.",
    "exMockDesc": "Dans le test d’intégration ci-dessous, `POST /v1/messages` avec `group/safe-g` est envoyé à `p1/m1` sur des serveurs simulés locaux (aucun coût réel) :",
    "exMockTag": "PASSERELLE RÉELLE · SERVEURS SIMULÉS LOCAUX",
    "exMockTitle": "429 tente un secours. 503 ne renvoie pas un POST payant par défaut.",
    "exRevDesc": "Fermez d’abord Claude Code. Prévisualisez avec `--dry-run --no-logins` et lisez les avertissements. Sans `--no-logins`, `import-magpie` peut aussi copier les identifiants pris en charge depuis `logins.json`.",
    "exRevRevert": "**Portée réversible :** `magpie-rust disconnect claude` rétablit uniquement la configuration de ce client (`.magpie-rust.bak` ou supprime un fichier neuf ; intégrez d’abord vos éditions manuelles). N’exécutez `magpie-rust down` en option que si vous avez démarré la passerelle pour cet essai et qu’aucun autre client ne l’utilise. Votre `~/.config/magpie-rust/magpie.json` existant est conservé ; retirez uniquement, au besoin, les entrées ajoutées lors de cet essai.",
    "exRevTag": "ESSAYER UN CLIENT · PORTÉE RÉVERSIBLE",
    "exRevTitle": "Prévisualisez, liez un client et sachez ce que disconnect rétablit.",
    "exSimBoundary": "La console navigateur ci-dessus et le GIF ci-dessous sont simulés avec des données fictives et n’effectuent aucun appel réel.",
    "exTitle": "Bascule 429, protection POST 503 et essai réversible",
    "extBoundMoreSummary": "Plus de limites techniques (portée OpenWork, limites SSE et hors périmètre)",
    "extBoundTag": "CONFLITS · CONFIRMATION · COEXISTENCE",
    "extBoundTitle": "Limites essentielles avant de connecter",
    "extCopyConnect": "Copier la connexion",
    "extCopyDisable": "Copier la désactivation",
    "extCopyDisconnect": "Copier la déconnexion",
    "extCopyEnable": "Copier l’activation",
    "extCopyInspect": "Copier l’inspection",
    "extCopyPreview": "Copier l’aperçu",
    "extCopyRollback": "Copier le retour",
    "extCopyTrust": "Copier l’approbation",
    "extCopyUpdate": "Copier la maj",
    "extLead": "Modèles courts et séparés par étape avec chemins à remplacer. Cette page statique n’accède jamais à votre ordinateur, ne charge aucun moteur externe et n’exécute rien : vérifiez et adaptez vos chemins étape par étape dans votre terminal.",
    "extMcpDesc": "Choisissez un client ci-dessous. `--home /abs/path/demo` isole uniquement le `mcp.json` de Magpie-Rust ; `--project` cible un espace sans toucher vos fichiers globaux (`--global` explicite requis) et n’active jamais l’auto-approbation.",
    "extMcpDisconnectTitle": "Déconnecter (retire seulement \"magpie-rust\", conserve autres serveurs et commentaires)",
    "extMcpMoreSummary": "Vérifier l’état / le catalogue et Déconnecter (actions séparées)",
    "extMcpRegisterTitle": "1. Enregistrer le serveur dans le fichier mcp.json de Magpie-Rust",
    "extCopyRegister": "Copier l’enregistrement",
    "extMcpStep1": "2. Prévisualiser sans modifier les fichiers",
    "extMcpStatusTitle": "Afficher la configuration du client",
    "extCopyStatus": "Copier l’état",
    "extMcpCheckTitle": "Démarrer local et lister les outils sans les appeler",
    "extCopyCheck": "Copier la détection",
    "extMcpStep2": "3. Connecter séparément après vérification",
    "extMcpTag": "LIAISON CLIENT MCP · RUST PUR (SANS BUN)",
    "extMcpTitle": "Choisir un client : prévisualiser d’abord, connecter ensuite",
    "extNoteClaude": "**Approbation et portée :** `.mcp.json` de projet reste `Pending approval` dans Claude Code (`enableAllProjectMcpServers` jamais défini). Distinct de `~/.claude/settings.json`.",
    "extNoteCodex": "**Approbation et portée :** `.codex/config.toml` de projet ne charge qu’après avoir approuvé le projet dans Codex (`approval_policy` et `sandbox_mode` jamais définis). Préserve les commentaires `#` dans `args`.",
    "extNoteCursor": "**Approbation et portée :** Préserve la confirmation par outil de Cursor. `disconnect` conserve `\"mcpServers\": {}` dans les fichiers existants ou modifiés.",
    "extNoteGemini": "**Approbation et portée :** `trust` est omis pour garder une confirmation par outil dans Gemini CLI, et l’alias `magpie-rust` évite `_`. Si `~/.gemini/settings.json` porte un marqueur proxy `.magpie-rust.json`, utilisez `--project`.",
    "extNoteOpencode": "**Conflit et approbation :** Utilise `mcp.servers[\"magpie-rust\"]` d’OpenCode v2 sans `permission: \"allow\"`. Partage `<DIR>/opencode.jsonc` avec OpenWork (`mcp.<name>` plat) : ne mélangez pas les deux dans un même dossier (`all --project` bloque le conflit).",
    "extNoteOpenwork": "**Portée, conflit et confirmation OpenWork :** OpenWork exige `--project <WORKSPACE>` comme cible client (`--home` seul ou `--global` non pris en charge ; `--home /abs/path/demo` avant `mcp-client` isole uniquement le `mcp.json` de Magpie-Rust). Refuse le BOM UTF-8, ne touche jamais `runtime.sqlite` et entre en conflit avec OpenCode v2 `mcp.servers` sur `opencode.jsonc`. Après connexion, lancez **Reload engine** et confirmez chaque outil.",
    "extPlugDesc": "La passerelle et le routage MCP n’ont besoin d’**aucun Bun**. Installez Bun séparément uniquement pour des plugins JS/TS locaux (exécutés avec vos droits OS, sans bac à sable). Gardez chaque étape séparée — ne chaînez jamais `inspect` vers `trust` à l’aveugle.",
    "extPlugDisableTitle": "Désactiver le plugin (conserve le dossier source)",
    "extPlugMoreSummary": "Changer de version, revenir en arrière ou désactiver (actions séparées)",
    "extPlugNote": "`update` et `rollback` affichent d’abord un digest de revue (`--json`), puis exigent `--accept REVIEW` manuel et un nouvel `enable` (invalidant les sessions existantes). `disable`/`uninstall` stoppent les appels sans supprimer vos sources ; pour une archive npm, vérifiez d’abord SHA-512 avec `plugin host unpack`.",
    "extPlugRollbackTitle": "Prévisualiser un retour arrière (lecture seule)",
    "extPlugStep1": "1. Inspecter les sources (lecture seule ; n’exécute pas de JS)",
    "extPlugStep2": "2. Approuver manuellement après revue du code et du SHA-256 (reste désactivé)",
    "extPlugStep3": "3. Activer et exposer au client MCP sélectionné",
    "extPlugTag": "PLUGINS LOCAUX BUN · BUN À LA DEMANDE",
    "extPlugTitle": "Inspecter, approuver manuellement par SHA-256, puis activer",
    "extPlugUpdateTitle": "Prévisualiser une mise à jour (lecture seule)",
    "extRuleBun": "**Bun à la demande et hooks SSE :** Rust pur couvre la passerelle, `mcp serve`, `mcp hub` optionnel, `--on-demand`, `mcp-client` et `block-patterns` natif. Bun local ajoute les outils MCP relus, les fournisseurs Chat loopback (`plugin host serve`), `check-middleware` hors ligne et le middleware loopback `POST /v1/chat/completions` mono-modèle (désactivé par défaut : JSON texte tamponné `request`/`response`/`both`, ou hook SSE `event` distinct réécrivant uniquement les deltas texte de `choices[].delta.content`).",
    "extRuleCoexist": "**Coexiste avec le Magpie d’origine :** Laissez `yetone/magpie` sur son propre port loopback (ex. `127.0.0.1:3425`) pour la connexion de plugins, Library ou les hooks non couverts, et pontez les modèles Chat/SSE choisis avec `plugin add`. `--home` isole le registre Magpie-Rust ; `mcp-client` refuse d’éditer les fichiers globaux portant un marqueur `.magpie-rust.json` actif.",
    "extRuleConfirm": "**Confirmation par outil et SSE MCP Hub :** `mcp-client` n’écrit jamais `trust: true`, `permission: \"allow\"`, `approval_policy` ni `enableAllProjectMcpServers`. `--on-demand` `find_tools` n’exécute aucun outil ; `mcp hub --on-demand` diffuse `notifications/tools/list_changed` via GET SSE (1 flux/session, sans relecture d’événements, progression, abonnements ni MCP OAuth).",
    "extRuleConflict": "**Conflit OpenWork vs OpenCode et confirmation :** Les deux utilisent `opencode.jsonc`, mais OpenWork emploie `mcp.<name>` plat (sans BOM UTF-8) et OpenCode v2 `mcp.servers.<name>` imbriqué. `mcp-client` refuse le mélange (`all --project` bloque les collisions) et n’écrit jamais d’auto-approbation : chaque appel reste confirmé outil par outil.",
    "extRuleOpenworkScope": "**--project OpenWork vs --home Magpie-Rust :** OpenWork exige toujours `--project <WORKSPACE>` comme cible client (`--home` seul ou `--global` non pris en charge) ; passer `--home /abs/path/demo` avant `mcp-client` isole uniquement le `mcp.json` de Magpie-Rust. Ne touche jamais `runtime.sqlite` ; lancez **Reload engine** après connexion.",
    "extRuleSseLimit": "**Limites des hooks SSE et plugins :** `--middleware-hook event` ne peut pas filtrer/rejeter des événements, réécrire l’index/la raison de fin/les arguments d’outil, traiter du non-texte ou d’autres protocoles, ni se combiner avec `request`. Hors périmètre : téléchargements auto, OAuth de plugins, sync Library/skills, pages UI, adaptateurs d’agents, hooks JS multi-routes/compte/usage et sync cloud.",
    "extTargetClaude": "Cible client : <DIR>/.mcp.json (--project) · ou <HOME>/.claude.json (--home / --global)",
    "extTargetCodex": "Cible client : <DIR>/.codex/config.toml (--project) · ou <HOME>/.codex/config.toml (--home / --global)",
    "extTargetCursor": "Cible client : <DIR>/.cursor/mcp.json (--project) · ou <HOME>/.cursor/mcp.json (--home / --global)",
    "extTargetGemini": "Cible client : <DIR>/.gemini/settings.json (--project) · ou <HOME>/.gemini/settings.json (--home / --global)",
    "extTargetOpencode": "Cible client : <DIR>/opencode.jsonc (v2 mcp.servers) · ou <HOME>/.config/opencode/opencode.jsonc",
    "extTargetOpenwork": "Cible client : <WORKSPACE>/opencode.jsonc (--project requis ; mcp.<name> plat, UTF-8 sans BOM)",
    "extTitle": "Démarrage rapide plugins locaux & MCP",
    "features": "Fonctionnalités",
    "flag": "Option",
    "focus": "Pourquoi un périmètre plus restreint que Magpie ?",
    "footer": "Projet open-source indépendant, non affilié à yetone/magpie. Aucune police externe ni traceur.",
    "guide": "Déploiement",
    "headline": "Bascule sur secours après HTTP 429, n’effectue pas de renvoi POST 503 par défaut et ajoute le routage MCP en Rust pur ainsi que des plugins Bun locaux optionnels. Lancez d’abord plugin host login, puis plugin host serve --oauth pour lire la session enregistrée ; la synchronisation Library et le routage par intention restent des domaines de compatibilité distincts.",
    "health": "GET /healthz renvoie 200 ok si la passerelle fonctionne, sans vérifier le serveur cible ni les identifiants.",
    "heroValue": "Une passerelle locale en Rust pour Claude Code, Codex, OpenCode et Gemini CLI réunissant clés API, modèles locaux et comptes OAuth pris en charge. Modifiez un fournisseur dans l’application de bureau ou avec provider update.",
    "install": "Installation",
    "installer": "Installez via Homebrew (brew trust wnzai/tap && brew install wnzai/tap/magpie-rust) ou le script (vérifie v0.14.13 .sha256 dans ~/.local/bin).",
    "intro": "Magpie-Rust est une passerelle locale Rust indépendante (sans affiliation avec yetone/magpie) pour Claude Code, Codex, OpenCode et Gemini CLI avec clés API, modèles locaux ou comptes OAuth pris en charge, avec bascule sur 429 et sans renvoi automatique des POST 503.",
    "keys": "Utilisez uniquement des cibles de confiance. Chaque serveur sollicité reçoit le corps initial et Authorization ou x-api-key. Aucune télémétrie.",
    "language": "Langue",
    "limits": "La mémoire est vidée au redémarrage. Maximum de 4096 tâches et 4096 empreintes actives. Aucune authentification intégrée ni répartition de charge.",
    "linkChangelog": "CHANGELOG complet",
    "linkContribute": "Contribuer",
    "linkDiscussions": "Discussions",
    "linkIssues": "Issues ouvertes",
    "linkPrs": "PR ouvertes",
    "linkReleaseNotes": "Notes v0.14.13",
    "linkReleaseNotesPrev": "Notes v0.14.9",
    "linkReportBug": "Signaler un bug",
    "linkRequestFeat": "Proposer une idée",
    "logs": "Les journaux JSON sur stderr (request, response_usage) excluent paramètres de requête, corps, invites, texte du modèle, identifiants d’accès et ID de tâche bruts.",
    "mRowClientPlugins": "Plugins clients",
    "mRowClientPluginsDesc": "Pas de synchronisation Library pour les plugins Claude ou paquets Pi, ni de téléchargement automatique de plugins. Gérez les extensions côté client séparément ou coexistez avec le Magpie d’origine.",
    "mRowClients": "Configuration des clients",
    "mRowClientsDesc": "Les adaptateurs proxy couvrent Claude Code, Codex, OpenCode et Gemini CLI ; mcp-client relie aussi OpenWork et Cursor (6 clients au total, isolés par défaut). Gardez le Magpie d’origine pour Pi et autres adaptateurs.",
    "mRowExt": "Outils et extensions de plugins",
    "mRowExtDesc": "L’hôte local optionnel de plugins Bun (`plugin host inspect`/`trust`/`enable`/`mcp`, plus `update`/`rollback`) expose des outils JS/TS relus via MCP stdio (Bun uniquement à la demande ; exécuté avec vos droits OS, sans bac à sable). Gardez le Magpie d’origine pour les pages UI, adaptateurs d’agents, sessions JS partagées ou services en arrière-plan.",
    "mRowGroups": "Groupes de routage",
    "mRowGroupsDesc": "Recréez des groupes à un seul niveau : remplacez `order` par `failover` et `rotate` par `round-robin`, vérifiez `usage` et `pace`. Pas de `smart`, groupes imbriqués ni classement par intention.",
    "mRowKeys": "Clés API et modèles",
    "mRowKeysDesc": "Importez les fournisseurs compatibles Anthropic Messages, OpenAI Chat et Responses, groupes de clés, listes de modèles et `quotaGroups` via `import-magpie`. Vérifiez les entrées ignorées. Modifiez un fournisseur dans l’application de bureau ou avec `provider update`.",
    "mRowMcp": "MCP et bibliothèque",
    "mRowMcpDesc": "Routeur MCP stdio intégré en Rust pur (`mcp serve`), MCP Hub loopback authentifié optionnel (`mcp hub`, `--share-stateless` explicite), découverte `--on-demand`, `mcp doctor --probe` et `mcp pin`, `mcp-client` 6 clients et onglet Extensions de bureau (sans Bun). Gardez le Magpie d’origine pour Library/skills partagés, MCP OAuth, relecture d’événements ou abonnements de ressources.",
    "mRowMiddleware": "Middleware de passerelle",
    "mRowMiddlewareDesc": "`block-patterns` natif (`guard on rules.json`) tourne en Rust pur sans Bun. Le middleware local Bun optionnel prend en charge `plugin host check-middleware` hors ligne (`onRequest`/`onProvider`/`onEvent`/`onResponse`) et des hooks Chat loopback mono-modèle explicites (désactivés par défaut : JSON texte tamponné `request`/`response`/`both`, ou hook SSE `event` distinct réécrivant uniquement les deltas texte de `choices[].delta.content` — sans filtrage/suppression d’événements ni combinaison avec `request`). Gardez Magpie pour les hooks JS multiprotocoles ou de compte/usage.",
    "mRowOAuth": "OAuth et connexions",
    "mRowOAuthDesc": "Importez les identifiants Codex, Claude ou Gemini (`auth import` ou `import-magpie` ; `--no-logins` pour ignorer). Vérifiez modèle et protocole. Gardez Magpie pour Copilot et les connexions par plugin.",
    "mRowProvPlugins": "Plugins de fournisseur",
    "mRowProvPluginsDesc": "L’hôte local optionnel de fournisseurs Bun (`plugin host serve`, Bun uniquement à la demande) exécute des plugins compatibles OpenAI Chat Completions et SSE inspectés et approuvés par SHA-256. Coexistez avec le Magpie d’origine (pont loopback `plugin add`) pour l’OAuth/connexion de plugins, le rafraîchissement de jetons, les paquets pi ou les SDK non-Chat.",
    "mRowShare": "Partage et synchronisation",
    "mRowShareDesc": "Les clés LAN acceptent des plafonds journaliers de jetons et mensuels en USD. Gardez Magpie d’origine pour la configuration distante et la synchro WebDAV ou S3.",
    "mock": "Enregistrement simulé avec serveur local fictif",
    "navChanges": "Changements",
    "navCompare": "Migration",
    "navDemo": "Démo",
    "navDownload": "Télécharger",
    "navExample": "429 et 503",
    "navExtensions": "Plugins et MCP",
    "noPcBody": "Essayez dès maintenant la démo sécurisée Pause et Reprise ci-dessous, ou copiez le lien de téléchargement pour macOS, Windows ou Linux.",
    "noPcTitle": "Pas encore d’ordinateur avec Magpie-Rust ?",
    "oauthMockCaption": "États OAuth masqués d’exemple · données fictives uniquement",
    "offline": "Démo hors ligne",
    "osDetected": "Recommandé pour votre système",
    "osDetectedUnknown": "Toutes les plateformes",
    "osDownloadAndroid": "Télécharger l’APK Android (v0.14.13)",
    "osDownloadIos": "Associer en LAN HTTPS (PWA)",
    "osDownloadLinux": "Télécharger pour Linux x64 (.AppImage)",
    "osDownloadMac": "Télécharger pour macOS arm64 (.dmg)",
    "osDownloadUnknown": "Choisir votre plateforme (v0.14.13)",
    "osDownloadWin": "Télécharger pour Windows x64 (.msi)",
    "osMetaAndroid": "APK compagnon LAN signé pour Android (nécessite une passerelle active sur macOS, Windows ou Linux). Vérifiez .sha256 avant l’installation.",
    "osMetaIos": "iOS utilise la PWA compagnon LAN HTTPS (aucune app App Store ; nécessite une passerelle active sur macOS, Windows ou Linux).",
    "osMetaLinux": "v0.14.13 AppImage (.deb et CLI .tar.gz dans Releases) · Vérifiez SHA256SUMS.txt.",
    "osMetaMac": "Vérifiez d’abord le DMG avec SHA256SUMS.txt. Le DMG est non signé. La .app incluse a uniquement une signature ad-hoc, sans Apple Developer ID ni notarisation. La signature ne prouve pas l’identité du développeur. Gatekeeper peut bloquer le lancement.",
    "osMetaUnknown": "Sélectionnez macOS, Windows, Linux ou Android ci-dessous et vérifiez SHA256SUMS.txt avant l’installation.",
    "osMetaWin": "v0.14.13 installeur non signé (.exe et CLI .zip dans Releases) · Vérifiez avec Get-FileHash.",
    "pageTitle": "Magpie-Rust · Passerelle locale Rust indépendante pour CLI de code",
    "phoneBadge": "PWA · HTTPS LAN",
    "phoneMockCaption": "Exemple d’interface mobile · mock.local",
    "phoneStep1Body": "Lancez companion.py sur le même ordinateur en HTTPS (:9443) avec un certificat approuvé par ce téléphone et votre IP privée dans le SAN.",
    "phoneStep1Title": "HTTPS de confiance en LAN",
    "phoneStep2Body": "Scannez le QR du terminal sous 120 s (ou collez le lien HTTPS une fois). Aucune clé API n’y figure ; une session HttpOnly de 24 h est créée.",
    "phoneStep2Title": "Lien ou QR à usage unique",
    "phoneStep3Body": "Lecture seule par défaut. Pour mettre en pause ou reprendre depuis le mobile, lancez passerelle et companion avec le même --control-dir.",
    "phoneStep3Title": "Commandes optionnelles",
    "phoneSub": "La passerelle reste sur 127.0.0.1. Associez ce téléphone sur votre réseau local de confiance avec trois prérequis réels.",
    "phoneTitle": "Associer à votre passerelle installée",
    "platforms": "Plateformes prises en charge",
    "privacy": "Confidentialité et limites",
    "ps1Desc": "Activez avec magpie-rust privacy on. Clés API, clés privées, jetons, e-mails et numéros de carte/ID valides sont remplacés par {{API_KEY_xxxx}} et restaurés dans JSON, SSE et appels d’outils traduits. Les originaux restent en mémoire vive uniquement.",
    "ps1Tag": "ANONYMISATION EN MÉMOIRE",
    "ps1Title": "Masquez les secrets avant qu’ils ne quittent votre machine.",
    "ps2Desc": "Désactivé par défaut (127.0.0.1 uniquement). Lancez share on et créez des clés hachées SHA-256 avec plafonds journaliers de jetons, mensuels en USD et par modèle. La configuration distante et la synchro WebDAV/S3 restent dans Magpie d’origine.",
    "ps2Tag": "PARTAGE LAN + QUOTAS",
    "ps2Title": "Partagez sur votre LAN sans exposer vos clés fournisseurs.",
    "psLead": "Gardez les secrets strictement en RAM, partagez une passerelle sur votre LAN avec quotas par appelant et consommez d’abord les quotas proches du reset avec pace.",
    "psTitle": "Confidentialité & Partage LAN",
    "release": "Versions",
    "required": "obligatoire",
    "retry": "Par défaut, les secours sont essayés dans l’ordre uniquement en cas d’échec de connexion, HTTP 429 ou quota épuisé (402/422). Les POST 5xx ou délais dépassés exigent --shared-idempotency + Idempotency-Key ou --failover-on-5xx. Jamais relancé après le début d’un flux ni sur un HTTP 200 vide.",
    "scene429": "Bascule sur 429",
    "scene503": "503 sans renvoi POST",
    "sceneBridge": "Pont inter-protocoles",
    "sceneLoop": "Boucle bloquée",
    "scenePause": "Pause mobile",
    "scope": "Magpie-Rust se concentre sur le routage local, les groupes plats de bascule, la traduction de protocoles, les budgets et la pause LAN, plus le routage/Hub MCP intégré en Rust pur et l’hôte local optionnel de plugins Bun (Bun uniquement à la demande). Il omet volontairement la connexion OAuth de plugins, la sync Library/skills, les pages UI d’exécution, le routage par intention et la sync cloud, tout en coexistant avec yetone/magpie.",
    "scopeCanBadge": "MIGRABLE",
    "scopeCanBody": "`import-magpie` importe les fournisseurs compatibles Anthropic Messages, OpenAI Chat et Responses, les groupes de clés, listes de modèles et `quotaGroups` (`--no-logins` exclut les jetons OAuth).",
    "scopeCanTitle": "Importer les fournisseurs et clés pris en charge",
    "scopeKeepBadge": "GARDER / COEXISTER",
    "scopeKeepBody": "Gardez ou lancez le `yetone/magpie` d’origine en parallèle pour l’OAuth/connexion et les mises à jour auto des plugins, la sync Library de plugins clients ou skills partagés, les pages UI et adaptateurs personnalisés, Copilot, le routage `smart`/imbriqué/par intention et la sync WebDAV/S3.",
    "scopeKeepTitle": "Connexion de plugins, Library, Copilot et sync",
    "scopeManualBadge": "MANUEL / PARTIEL",
    "scopeManualBody": "Reconstruisez des groupes plats (`order` → `failover`, `rotate` → `round-robin` ; vérifiez `usage`/`pace`). Prend en charge OAuth Codex/Claude/Gemini, `mcp-client` pour 6 clients et MCP stdio/Hub, plus des plugins locaux Bun optionnels pour outils, fournisseurs Chat et middleware Chat en loopback (Bun uniquement à la demande).",
    "scopeManualTitle": "Groupes, OAuth, MCP et plugins Bun locaux",
    "seeDesktopSteps": "Voir les étapes ordinateur",
    "skip": "Aller au contenu",
    "source": "Compiler avec Rust stable et Cargo",
    "stKeep": "Garder Magpie",
    "stManual": "Manuel / Partiel",
    "stMigratable": "Migrable",
    "starBannerBody": "Magpie-Rust est sous licence MIT et développé indépendamment, sans affiliation ni approbation de yetone/magpie. Consultez les PR ouvertes, signalez une issue ou contribuez.",
    "starBannerTitle": "Consulter le code ou ouvrir une issue",
    "starCta": "Star",
    "starHero": "Mettre une Star",
    "startTitle": "Opérationnel en une minute",
    "stream": "JSON et SSE préservent l’ordre des octets. Une fin tool_calls sans deltas ou une coupure amont termine le flux en erreur. Un flux démarré n’est pas relancé.",
    "tabDashboard": "Tableau de bord",
    "tabDesktop": "Ordinateur · Installer",
    "tabPhone": "Mobile · Associer",
    "tabSetup": "Connecter les clients",
    "tests": "Après installation des dépendances, les tests locaux rejouent de vraies requêtes clientes sans modèle ni accès Internet.",
    "themeToggle": "Basculer le mode sombre",
    "troubleCertBody": "Le téléphone doit approuver l’autorité de certification et le SAN doit inclure l’IPv4 privée (RFC 1918). Vérifiez le réseau local puis réessayez.",
    "troubleCertBtn": "HTTPS / Certificat bloqué",
    "troubleCertHead": "Certificat non approuvé ou IP LAN différente",
    "troubleControlBody": "Les boutons restent masqués sans --control-dir partagé. En cas de 503 non confirmé, arrêtez companion.py, réinitialisez magpie-rust.gate à \"active 0\" et redémarrez.",
    "troubleControlBtn": "Pas de Pause / Non confirmé",
    "troubleControlHead": "Mode lecture seule ou fichier de contrôle non confirmé",
    "troubleExpiredBody": "Chaque QR n’est valable qu’une fois pendant 120 secondes. Relancez companion.py sur l’ordinateur pour un nouveau QR sans l’ouvrir d’abord ailleurs.",
    "troubleExpiredBtn": "QR expiré / Réassocier",
    "troubleExpiredHead": "Lien à usage unique expiré ou déjà consommé",
    "troubleTitle": "Échec d’association ou de commande ? Choisissez le symptôme :",
    "tryDemoCta": "Essayer la démo simulée",
    "unofficialBadge": "INDÉPENDANT · NON OFFICIEL",
    "unofficialNotice": "Sans affiliation ni approbation de",
    "usage": "Les quotas portent sur le nombre de requêtes et les octets du corps. Octets de sortie et jetons déclarés servent aux statistiques. Les estimations ne chiffrent ni facture ni économies.",
    "v011ChDesktop": "Desktop macOS",
    "v011ChScript": "Script CLI",
    "v011ChWin": "Windows ZIP",
    "v011HybridDesc": "Placez les fournisseurs OAuth pris en charge avant vos clés API dans un même groupe. Sur 429, quota épuisé ou échec de rafraîchissement, le trafic peut basculer vers votre clé API avec x-magpie-provider (un secours payant peut entraîner des frais).",
    "v011HybridTag": "BASCULE HYBRIDE · ABO → API",
    "v011HybridTitle": "Utilisez d’abord l’abonnement, puis basculez sur clé API après 429.",
    "v011Lead": "Importez les identifiants CLI locaux de Codex, Claude ou Gemini en Rust, combinez-les avec des clés API de secours et affichez la commande exacte de votre canal d’installation.",
    "v011MetaExpired": "Secours API actif · magpie-rust auth import gemini",
    "v011MetaExpiring": "Rafraîchissement proactif sérialisé",
    "v011MetaValid": "expire dans 2h · Actualisation auto prête",
    "v011OAuthDesc": "Importe les identifiants CLI dans ~/.config/magpie-rust/magpie.json (mode 0600 sous Unix). Jetons, e-mails et identifiants de compte sont omis de stdout, stderr, des journaux, de --json et de /api/status. Gardez Magpie d’origine pour Copilot ou les plugins.",
    "v011OAuthTag": "IDENTIFIANTS OAUTH PRIS EN CHARGE · STATUT MASQUÉ",
    "v011OAuthTitle": "Rafraîchissement préventif et verrouillé sur 401 pour Codex, Claude et Gemini.",
    "v011StateExpired": "Expiré",
    "v011StateExpiring": "Expire bientôt",
    "v011StateValid": "Valide",
    "v011Title": "Import OAuth pris en charge, bascule hybride et mise à jour par canal",
    "v011UpgradeDesc": "Vérifie les versions stables toutes les 24 h sans télémétrie, sans installation silencieuse et en conservant ~/.config/magpie-rust. Après mise à jour, exécutez magpie-rust down && magpie-rust up si un ancien démon tourne encore.",
    "v011UpgradeNote": "Lancez magpie-rust update à tout moment pour voir votre canal détecté ; désactivez via MAGPIE_RUST_NO_UPDATE_CHECK=1.",
    "v011UpgradeTag": "MISE À NIVEAU PAR CANAL · NON SILENCIEUSE",
    "v011UpgradeTitle": "magpie-rust update détecte votre canal et affiche la commande exacte.",
    "verified": "Mesures locales",
    "verifiedDetail": "Base locale :v0.14.2 macOS arm64 local baseline carried forward through v0.14.13: CLI 7.78 MiB (8,154,656 B), idle RSS 5.4 MiB (12.3 MiB loaded), Apple M5 loopback mock JSON p50 +62 µs, SSE p50 +78 µs · historical local DMG measurement 7.79 MiB (8,168,253 B), not a public release artifact; public release DMG size varies by release.",
    "verifyStep1Body": "Après ouverture, vérifiez que le bandeau indique Running on 127.0.0.1:8787. Fermer la fenêtre laisse le menu actif.",
    "verifyStep1Title": "Fenêtre et zone de notification",
    "verifyStep2Body": "curl http://127.0.0.1:8787/healthz renvoie 200 ok si la passerelle écoute en local (sans contacter le serveur cible).",
    "verifyStep2Title": "Vérifier /healthz",
    "verifyStep3Body": "Vérifiez l’accès au port, la latence TCP, les alertes d’ancien démon et la liaison de Claude Code, Codex, OpenCode ou Gemini CLI.",
    "verifyStep3Title": "Lancer magpie-rust doctor",
    "whyLead": "Comparez avec yetone/magpie v0.1.7847 avant de basculer. Magpie-Rust couvre désormais le routage MCP en Rust pur et les plugins Bun locaux optionnels, tout en coexistant avec le yetone/magpie d’origine pour l’authentification de plugins, Library, Copilot ou le routage par intention.",
    "whyTitle": "Que peut-on migrer depuis Magpie ?",
    "window": "Au-delà du seuil dans la fenêtre prévue, les requêtes de méthode, chemin, paramètres, identifiants, tâche et corps identiques sont bloquées avant transmission (duplicate_request).",
    "windows": "Téléchargez le ZIP et le fichier .sha256 puis vérifiez avec Get-FileHash.",
    "wiring": "Desktop et CLI partagent les mêmes réglages de point de terminaison. Fermez les clients avant. La connexion crée .magpie-rust.bak et .magpie-rust.json ; la déconnexion restaure le fichier client sauvegardé ou supprime un fichier neuf (intégrez d’abord vos éditions manuelles). Le registre importé reste dans ~/.config/magpie-rust/magpie.json.",
    "wizardTitle": "Configurer Magpie-Rust"
  }
};

const RELEASE_TAG_URL = "https://github.com/wnzai/magpie-rust/releases/tag/v0.14.13";
const CONSOLE_BUDGET = 8;
const AGENTS = [
  { id: "claude", name: "Claude Code", proto: "anthropic", path: "POST /v1/messages" },
  { id: "codex", name: "Codex", proto: "openai", path: "POST /v1/responses" },
  { id: "opencode", name: "OpenCode", proto: "openai", path: "POST /v1/chat/completions" },
  { id: "gemini", name: "Gemini CLI", proto: "gemini", path: "POST /v1beta/models" }
];
const PROFILES = {
  work: { claude: "group/sub-hybrid", codex: "codex-oauth/gpt-5.3-codex", opencode: "deepseek/deepseek-v4", gemini: "gemini-oauth/gemini-2.5-pro" },
  budget: { claude: "deepseek/deepseek-v4", codex: "deepseek/deepseek-v4", opencode: "ollama/qwen3-coder", gemini: "group/cheap" }
};
const CHOICES = ["group/sub-hybrid", "codex-oauth/gpt-5.3-codex", "openai/gpt-5.5", "deepseek/deepseek-v4", "group/cheap"];
const POOL = ["codex-oauth/gpt-5.3-codex", "openai/gpt-5.5", "deepseek/deepseek-v4"];
const consoleState = {};
function consoleInit() {
  Object.assign(consoleState, {
    profile: "work", routes: { ...PROFILES.work }, live: 0, limited: {}, status503: false, activeScene: null, used: 0, paused: false, next: 0, log: [],
    tokens: { "codex-oauth": 412, openai: 188, deepseek: 96 }, hot: null, cmd: "magpie-rust use work"
  });
}
consoleInit();
const OS_ASSETS = {
  mac: {
    url: "https://github.com/wnzai/magpie-rust/releases/download/v0.14.13/magpie-rust-desktop-macos-arm64.dmg",
    labelKey: "osDownloadMac",
    metaKey: "osMetaMac",
    badgeLabel: "macOS"
  },
  win: {
    url: "https://github.com/wnzai/magpie-rust/releases/download/v0.14.13/magpie-rust-desktop-windows-x64.msi",
    labelKey: "osDownloadWin",
    metaKey: "osMetaWin",
    badgeLabel: "Windows"
  },
  linux: {
    url: "https://github.com/wnzai/magpie-rust/releases/download/v0.14.13/magpie-rust-desktop-linux-x64.AppImage",
    labelKey: "osDownloadLinux",
    metaKey: "osMetaLinux",
    badgeLabel: "Linux"
  },
  android: {
    url: "https://github.com/wnzai/magpie-rust/releases/download/v0.14.13/magpie-rust-android-v0.14.13-vc60-release.apk",
    labelKey: "osDownloadAndroid",
    metaKey: "osMetaAndroid",
    badgeLabel: "Android"
  },
  ios: {
    url: "#start",
    labelKey: "osDownloadIos",
    metaKey: "osMetaIos",
    badgeLabel: "iOS"
  },
  unknown: {
    url: "#download",
    labelKey: "osDownloadUnknown",
    metaKey: "osMetaUnknown",
    badgeLabel: null
  }
};
const DESKTOP_OS_SET = new Set(["mac", "win", "linux"]);

const picker = document.getElementById("language");
const url = new URL(location.href);
const storageKey = "magpie-rust.locale";

let currentLang = "en";
const detectedOs = detectOs();
let selectedOs = detectedOs;
let selectedDesktopOs = DESKTOP_OS_SET.has(detectedOs) ? detectedOs : null;
let selectedTrouble = "expired";
let selectedMcpClient = "claude";
const MCP_CLIENT_CONFIGS = {
  claude: { targetKey: "extTargetClaude", noteKey: "extNoteClaude", projectArg: "/abs/path/project" },
  codex: { targetKey: "extTargetCodex", noteKey: "extNoteCodex", projectArg: "/abs/path/project" },
  opencode: { targetKey: "extTargetOpencode", noteKey: "extNoteOpencode", projectArg: "/abs/path/project" },
  openwork: { targetKey: "extTargetOpenwork", noteKey: "extNoteOpenwork", projectArg: "/abs/path/workspace" },
  gemini: { targetKey: "extTargetGemini", noteKey: "extNoteGemini", projectArg: "/abs/path/project" },
  cursor: { targetKey: "extTargetCursor", noteKey: "extNoteCursor", projectArg: "/abs/path/project" }
};

function buildMcpClientStepCommands(clientId) {
  const cfg = MCP_CLIENT_CONFIGS[clientId] || MCP_CLIENT_CONFIGS.claude;
  return {
    register: `magpie-rust --home /abs/path/demo mcp add local --client ${clientId} -- /abs/path/mcp-server --stdio`,
    preview: `magpie-rust --home /abs/path/demo mcp-client preview ${clientId} --project ${cfg.projectArg}`,
    connect: `magpie-rust --home /abs/path/demo mcp-client connect ${clientId} --project ${cfg.projectArg}`,
    status: `magpie-rust --home /abs/path/demo mcp-client status ${clientId} --project ${cfg.projectArg}`,
    check: "magpie-rust --home /abs/path/demo mcp doctor --probe local --json",
    disconnect: `magpie-rust --home /abs/path/demo mcp-client disconnect ${clientId} --project ${cfg.projectArg}`
  };
}

function buildPluginStepCommands(clientId) {
  return {
    inspect: "magpie-rust --home /abs/path/demo plugin host inspect /abs/path/my-plugin --json",
    trust: "magpie-rust --home /abs/path/demo plugin host trust --name my-plugin /abs/path/my-plugin --sha256 REVIEWED_SHA256",
    enable: [
      "magpie-rust --home /abs/path/demo plugin host enable --name my-plugin",
      `magpie-rust --home /abs/path/demo mcp add my-plugin --client ${clientId} -- /abs/path/magpie-rust plugin host mcp --name my-plugin`
    ].join("\n"),
    update: "magpie-rust --home /abs/path/demo plugin host update --name my-plugin /abs/path/my-plugin-v2 --json",
    rollback: "magpie-rust --home /abs/path/demo plugin host rollback --name my-plugin --json",
    disable: "magpie-rust --home /abs/path/demo plugin host disable --name my-plugin"
  };
}

function renderMcpQuickStart() {
  const strings = translations[currentLang] || translations.en;
  const cfg = MCP_CLIENT_CONFIGS[selectedMcpClient] || MCP_CLIENT_CONFIGS.claude;
  const mcpCmds = buildMcpClientStepCommands(selectedMcpClient);
  const plugCmds = buildPluginStepCommands(selectedMcpClient);
  const targetEl = document.getElementById("mcp-client-target");
  const noteEl = document.getElementById("mcp-client-note");
  if (targetEl && Object.hasOwn(strings, cfg.targetKey)) {
    targetEl.textContent = strings[cfg.targetKey];
  }
  if (noteEl && Object.hasOwn(strings, cfg.noteKey)) {
    renderRichText(noteEl, strings[cfg.noteKey]);
  }
  const setText = (id, value) => {
    const el = document.getElementById(id);
    if (el) el.textContent = value;
  };
  setText("mcp-cmd-register", mcpCmds.register);
  setText("mcp-cmd-preview", mcpCmds.preview);
  setText("mcp-cmd-connect", mcpCmds.connect);
  setText("mcp-cmd-status", mcpCmds.status);
  setText("mcp-cmd-check", mcpCmds.check);
  setText("mcp-cmd-disconnect", mcpCmds.disconnect);
  setText("plugin-cmd-inspect", plugCmds.inspect);
  setText("plugin-cmd-trust", plugCmds.trust);
  setText("plugin-cmd-enable", plugCmds.enable);
  setText("plugin-cmd-update", plugCmds.update);
  setText("plugin-cmd-rollback", plugCmds.rollback);
  setText("plugin-cmd-disable", plugCmds.disable);
  for (const btn of document.querySelectorAll("[data-mcp-client]")) {
    btn.setAttribute("aria-pressed", String(btn.dataset.mcpClient === selectedMcpClient));
  }
}

function detectOs(nav = navigator) {
  const ua = String((nav && nav.userAgent) || "");
  const uaDataPlatform = String((nav && nav.userAgentData && nav.userAgentData.platform) || "");
  const platform = String((nav && nav.platform) || "");
  const maxTouch = Number((nav && nav.maxTouchPoints) || 0);
  const combined = (uaDataPlatform + " " + platform + " " + ua).toLowerCase();
  if (/android/i.test(combined)) return "android";
  if (/iphone|ipad|ipod/i.test(combined)) return "ios";
  // iPadOS desktop-class Safari reports Macintosh / MacIntel with touch points > 1
  if (/macintosh|macintel/i.test(platform + " " + ua) && maxTouch > 1) return "ios";
  if (/\bwin(?:dows|32|64|nt)?\b/i.test(uaDataPlatform || platform) || /windows/i.test(ua)) return "win";
  if (/\bmac(?:os|intel|intosh|ppc)?\b/i.test(uaDataPlatform || platform) || /mac os x|macintosh/i.test(ua)) return "mac";
  if (/\blinux\b/i.test(uaDataPlatform || platform || ua) && !/\bcros\b/i.test(ua)) return "linux";
  return "unknown";
}

function detectInitialMode() {
  const param = url.searchParams.get("mode");
  if (param === "phone" || param === "desktop") return param;
  if (detectedOs === "android" || detectedOs === "ios") return "phone";
  return window.innerWidth <= 768 ? "phone" : "desktop";
}

function setDeviceMode(mode) {
  const isPhone = mode === "phone";
  const tabPhone = document.getElementById("tab-phone");
  const tabDesktop = document.getElementById("tab-desktop");
  const panelPhone = document.getElementById("panel-phone");
  const panelDesktop = document.getElementById("panel-desktop");
  if (!tabPhone || !tabDesktop || !panelPhone || !panelDesktop) return;
  tabPhone.setAttribute("aria-selected", String(isPhone));
  tabDesktop.setAttribute("aria-selected", String(!isPhone));
  panelPhone.hidden = !isPhone;
  panelDesktop.hidden = isPhone;
}

function renderOsSelection() {
  const strings = translations[currentLang];
  const heroAsset = OS_ASSETS[selectedOs] || OS_ASSETS.unknown;
  for (const dlBtn of document.querySelectorAll("[data-dl-primary]")) {
    dlBtn.href = heroAsset.url;
    dlBtn.textContent = strings[heroAsset.labelKey];
  }
  for (const meta of document.querySelectorAll("[data-dl-meta]")) {
    meta.textContent = strings[heroAsset.metaKey];
  }
  const heroInstallBar = document.getElementById("hero-install-bar");
  if (heroInstallBar) {
    heroInstallBar.hidden = !(selectedOs === "mac" || selectedOs === "linux");
  }
  const desktopAsset = selectedDesktopOs ? OS_ASSETS[selectedDesktopOs] : OS_ASSETS.unknown;
  for (const dlBtn of document.querySelectorAll("[data-desktop-dl-primary]")) {
    dlBtn.href = desktopAsset.url;
    dlBtn.textContent = strings[desktopAsset.labelKey];
  }
  for (const meta of document.querySelectorAll("[data-desktop-dl-meta]")) {
    meta.textContent = strings[desktopAsset.metaKey];
  }
  const badge = document.getElementById("os-detected-badge");
  if (badge) {
    const activeBadgeOs = selectedDesktopOs || detectedOs;
    const badgeInfo = OS_ASSETS[activeBadgeOs] || OS_ASSETS.unknown;
    const label = badgeInfo.badgeLabel ? `${strings.osDetected}: ${badgeInfo.badgeLabel}` : strings.osDetectedUnknown;
    badge.textContent = `${label} · v0.14.13`;
  }
  for (const btn of document.querySelectorAll("[data-os]")) {
    btn.setAttribute("aria-pressed", String(btn.dataset.os === selectedDesktopOs));
  }
  for (const card of document.querySelectorAll("[data-dl]")) {
    card.setAttribute("aria-current", String(card.dataset.dl === selectedOs));
  }
}

function renderTrouble() {
  const strings = translations[currentLang];
  const map = {
    expired: ["troubleExpiredHead", "troubleExpiredBody"],
    cert: ["troubleCertHead", "troubleCertBody"],
    control: ["troubleControlHead", "troubleControlBody"]
  };
  const [headKey, bodyKey] = map[selectedTrouble] || map.expired;
  const h = document.getElementById("trouble-heading");
  const b = document.getElementById("trouble-body");
  if (h) h.textContent = strings[headKey];
  if (b) b.textContent = strings[bodyKey];
  for (const btn of document.querySelectorAll("[data-trouble]")) {
    btn.setAttribute("aria-pressed", String(btn.dataset.trouble === selectedTrouble));
  }
}

function renderRichText(node, text) {
  node.textContent = "";
  const tokenRe = /(\*\*[^*]+\*\*|`[^`]+`)/g;
  let last = 0;
  for (const m of text.matchAll(tokenRe)) {
    if (m.index > last) {
      node.appendChild(document.createTextNode(text.slice(last, m.index)));
    }
    const raw = m[0];
    const el = document.createElement(raw.startsWith("**") ? "strong" : "code");
    el.textContent = raw.startsWith("**") ? raw.slice(2, -2) : raw.slice(1, -1);
    node.appendChild(el);
    last = m.index + raw.length;
  }
  if (last < text.length) {
    node.appendChild(document.createTextNode(text.slice(last)));
  }
}

function displayLanguage(lang) {
  currentLang = lang;
  const strings = translations[lang];
  document.documentElement.lang = picker.value = lang;
  document.title = strings.pageTitle || "Magpie-Rust";
  const desc = document.querySelector('meta[name="description"]');
  if (desc && strings.intro) desc.content = strings.intro;
  picker.setAttribute("aria-label", strings.language);
  document.getElementById("theme")?.setAttribute("aria-label", strings.themeToggle);
  document.getElementById("cmp-scroll")?.setAttribute("aria-label", strings.cmpTableLabel || "Comparison table");
  window.__updateCmpFades?.();
  for (const node of document.querySelectorAll("[data-i18n]")) {
    if (Object.hasOwn(strings, node.dataset.i18n)) {
      node.textContent = strings[node.dataset.i18n];
    }
  }
  for (const node of document.querySelectorAll("[data-i18n-rich]")) {
    if (Object.hasOwn(strings, node.dataset.i18nRich)) {
      renderRichText(node, strings[node.dataset.i18nRich]);
    }
  }
  for (const image of document.querySelectorAll("[data-alt]")) {
    if (Object.hasOwn(strings, image.dataset.alt)) {
      image.alt = strings[image.dataset.alt];
    }
  }
  for (const link of document.querySelectorAll(".readme")) {
    link.href = link.href.replace(/README[^/]*$/, lang === "en" ? "README.md" : `README.${lang}.md`);
  }
  const dashboard = lang.startsWith("zh") ? "app-dashboard-zh" : lang === "ja" ? "app-dashboard-ja" : "app-dashboard";
  const deskPic = document.getElementById("desktop-shot");
  if (deskPic) {
    const srcEl = deskPic.querySelector("source");
    const imgEl = deskPic.querySelector("img");
    if (srcEl) srcEl.srcset = dashboard + "-dark.png";
    if (imgEl) {
      imgEl.dataset.themedLight = dashboard + "-light.png";
      imgEl.dataset.themedDark = dashboard + "-dark.png";
      imgEl.src = isDarkActive() ? dashboard + "-dark.png" : dashboard + "-light.png";
    }
  }
  syncThemedMedia();
  renderOsSelection();
  renderTrouble();
  renderMcpQuickStart();
  renderConsole();
  requestAnimationFrame(() => window.__updateCmpFades?.());
  try { localStorage.setItem(storageKey, lang); } catch { /* Storage may be disabled. */ }
}

function isDarkActive() {
  const root = document.documentElement;
  if (root.dataset.theme === "dark") return true;
  if (root.dataset.theme === "light") return false;
  return matchMedia("(prefers-color-scheme: dark)").matches;
}

function syncThemedMedia() {
  const dark = isDarkActive();
  for (const img of document.querySelectorAll("img[data-themed-dark]")) {
    const target = dark ? img.dataset.themedDark : img.dataset.themedLight;
    if (target) img.src = target;
    const pic = img.closest("picture");
    const source = pic && pic.querySelector("source");
    if (source) source.media = dark ? "all" : "not all";
  }
}

let saved;
try { saved = localStorage.getItem(storageKey); } catch { /* Use the URL or English. */ }
const initialLang = [url.searchParams.get("lang"), saved, navigator.language, (navigator.language || "").split("-")[0], "en"]
  .find(lang => lang && Object.hasOwn(translations, lang)) || "en";
setDeviceMode(detectInitialMode());
displayLanguage(initialLang);

document.getElementById("theme")?.addEventListener("click", () => {
  const root = document.documentElement;
  const dark = isDarkActive();
  root.dataset.theme = dark ? "light" : "dark";
  try { localStorage.setItem("magpie.theme", root.dataset.theme); } catch { /* Storage may be disabled. */ }
  syncThemedMedia();
});
matchMedia("(prefers-color-scheme: dark)").addEventListener?.("change", syncThemedMedia);

picker.addEventListener("change", () => {
  displayLanguage(picker.value);
  const current = new URL(location.href);
  current.searchParams.set("lang", picker.value);
  history.replaceState(null, "", current);
});

// Device tabs (click + keyboard ArrowLeft / ArrowRight)
const modeButtons = Array.from(document.querySelectorAll(".mode-btn"));
for (const btn of modeButtons) {
  btn.addEventListener("click", () => setDeviceMode(btn.dataset.mode));
  btn.addEventListener("keydown", (e) => {
    if (e.key === "ArrowRight" || e.key === "ArrowLeft") {
      e.preventDefault();
      const next = modeButtons[(modeButtons.indexOf(btn) + 1) % modeButtons.length];
      setDeviceMode(next.dataset.mode);
      next.focus();
    }
  });
}

// OS selector pills (manual desktop choice never gets snapped back)
for (const btn of document.querySelectorAll("[data-os]")) {
  btn.addEventListener("click", () => {
    selectedDesktopOs = btn.dataset.os;
    selectedOs = btn.dataset.os;
    renderOsSelection();
  });
}

// Hero primary CTA: when iOS points to #start, ensure Phone · Pair tab is active
document.getElementById("hero-dl-primary")?.addEventListener("click", () => {
  if (selectedOs === "ios") {
    setDeviceMode("phone");
  }
});

// Troubleshooting pills
for (const btn of document.querySelectorAll("[data-trouble]")) {
  btn.addEventListener("click", () => {
    selectedTrouble = btn.dataset.trouble;
    renderTrouble();
  });
}

// Phone fallback actions
const switchToDesktop = document.getElementById("switch-to-desktop");
if (switchToDesktop) {
  switchToDesktop.addEventListener("click", () => {
    setDeviceMode("desktop");
    document.getElementById("tab-desktop")?.focus();
  });
}

const copyDesktopLink = document.getElementById("copy-desktop-link");
if (copyDesktopLink) {
  copyDesktopLink.addEventListener("click", async () => {
    const label = copyDesktopLink.querySelector("[data-i18n]");
    try {
      await navigator.clipboard.writeText(RELEASE_TAG_URL);
      if (label) label.textContent = translations[currentLang].copiedLink;
      setTimeout(() => { if (label) label.textContent = translations[currentLang].copyReleaseLink; }, 1800);
    } catch {
      window.open(RELEASE_TAG_URL, "_blank", "noopener");
    }
  });
}

const copyButton = document.querySelector("#copy");
copyButton?.addEventListener("click", async () => {
  const command = document.getElementById("install-cmd").textContent;
  const label = copyButton.querySelector("[data-i18n]");
  try {
    await navigator.clipboard.writeText(command);
    label.textContent = translations[currentLang].copied;
    setTimeout(() => { label.textContent = translations[currentLang].copyInstall; }, 1800);
  } catch {
    location.hash = "install";
  }
});

// Interactive stage (100% local in-memory simulation; zero network calls)
function fill(text, vars) {
  return String(text).replace(/[{](\w+)[}]/g, (_, k) => (vars && k in vars ? vars[k] : ""));
}
function consolePush(kind, code, path, key, vars) {
  consoleState.log.unshift({ kind, code, path, key, vars });
  consoleState.log.length = Math.min(consoleState.log.length, 4);
}
function setCmd(text) {
  consoleState.cmd = text;
  const el = document.getElementById("c-cmd");
  if (el) { el.classList.remove("flash"); void el.offsetWidth; el.classList.add("flash"); }
}
function providerOf(route) {
  if (route.startsWith("group/sub-hybrid")) return POOL[consoleState.live].split("/")[0];
  if (route.startsWith("group/")) return "deepseek";
  return route.split("/")[0];
}
function consoleRequest(repeat, agentId) {
  consoleState.status503 = false;
  const a = AGENTS.find((x) => x.id === agentId) || AGENTS[repeat ? 0 : consoleState.next++ % 2];
  const route = consoleState.routes[a.id];
  consoleState.hot = a.id;
  if (consoleState.paused) { consolePush("block", "503", a.path, "cLogPaused"); return renderConsole(); }
  if (repeat) { consolePush("block", "400", a.path, "cLogDup"); return renderConsole(); }
  if (consoleState.used >= CONSOLE_BUDGET) { consolePush("block", "400", a.path, "cLogBudget"); return renderConsole(); }
  consoleState.used += 1;
  const provider = providerOf(route);
  if (provider in consoleState.tokens) consoleState.tokens[provider] += 24;
  const upstreamProto = provider === "anthropic" ? "anthropic" : provider === "gemini" ? "gemini" : "openai";
  if (a.proto !== upstreamProto && a.proto !== "gemini") {
    consolePush("route", "200", a.path, "cLogBridged", { from: a.proto === "openai" ? "OpenAI" : "Anthropic", to: upstreamProto === "openai" ? "OpenAI" : "Anthropic" });
  } else {
    consolePush("ok", "200", a.path, "cLogRouted", { route: route.startsWith("group/") ? POOL[consoleState.live] : route });
  }
  renderConsole();
}
function failover() {
  consoleState.status503 = false;
  const from = POOL[consoleState.live];
  consoleState.limited[consoleState.live] = true;
  consoleState.live = Math.min(consoleState.live + 1, POOL.length - 1);
  consoleState.routes.claude = "group/sub-hybrid";
  consolePush("block", "429", from.split("/")[0], "cLogLimited");
  consolePush("route", "200", "POST /v1/messages", "cLogFailover", { to: POOL[consoleState.live] });
  consoleState.tokens[POOL[consoleState.live].split("/")[0]] += 24;
  consoleState.hot = "claude";
  setCmd("magpie-rust claude group/sub-hybrid");
  renderConsole();
}
async function runNoReplay503() {
  const runId = cancelActiveSim();
  consoleState.paused = false;
  consoleState.live = 0;
  consoleState.limited = {};
  consoleState.status503 = true;
  consoleState.activeScene = "no503";
  consoleState.log = [];
  consoleState.routes.claude = "group/sub-hybrid";
  consoleState.hot = "claude";
  setCmd("magpie-rust status  # 503 POST not replayed");
  renderConsole();
  const ok1 = await animatePacketAlong("w-in", "#475569", 340);
  if (!ok1 || runId !== simRunId || consoleState.paused) return;
  const ok2 = await animatePacketAlong("w-p0", "#B91C1C", 400);
  if (!ok2 || runId !== simRunId || consoleState.paused) return;
  consolePush("gate", "SKIP", "x-magpie-failover-skipped", "cLog503Skip");
  consolePush("block", "503", "POST /v1/messages", "cLog503Client");
  renderConsole();
}
function renderFlowSvg() {
  const stage = document.getElementById("live-demo");
  if (stage) stage.classList.toggle("is-paused", consoleState.paused);
  const activeAgent = AGENTS.find((x) => x.id === (consoleState.hot || "claude")) || AGENTS[0];
  const aName = document.getElementById("flow-agent-name");
  const aPath = document.getElementById("flow-agent-path");
  const aRoute = document.getElementById("flow-agent-route");
  const hubTag = document.getElementById("flow-hub-tag");
  if (aName) aName.textContent = activeAgent.name;
  if (aPath) aPath.textContent = activeAgent.path.replace(/^POST\s+/, "");
  if (aRoute) aRoute.textContent = consoleState.routes[activeAgent.id] || "group/sub-hybrid";
  if (hubTag) {
    hubTag.textContent = consoleState.paused
      ? "503 paused"
      : consoleState.status503
        ? "503 → no replay"
        : Object.keys(consoleState.limited).length
          ? "429 → hopped"
          : "429 hop · 503 stop";
  }

  POOL.forEach((_, i) => {
    const node = document.getElementById("p-node-" + i);
    const badge = document.getElementById("p-badge-" + i);
    const wire = document.getElementById("w-p" + i);
    if (!node || !badge || !wire) return;
    node.classList.remove("is-err", "is-ok", "is-live");
    wire.classList.remove("wire-err", "wire-ok");
    if (consoleState.status503) {
      if (i === 0) {
        node.classList.add("is-err");
        wire.classList.add("wire-err");
        badge.textContent = "503";
      } else {
        badge.textContent = "0 REQ";
      }
      return;
    }
    if (consoleState.limited[i]) {
      node.classList.add("is-err");
      wire.classList.add("wire-err");
      badge.textContent = "429";
    } else if (i === consoleState.live) {
      const hopped = Object.keys(consoleState.limited).length > 0;
      node.classList.add(hopped ? "is-ok" : "is-live");
      wire.classList.add("wire-ok");
      badge.textContent = hopped ? "200" : "LIVE";
    } else {
      badge.textContent = "READY";
    }
  });
}

let activeAnimId = 0;
let simRunId = 0;
let autoLoopTimer = null;
let autoLoopKickoffTimer = null;

function stopAutoLoop() {
  if (autoLoopKickoffTimer) { clearTimeout(autoLoopKickoffTimer); autoLoopKickoffTimer = null; }
  if (autoLoopTimer) { clearInterval(autoLoopTimer); autoLoopTimer = null; }
}

function cancelActiveSim(keepAutoLoop = false) {
  simRunId += 1;
  activeAnimId += 1;
  if (!keepAutoLoop) stopAutoLoop();
  const pkt = document.getElementById("flow-pkt");
  if (pkt) pkt.setAttribute("opacity", "0");
  return simRunId;
}

function animatePacketAlong(pathId, color, durationMs) {
  const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const pkt = document.getElementById("flow-pkt");
  const path = document.getElementById(pathId);
  if (!pkt || !path || consoleState.paused) return Promise.resolve(false);
  if (reduced) return Promise.resolve(true);
  const token = ++activeAnimId;
  const len = path.getTotalLength();
  pkt.setAttribute("fill", color);
  pkt.setAttribute("opacity", "1");
  return new Promise((resolve) => {
    const start = performance.now();
    function step(now) {
      if (token !== activeAnimId) {
        return resolve(false);
      }
      if (consoleState.paused) {
        pkt.setAttribute("opacity", "0");
        return resolve(false);
      }
      const p = Math.min(1, (now - start) / durationMs);
      const ease = p < .5 ? 2 * p * p : 1 - Math.pow(-2 * p + 2, 2) / 2;
      const pt = path.getPointAtLength(ease * len);
      pkt.setAttribute("cx", pt.x.toFixed(1));
      pkt.setAttribute("cy", pt.y.toFixed(1));
      if (p < 1) requestAnimationFrame(step);
      else { pkt.setAttribute("opacity", "0"); resolve(true); }
    }
    requestAnimationFrame(step);
  });
}

async function runFailoverSequence(isAuto) {
  if (consoleState.paused) return;
  const runId = cancelActiveSim(isAuto);
  consoleState.status503 = false;
  if (!isAuto) consoleState.activeScene = "failover";
  consoleState.log = [];
  if (consoleState.live >= POOL.length - 1) {
    consoleState.live = 0;
    consoleState.limited = {};
  }
  renderConsole();
  const failIdx = consoleState.live;
  const nextIdx = Math.min(failIdx + 1, POOL.length - 1);
  const ok1 = await animatePacketAlong("w-in", "#475569", 380);
  if (!ok1 || runId !== simRunId || consoleState.paused) return;
  const ok2 = await animatePacketAlong("w-p" + failIdx, "#B91C1C", 420);
  if (!ok2 || runId !== simRunId || consoleState.paused) return;
  failover();
  await animatePacketAlong("w-p" + nextIdx, "#0F6B4A", 500);
}

function startAutoLoop() {
  if (matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  stopAutoLoop();
  autoLoopKickoffTimer = setTimeout(() => {
    autoLoopKickoffTimer = null;
    if (!consoleState.paused && autoLoopTimer) runFailoverSequence(true);
  }, 950);
  autoLoopTimer = setInterval(() => {
    if (document.hidden || consoleState.paused) return;
    if (consoleState.live >= 1) {
      consoleState.live = 0;
      consoleState.limited = {};
      renderConsole();
    }
    runFailoverSequence(true);
  }, 5200);
}

function renderConsole() {
  const strings = translations[currentLang];
  const state = document.getElementById("c-state");
  if (!state) return;
  state.textContent = consoleState.paused ? strings.cPaused : strings.cRunning;
  state.classList.toggle("paused", consoleState.paused);
  const breaker = document.getElementById("c-pause");
  breaker.setAttribute("aria-pressed", String(consoleState.paused));
  breaker.setAttribute("aria-label", consoleState.paused ? strings.cResume : strings.cPause);
  document.getElementById("c-breaker-word").textContent = consoleState.paused ? "RESUME" : "PAUSE";
  document.getElementById("p-island").classList.toggle("alert", consoleState.paused);
  const phoneState = document.getElementById("p-state");
  phoneState.textContent = consoleState.paused ? "PAUSED · 503" : "ACTIVE";
  phoneState.classList.toggle("paused", consoleState.paused);
  document.getElementById("c-cmd-text").textContent = consoleState.cmd;

  renderFlowSvg();

  const agents = document.getElementById("c-agents");
  agents.textContent = "";
  for (const a of AGENTS) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "agent" + (consoleState.hot === a.id ? " hot" : "");
    btn.dataset.agent = a.id;
    const name = document.createElement("span");
    name.textContent = a.name;
    const route = document.createElement("code");
    route.textContent = consoleState.routes[a.id];
    btn.append(name, route);
    agents.append(btn);
  }
  for (const btn of document.querySelectorAll("[data-profile]")) {
    btn.setAttribute("aria-pressed", String(btn.dataset.profile === consoleState.profile));
  }
  for (const b of document.querySelectorAll("[data-scene]")) {
    b.setAttribute("aria-pressed", String(b.dataset.scene === consoleState.activeScene));
  }
  const quota = document.getElementById("c-quota");
  quota.textContent = "";
  const max = Math.max(...Object.values(consoleState.tokens), 1);
  for (const [name, value] of Object.entries(consoleState.tokens)) {
    const row = document.createElement("div");
    row.className = "q";
    const n = document.createElement("span");
    n.textContent = name;
    const bar = document.createElement("div");
    bar.className = "bar";
    const fillEl = document.createElement("i");
    fillEl.style.width = Math.round((value / max) * 100) + "%";
    bar.append(fillEl);
    const v = document.createElement("span");
    v.textContent = value + "k";
    row.append(n, bar, v);
    quota.append(row);
  }
  const meter = document.getElementById("c-meter");
  meter.textContent = "";
  for (let i = 0; i < CONSOLE_BUDGET; i++) {
    const seg = document.createElement("i");
    if (i < consoleState.used) seg.className = consoleState.used >= CONSOLE_BUDGET ? "full" : consoleState.used >= 6 ? "warn" : "on";
    meter.append(seg);
  }
  document.getElementById("c-budget").textContent = consoleState.used + " / " + CONSOLE_BUDGET;
  const log = document.getElementById("c-log");
  log.textContent = "";
  for (const item of consoleState.log) {
    const li = document.createElement("li");
    const code = document.createElement("span");
    code.className = "code " + item.kind;
    code.textContent = item.code;
    const path = document.createElement("code");
    path.textContent = item.path;
    const detail = document.createElement("span");
    detail.className = "detail";
    detail.textContent = fill(strings[item.key], item.vars);
    li.append(code, path, detail);
    log.append(li);
  }
}

document.getElementById("c-sim429")?.addEventListener("click", () => {
  consoleState.paused = false;
  runFailoverSequence(false);
});
document.getElementById("c-sim503")?.addEventListener("click", () => {
  runNoReplay503();
});
document.getElementById("c-agents")?.addEventListener("click", (event) => {
  const btn = event.target.closest("[data-agent]");
  if (!btn) return;
  cancelActiveSim();
  consoleState.status503 = false;
  consoleState.activeScene = null;
  const id = btn.dataset.agent;
  const next = CHOICES[(CHOICES.indexOf(consoleState.routes[id]) + 1) % CHOICES.length];
  consoleState.routes[id] = next;
  consoleState.hot = id;
  setCmd("magpie-rust " + id + " " + next);
  consolePush("gate", "USE", id, "cLogBind", { route: next });
  renderConsole();
});
for (const btn of document.querySelectorAll("[data-profile]")) {
  btn.addEventListener("click", () => {
    cancelActiveSim();
    consoleState.status503 = false;
    consoleState.activeScene = null;
    consoleState.profile = btn.dataset.profile;
    consoleState.routes = { ...PROFILES[consoleState.profile] };
    setCmd("magpie-rust use " + consoleState.profile);
    consolePush("gate", "USE", consoleState.profile, "cLogProfile", { profile: consoleState.profile });
    renderConsole();
  });
}
document.getElementById("c-send")?.addEventListener("click", () => {
  const runId = cancelActiveSim();
  consoleState.activeScene = null;
  consoleRequest(false);
  if (!consoleState.paused) {
    animatePacketAlong("w-in", "#475569", 300).then((ok) => {
      if (ok && runId === simRunId && !consoleState.paused) {
        animatePacketAlong("w-p" + consoleState.live, "#0F6B4A", 380);
      }
    });
  }
});
document.getElementById("c-loop")?.addEventListener("click", () => {
  cancelActiveSim();
  consoleState.activeScene = "loop";
  consoleState.log = [];
  consoleRequest(false, "claude");
  if (!consoleState.paused) for (let i = 0; i < 3; i++) consoleRequest(true);
});
document.getElementById("c-pause")?.addEventListener("click", () => {
  cancelActiveSim();
  consoleState.paused = !consoleState.paused;
  consoleState.activeScene = consoleState.paused ? "pause" : null;
  setCmd(consoleState.paused ? "magpie-rust status  # gate: paused" : "magpie-rust status  # gate: active");
  consolePush("gate", "GATE", consoleState.paused ? "paused 1" : "active 0", consoleState.paused ? "cLogPauseOn" : "cLogResume");
  renderConsole();
});
document.getElementById("c-reset")?.addEventListener("click", () => {
  cancelActiveSim();
  consoleInit();
  consolePush("gate", "INIT", "127.0.0.1:8787", "cLogReset");
  renderConsole();
  startAutoLoop();
});
for (const btn of document.querySelectorAll("[data-scene]")) {
  btn.addEventListener("click", () => {
    const runId = cancelActiveSim();
    const scene = btn.dataset.scene;
    consoleState.paused = false;
    if (scene === "failover") {
      runFailoverSequence(false);
    } else if (scene === "no503") {
      runNoReplay503();
    } else if (scene === "bridge") {
      consoleState.status503 = false;
      consoleState.activeScene = "bridge";
      consoleState.log = [];
      consoleState.routes.codex = "anthropic/claude-opus-5-5";
      setCmd("magpie-rust codex anthropic/claude-opus-5-5");
      consoleRequest(false, "codex");
      animatePacketAlong("w-in", "#475569", 300).then((ok) => {
        if (ok && runId === simRunId && !consoleState.paused) {
          animatePacketAlong("w-p0", "#0F6B4A", 380);
        }
      });
    } else if (scene === "loop") {
      consoleState.activeScene = "loop";
      consoleState.log = [];
      setCmd("magpie-rust status");
      consoleRequest(false, "claude");
      for (let i = 0; i < 3; i++) consoleRequest(true);
    } else {
      consoleState.activeScene = "pause";
      consoleState.log = [];
      consoleState.paused = true;
      setCmd("magpie-rust status  # gate: paused");
      consolePush("gate", "GATE", "paused 1", "cLogPauseOn");
      consoleRequest(false, "codex");
    }
  });
}
consolePush("ok", "200", "POST /v1/messages", "cLogRouted", { route: POOL[0] });
renderConsole();
startAutoLoop();

// Live GitHub Star count (10-minute localStorage cache, graceful fallback)
(function loadGitHubStars() {
  const els = document.querySelectorAll("[data-gh-stars]");
  if (!els.length) return;
  const CACHE_KEY = "magpie.stars.v1";
  const CACHE_TTL_MS = 10 * 60 * 1000;
  const apply = (n) => {
    const fmt = n >= 1000 ? (n / 1000).toFixed(1).replace(/\.0$/, "") + "k" : String(n);
    for (const el of els) {
      el.textContent = fmt;
      el.hidden = false;
    }
  };
  const fallback = () => {
    for (const el of els) {
      el.textContent = "";
      el.hidden = true;
    }
  };
  try {
    const raw = localStorage.getItem(CACHE_KEY);
    if (raw) {
      const parsed = JSON.parse(raw);
      if (
        parsed &&
        typeof parsed.count === "number" &&
        Number.isFinite(parsed.count) &&
        typeof parsed.ts === "number" &&
        Date.now() - parsed.ts < CACHE_TTL_MS
      ) {
        apply(parsed.count);
        return;
      }
    }
  } catch {}
  fetch("https://api.github.com/repos/wnzai/magpie-rust", {
    headers: { Accept: "application/vnd.github+json" },
  })
    .then((r) => (r.ok ? r.json() : null))
    .then((d) => {
      if (d && typeof d.stargazers_count === "number") {
        apply(d.stargazers_count);
        try {
          localStorage.setItem(
            CACHE_KEY,
            JSON.stringify({ count: d.stargazers_count, ts: Date.now() })
          );
        } catch {}
      } else {
        fallback();
      }
    })
    .catch(() => {
      fallback();
    });
})();

// Scroll-reveal (respects prefers-reduced-motion)
(function initMotion() {
  const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const reveals = document.querySelectorAll(".reveal");
  if (reduced || !("IntersectionObserver" in window)) {
    for (const el of reveals) el.classList.add("in");
    return;
  }
  const revObs = new IntersectionObserver((entries) => {
    for (const e of entries) {
      if (e.isIntersecting) { e.target.classList.add("in"); revObs.unobserve(e.target); }
    }
  }, { rootMargin: "0px 0px -6% 0px", threshold: 0.04 });
  for (const el of reveals) revObs.observe(el);
})();

document.getElementById("copy-agent")?.addEventListener("click", async (event) => {
  const label = event.currentTarget.querySelector("[data-i18n]");
  try {
    await navigator.clipboard.writeText(document.getElementById("agent-text").textContent);
    label.textContent = translations[currentLang].copied;
    setTimeout(() => { label.textContent = translations[currentLang].copyPrompt; }, 1800);
  } catch { /* Clipboard may be blocked; the text stays selectable. */ }
});

// Channel-aware upgrade command switcher (100% local in-memory)
(function initUpgradeSwitcher() {
  const UPGRADE_COMMANDS = {
    homebrew: "brew update && brew upgrade wnzai/tap/magpie-rust",
    script: "curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.13/scripts/install.sh | sh -s -- v0.14.13",
    desktop: "curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.14.13/scripts/install.sh | sh -s -- --desktop v0.14.13",
    cargo: "cargo install --locked --git https://github.com/wnzai/magpie-rust --tag v0.14.13",
    windows: "magpie-rust update"
  };
  const buttons = Array.from(document.querySelectorAll("[data-upgrade-channel]"));
  const codeEl = document.getElementById("upgrade-cmd-code");
  const copyBtn = document.getElementById("copy-upgrade-cmd");
  if (!buttons.length || !codeEl) return;
  for (const btn of buttons) {
    btn.addEventListener("click", () => {
      const ch = btn.dataset.upgradeChannel;
      if (!Object.hasOwn(UPGRADE_COMMANDS, ch)) return;
      codeEl.textContent = UPGRADE_COMMANDS[ch];
      for (const b of buttons) b.setAttribute("aria-pressed", String(b === btn));
    });
  }
  if (detectedOs === "win") {
    buttons.find(button => button.dataset.upgradeChannel === "windows").click();
  }
  copyBtn?.addEventListener("click", async () => {
    const label = copyBtn.querySelector("[data-i18n]");
    try {
      await navigator.clipboard.writeText(codeEl.textContent);
      if (label) label.textContent = translations[currentLang].copied;
      setTimeout(() => { if (label) label.textContent = translations[currentLang].copyInstall; }, 1800);
    } catch { /* Clipboard may be blocked; text stays selectable. */ }
  });
})();

(function initCmpScrollFades() {
  const wrap = document.getElementById("cmp-wrap");
  const scroller = document.getElementById("cmp-scroll");
  if (!wrap || !scroller) return;
  const update = () => {
    const maxScroll = scroller.scrollWidth - scroller.clientWidth;
    const isScrollable = scroller.scrollWidth > scroller.clientWidth + 1;
    const left = scroller.scrollLeft;
    wrap.classList.toggle("is-scrollable", isScrollable);
    wrap.classList.toggle("can-scroll-left", maxScroll > 2 && left > 2);
    wrap.classList.toggle("can-scroll-right", maxScroll > 2 && left < maxScroll - 2);
    const firstTh = scroller.querySelector("th:first-child");
    if (firstTh) {
      wrap.style.setProperty("--cmp-sticky-w", `${Math.round(firstTh.getBoundingClientRect().width)}px`);
    }
  };
  scroller.addEventListener("scroll", update, { passive: true });
  window.addEventListener("resize", update, { passive: true });
  if ("ResizeObserver" in window) {
    const ro = new ResizeObserver(update);
    ro.observe(scroller);
    const tbl = scroller.querySelector(".cmp-table");
    if (tbl) ro.observe(tbl);
  }
  window.__updateCmpFades = update;
  update();
})();

// Local plugins & MCP quick-start controls (100% static in-memory; zero local/network access)
(function initMcpQuickStart() {
  const buttons = Array.from(document.querySelectorAll("[data-mcp-client]"));
  for (const btn of buttons) {
    btn.addEventListener("click", () => {
      const id = btn.dataset.mcpClient;
      if (!Object.hasOwn(MCP_CLIENT_CONFIGS, id)) return;
      selectedMcpClient = id;
      renderMcpQuickStart();
    });
  }
  const copyPairs = [
    ["copy-mcp-register", "mcp-cmd-register"],
    ["copy-mcp-preview", "mcp-cmd-preview"],
    ["copy-mcp-connect", "mcp-cmd-connect"],
    ["copy-mcp-status", "mcp-cmd-status"],
    ["copy-mcp-check", "mcp-cmd-check"],
    ["copy-mcp-disconnect", "mcp-cmd-disconnect"],
    ["copy-plugin-inspect", "plugin-cmd-inspect"],
    ["copy-plugin-trust", "plugin-cmd-trust"],
    ["copy-plugin-enable", "plugin-cmd-enable"],
    ["copy-plugin-update", "plugin-cmd-update"],
    ["copy-plugin-rollback", "plugin-cmd-rollback"],
    ["copy-plugin-disable", "plugin-cmd-disable"]
  ];
  for (const [btnId, codeId] of copyPairs) {
    const btn = document.getElementById(btnId);
    const code = document.getElementById(codeId);
    if (!btn || !code) continue;
    btn.addEventListener("click", async () => {
      const label = btn.querySelector("[data-i18n]");
      const labelKey = label && label.dataset.i18n;
      try {
        await navigator.clipboard.writeText(code.textContent);
        if (label) label.textContent = translations[currentLang].copied;
        setTimeout(() => {
          if (label && labelKey && Object.hasOwn(translations[currentLang], labelKey)) {
            label.textContent = translations[currentLang][labelKey];
          }
        }, 1800);
      } catch { /* Clipboard may be blocked; text stays selectable. */ }
    });
  }
  renderMcpQuickStart();
})();
