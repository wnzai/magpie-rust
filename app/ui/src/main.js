import { createBridge } from "./bridge.js";
import { buildQuotaCsv, bytes, clock, countdown, ms, percent, relativeExpiry, uptime, usd } from "./format.js";
import { LOCALES, languageNames, initialLocale, saveLocale, translate } from "./i18n.js";
import { createLiveFeed, createLiveState, renderLiveCard } from "./live.js";
import { snippets } from "./snippets.js";

const THEME_STORAGE_KEY = "magpie-rust.theme";
const SAFE_PLAN_RE = /^[a-z0-9][a-z0-9_-]{0,15}$/i;
const SAFE_OAUTH_PROVIDER_RE = /^(codex|claude|gemini)$/i;
const MCP_CLIENTS = ["claude", "codex", "opencode", "gemini", "cursor", "openwork"];
const MCP_CLIENT_LABELS = {
  claude: "Claude",
  codex: "Codex",
  opencode: "OpenCode",
  gemini: "Gemini",
  cursor: "Cursor",
  openwork: "OpenWork",
};
const NO_AUTOFILL_ATTRS = 'autocomplete="off" data-1p-ignore="true" data-lpignore="true" spellcheck="false"';
const PROVIDER_PRESETS = [
  { id: "anthropic", name: "Anthropic", abbr: "A", url: "https://api.anthropic.com", model: "claude-sonnet-4-6" },
  { id: "openai", name: "OpenAI", abbr: "O", url: "https://api.openai.com", model: "gpt-5.5" },
  { id: "gemini", name: "Gemini", abbr: "G", url: "https://generativelanguage.googleapis.com", model: "gemini-2.5-pro" },
  { id: "openrouter", name: "OpenRouter", abbr: "R", url: "https://openrouter.ai/api", model: "anthropic/claude-sonnet-4" },
  { id: "deepseek", name: "DeepSeek", abbr: "D", url: "https://api.deepseek.com", model: "deepseek-v4" },
  { id: "kimi", name: "Kimi", abbr: "K", url: "https://api.moonshot.cn", model: "kimi-k2.5" },
  { id: "glm", name: "GLM", abbr: "Z", url: "https://open.bigmodel.cn/api/paas", model: "glm-4.7" },
  { id: "ollama", name: "Ollama", abbr: "L", url: "http://127.0.0.1:11434", model: "qwen3-coder" },
];
const SAFE_EXT_ERROR_KEYS = new Set([
  "extCliUnavailable",
  "extConfigError",
  "extMcpIntegrityError",
  "extMcpLockError",
  "extMcpReadError",
  "extMcpUnknown",
  "extMcpChanged",
  "extPluginChanged",
  "extPluginUnknown",
  "extPluginStateError",
  "extInvalidName",
  "extInvalidRequest",
  "extUnsupported",
  "extParseError",
  "extActionFailed",
]);
const SAFE_PROBE_WHY = new Set([
  "notfound",
  "start",
  "exited",
  "timeout",
  "refused",
  "auth",
  "http",
  "protocol",
]);
const PROBE_DETAIL_KEYS = {
  plugin_disabled: "extProbeDetailPluginDisabled",
  plugin_unregistered: "extProbeDetailPluginUnregistered",
  plugin_changed: "extProbeDetailPluginChanged",
  bun_unavailable: "extProbeDetailBunUnavailable",
  plugin_host_missing: "extHostMissing",
  plugin_host_mismatch: "extHostMismatch",
};
const SAFE_PROTOCOL_RE = /^[0-9A-Za-z._-]{1,32}$/;
const SAFE_DIGEST_PREFIX_RE = /^[0-9a-f]{6,16}$/i;
const SAFE_LOOPBACK_RE = /^http:\/\/(127\.0\.0\.1|\[::1\]):[1-9]\d{0,4}$/;
const SAFE_PACKAGE_RE = /^(?:@[A-Za-z0-9][A-Za-z0-9._-]{0,31}\/)?[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/;
const SAFE_VERSION_RE = /^[A-Za-z0-9][A-Za-z0-9._+-]{0,31}$/;
const SAFE_ENTRY_RE = /^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/;

function safePackage(val) {
  if (typeof val !== "string") return null;
  const s = val.trim();
  if (!s || s.length > 64 || s.includes("..") || s.startsWith("sk-") || s.startsWith("mgp_") || !SAFE_PACKAGE_RE.test(s)) return null;
  return s;
}

function safeVersion(val) {
  if (typeof val !== "string") return null;
  const s = val.trim();
  if (!s || s.includes("..") || s.startsWith("sk-") || s.startsWith("mgp_") || !SAFE_VERSION_RE.test(s)) return null;
  return s;
}

function safeEntry(val) {
  if (typeof val !== "string") return null;
  const s = val.trim();
  if (!s || s.includes("..") || s.startsWith("sk-") || s.startsWith("mgp_") || !SAFE_ENTRY_RE.test(s)) return null;
  return s;
}

const CHANNEL_KEYS = {
  homebrew: "channelHomebrew",
  cargo: "channelCargo",
  "install-script": "channelInstallScript",
  "windows-zip": "channelWindowsZip",
  "desktop-macos": "channelDesktopMacos",
  "desktop-windows": "channelDesktopWindows",
  "desktop-linux": "channelDesktopLinux",
};

function safePlan(plan) {
  if (typeof plan !== "string") return null;
  const trimmed = plan.trim();
  return SAFE_PLAN_RE.test(trimmed) ? trimmed : null;
}

function safeOAuthProvider(provider) {
  if (typeof provider !== "string") return null;
  const trimmed = provider.trim().toLowerCase();
  return SAFE_OAUTH_PROVIDER_RE.test(trimmed) ? trimmed : null;
}

function isDarkTheme(theme) {
  if (theme === "dark") return true;
  if (theme === "light") return false;
  return Boolean(globalThis.matchMedia?.("(prefers-color-scheme: dark)")?.matches);
}

const SETTINGS = [
  ["max_request_bytes", "maxRequestBytes", 1048576, true],
  ["max_task_requests", "maxTaskRequests", 32, false],
  ["max_task_input_bytes", "maxTaskInputBytes", 8388608, true],
  ["duplicate_window_ms", "duplicateWindowMs", 2000, false],
  ["max_identical_requests", "maxIdenticalRequests", 3, false],
  ["max_attempts", "maxAttempts", 1, false],
  ["retries", "retries", 0, false],
];

export function escapeHtml(text) {
  return String(text ?? "").replace(/[&<>"'`]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;", "`": "&#96;" })[c]);
}

const escape = escapeHtml;

function isShieldFlag(flag) {
  return ["loop_blocked", "budget_blocked", "duplicate_request", "task_requests_exceeded", "task_input_bytes_exceeded"].includes(flag);
}

export function mergeTasks(list = []) {
  const map = new Map();
  for (const task of list) {
    if (!task || typeof task !== "object") continue;
    const id = String(task.id ?? "");
    const existing = map.get(id);
    const reqUsed = Number(task.requests?.used ?? 0) || 0;
    const reqLimit = Number(task.requests?.limit ?? 0) || 0;
    const bytesUsed = Number(task.input_bytes?.used ?? 0) || 0;
    const bytesLimit = Number(task.input_bytes?.limit ?? 0) || 0;
    const inTok = Number(task.model_tokens?.input ?? 0) || 0;
    const outTok = Number(task.model_tokens?.output ?? 0) || 0;
    const totTok = task.total_tokens != null ? Number(task.total_tokens) : inTok + outTok;
    const cacheRd = Number(task.cache_read_tokens ?? 0) || 0;
    const costUsd = Number(task.cost_usd ?? 0) || 0;
    if (!existing) {
      map.set(id, {
        ...task,
        count: 1,
        requests: {
          used: reqUsed,
          limit: reqLimit,
          remaining: Math.max(0, reqLimit - reqUsed),
        },
        input_bytes: {
          used: bytesUsed,
          limit: bytesLimit,
          remaining: Math.max(0, bytesLimit - bytesUsed),
        },
        model_tokens: { input: inTok, output: outTok, total: task.model_tokens?.total ?? null },
        total_tokens: totTok,
        cache_read_tokens: cacheRd,
        cost_usd: costUsd,
      });
    } else {
      existing.count += 1;
      existing.requests.used += reqUsed;
      existing.requests.limit = Math.max(existing.requests.limit, reqLimit);
      existing.requests.remaining = Math.max(0, existing.requests.limit - existing.requests.used);
      existing.input_bytes.used += bytesUsed;
      existing.input_bytes.limit = Math.max(existing.input_bytes.limit, bytesLimit);
      existing.input_bytes.remaining = Math.max(0, existing.input_bytes.limit - existing.input_bytes.used);
      existing.model_tokens.input += inTok;
      existing.model_tokens.output += outTok;
      existing.total_tokens += totTok;
      existing.cache_read_tokens += cacheRd;
      existing.cost_usd += costUsd;
    }
  }
  return [...map.values()];
}

export function formatAccountLabel(rawKey, knownProviders, t) {
  const raw = String(rawKey ?? "");
  const match = /^(.*?) \(([^()]*)\)$/.exec(raw);
  const candidate = match ? match[1] : raw;
  const isKnown = Boolean(candidate && knownProviders.has(candidate));
  const provider = isKnown ? candidate : "";
  const account = match ? match[2].trim() : "";
  const keyFmt = /^key([1-9][0-9]*)\/([1-9][0-9]*)$/i.exec(account);
  const shortFmt = /^K([1-9][0-9]*)$/.exec(account);
  const trustedSlot = keyFmt && Number(keyFmt[1]) <= Number(keyFmt[2])
    ? `${t("keySlot")} ${Number(keyFmt[1])}/${Number(keyFmt[2])}`
    : shortFmt
      ? `${t("keySlot")} ${Number(shortFmt[1])}`
      : null;
  if (!provider) return t("unslottedAccount");
  if (!match) return `${provider} · ${t("defaultAccount")}`;
  return `${provider} · ${trustedSlot ?? t("unslottedAccount")}`;
}

export function createApp(root, { bridge = createBridge(), storage = globalThis.localStorage, languages, pollMs = 1000, autoCheckUpdates = true } = {}) {
  const savedTheme = storage?.getItem?.(THEME_STORAGE_KEY);
  const liveState = createLiveState();
  const app = {
    locale: initialLocale(storage, languages),
    theme: savedTheme === "light" || savedTheme === "dark" ? savedTheme : null,
    tab: "dashboard",
    setup: null,
    gateway: { running: false, address: null, error: null },
    status: null,
    offlineProviders: null,
    editor: null,
    providerNotice: null,
    clients: {},
    diagnostics: null,
    manual: false,
    diagOpen: false,
    wizardAdvOpen: false,
    notice: null,
    update: null,
    updateChecking: false,
    updateDismissed: false,
    quotaWindow: "all",
    quotaDim: "provider",
    errorsOnly: false,
    traceFilter: "all",
    traceSearch: "",
    traceExpanded: false,
    providerSearch: "",
    providerExpanded: false,
    agentCliOpen: false,
    wizardPreset: "anthropic",
    wizardImportOpen: false,
    sseState: "idle",
    sseFeed: null,
    sseUrl: null,
    ext: {
      loaded: false,
      loading: false,
      data: null,
      snapshotError: null,
      mcpActionError: null,
      pluginActionError: null,
      clientFilter: "all",
      query: "",
      guideClient: "codex",
      guideOpen: false,
      confirm: null,
      probing: null,
      probes: {},
      probeError: null,
      probeUnsupported: false,
      busyTarget: null,
    },
    settingsDraft: null,
    skipDraftCapture: false,
    busy: false,
    timer: null,
    pollIntervalMs: pollMs,
  };
  const t = (key, vars) => translate(app.locale, key, vars);

  function extErrorText(err) {
    const key = String(err ?? "");
    return SAFE_EXT_ERROR_KEYS.has(key) ? t(key) : t("extActionFailed");
  }

  function clientLabel(id) {
    return MCP_CLIENT_LABELS[id] ?? id;
  }

  function applyTheme() {
    const docEl = globalThis.document?.documentElement;
    if (!docEl) return;
    if (app.theme === "light" || app.theme === "dark") {
      docEl.dataset.theme = app.theme;
    } else {
      delete docEl.dataset.theme;
    }
  }
  applyTheme();

  function errorText(value) {
    const message = String(value);
    if (message.includes("configuration or backup changed")) return t("drift");
    if (message.includes("custom Codex provider")) return t("customProvider");
    if (message.startsWith("Magpie-Rust Desktop only listens")) return t("loopbackOnly");
    if (message.startsWith("magpie-rust did not report")) return t("startTimeout");
    if (message.startsWith("magpie-rust exited with ")) return t("exited", { status: message.slice("magpie-rust exited with ".length) });
    if (message.endsWith("is not an address like 127.0.0.1:8787")) return t("invalidAddress");
    if (message === "timed out after 3 s") return t("timeout");
    if (message.startsWith("cannot find a config directory")) return t("configPath");
    if (message.includes("drop the trailing /v1:")) return t("removeVersion");
    if (message.includes("is already in use, probably by another magpie-rust")) return t("addressBusy");
    for (const [prefix, key] of Object.entries({
      "cannot run ": "cannotRun",
      "cannot read ": "readError",
      "cannot write ": "writeError",
      "status request failed: ": "statusError",
      "bad status response: ": "invalidStatus",
    })) {
      if (message.startsWith(prefix)) return t(key, { detail: message.slice(prefix.length) });
    }
    return message;
  }

  function resetPollTimer(interval) {
    if (!pollMs) return;
    if (app.pollIntervalMs === interval && app.timer) return;
    app.pollIntervalMs = interval;
    clearInterval(app.timer);
    app.timer = setInterval(() => {
      if (app.setup?.configured && app.tab !== "settings" && app.tab !== "extensions" && !app.busy && !app.manual && !app.editor) refresh();
    }, interval);
  }

  function syncLiveFeed() {
    if (bridge.mock || !app.gateway.running || !app.gateway.address || typeof globalThis.EventSource !== "function") {
      if (app.sseFeed) {
        app.sseFeed.close();
        app.sseFeed = null;
        app.sseUrl = null;
        app.sseState = "idle";
      }
      return;
    }
    const url = `http://${app.gateway.address}/api/events?stream=true&live=1&limit=50`;
    if (app.sseUrl === url && app.sseFeed) return;
    if (app.sseFeed) app.sseFeed.close();
    app.sseUrl = url;
    app.sseFeed = createLiveFeed({
      url,
      onStart: (entry) => {
        liveState.upsert(entry);
        render(true);
      },
      onProgress: (entry) => {
        liveState.upsert(entry);
        render(true);
      },
      onEnd: (trace) => {
        if (trace?.inflight_id != null) liveState.remove(trace.inflight_id);
        if (app.status) {
          const list = Array.isArray(app.status.recent_requests) ? [...app.status.recent_requests] : [];
          const idx = list.findIndex((r) => r.seq === trace?.seq);
          if (idx >= 0) list[idx] = trace;
          else if (trace) {
            list.push(trace);
            if (list.length > 200) list.shift();
          }
          app.status.recent_requests = list;
        }
        render(true);
      },
      onStateChange: (state) => {
        app.sseState = state;
        if (pollMs) resetPollTimer(state === "connected" ? 5000 : pollMs);
      },
    });
  }

  function header() {
    const g = app.gateway;
    const state = app.busy ? t("starting") : g.running ? t("running", { address: g.address }) : t("stopped");
    const dark = isDarkTheme(app.theme);
    const brandIcon = app.theme
      ? `<img src="${dark ? "mark-dark.svg" : "mark.svg"}" alt="" width="24" height="24">`
      : `<picture><source media="(prefers-color-scheme: dark)" srcset="mark-dark.svg"><img src="mark.svg" alt="" width="24" height="24"></picture>`;
    return `
      <header class="bar">
        <div class="brand">${brandIcon}<span>${t("appName")}</span></div>
        <nav class="tabs" role="tablist">
          ${["dashboard", "setup", "extensions", "settings"].map((tab) => {
            const labelKey = tab === "dashboard" ? "tabDashboard" : tab === "setup" ? "tabSetup" : tab === "extensions" ? "tabExtensions" : "tabSettings";
            return `<button role="tab" data-tab="${tab}" aria-selected="${app.tab === tab}">${t(labelKey)}</button>`;
          }).join("")}
        </nav>
        <div class="controls">
          <span class="pill ${g.running ? "ok" : "off"}" data-testid="gateway-state">${escape(state)}</span>
          ${g.running && app.tab !== "extensions" ? `<button type="button" class="ghost" data-action="refresh" ${app.busy ? "disabled" : ""}>${t("refresh")}</button>` : ""}
          <button type="button" data-action="toggle" ${app.busy || !app.setup?.configured ? "disabled" : ""}>${g.running ? t("stop") : t("start")}</button>
          <button type="button" class="theme-btn" data-action="theme" aria-label="${escape(t("themeToggle"))}" aria-pressed="${dark}"><svg viewBox="0 0 16 16" aria-hidden="true"><path fill="currentColor" d="M8 1a7 7 0 1 0 0 14A7 7 0 0 0 8 1Zm0 1.5v11a5.5 5.5 0 0 1 0-11Z"/></svg></button>
          <label class="lang">${t("language")}
            <select data-action="locale">${LOCALES.map((l) => `<option value="${l}" ${l === app.locale ? "selected" : ""}>${languageNames[l]}</option>`).join("")}</select>
          </label>
        </div>
      </header>`;
  }

  function stepBar(st) {
    const providers = st?.providers ?? [];
    const readyProviders = providers.filter((p) => p.enabled && (p.api_key_configured || p.oauth?.configured));
    const step1 = readyProviders.length > 0;
    const routes = st?.agent_routes ?? {};
    const boundCount = AGENTS.filter(([id]) => Boolean(routes[id])).length;
    const step2 = boundCount > 0 && AGENTS.some(([id]) => Boolean(routes[id]) && (app.clients[id] !== false));
    const totals = st?.usage_ledger?.totals ?? {};
    const liveCount = liveState.list().length || Number(st?.in_flight ?? 0);
    const step3 = (totals.client_requests ?? totals.requests ?? 0) > 0 || (st?.recent_requests?.length ?? 0) > 0 || liveCount > 0;
    const allDone = step1 && step2 && step3;
    const item = (idx, done, active, label, meta = "") => `
      <span class="step-item ${done ? "done" : active ? "active" : ""}">
        <span class="step-num">${done ? "✓" : idx}</span>
        <span>${escape(label)}</span>
        ${meta ? `<span class="muted mono small">${escape(meta)}</span>` : ""}
      </span>`;
    return `<section class="step-bar ${allDone ? "compact" : ""}" data-testid="step-bar">
      ${item(1, step1, !step1, t("stepProviders"), step1 ? String(readyProviders.length) : "")}
      <span class="step-arrow" aria-hidden="true">→</span>
      ${item(2, step2, step1 && !step2, t("stepBind"), step2 ? `${boundCount}/${AGENTS.length}` : "")}
      <span class="step-arrow" aria-hidden="true">→</span>
      ${item(3, step3, step1 && step2 && !step3, t("stepChat"), liveCount > 0 ? t("stepActive", { n: liveCount }) : step3 ? t("stepReady") : "")}
    </section>`;
  }

  function wizard() {
    const s = app.setup ?? {};
    const preset = PROVIDER_PRESETS.find((p) => p.id === app.wizardPreset) ?? PROVIDER_PRESETS[0];
    const upstreamVal = s.upstream || preset.url;
    const modelVal = s.model || preset.model;
    return `
      ${stepBar(null)}
      <section class="card wizard" data-testid="wizard">
        <div>
          <h1>${t("wizardTitle")}</h1>
          <p class="muted">${t("wizardIntro")}</p>
        </div>
        <div>
          <div class="small muted" style="margin-bottom:.45rem">${t("wizardPresets")}</div>
          <div class="preset-grid">${PROVIDER_PRESETS.map((p) => `
            <button type="button" class="preset-chip ${app.wizardPreset === p.id ? "on" : ""}" data-wizard-preset="${p.id}">
              <span class="preset-badge">${escape(p.abbr)}</span>
              <span>${escape(p.name)}</span>
            </button>`).join("")}</div>
        </div>
        <form data-form="setup" autocomplete="off">
          <details class="wizard-advanced" data-drawer="wizard-advanced" ${app.wizardAdvOpen ? "open" : ""}>
            <summary>${t("wizardAdvanced")} <span class="muted mono small">(${escape(preset.url)} · ${escape(s.listen ?? "127.0.0.1:8787")})</span></summary>
            <div class="wizard-advanced-fields">
              <label>${t("upstreamUrl")}<input name="upstream" type="url" required ${NO_AUTOFILL_ATTRS} placeholder="https://api.anthropic.com" value="${escape(upstreamVal)}"></label>
              <div class="grid-form">
                <label>${t("model")}<input name="model" required ${NO_AUTOFILL_ATTRS} value="${escape(modelVal)}"></label>
                <label>${t("listenAddress")}<input name="listen" required ${NO_AUTOFILL_ATTRS} value="${escape(s.listen ?? "127.0.0.1:8787")}"></label>
              </div>
            </div>
          </details>
          <div style="display:flex;flex-wrap:wrap;gap:.55rem;align-items:center">
            <button class="primary" type="submit">${t("saveAndContinue")}</button>
            <button type="button" data-action="toggle-wizard-import">${t("wizardImportMagpie")}</button>
          </div>
        </form>
        ${app.wizardImportOpen ? `<div class="wizard-import">
          <span class="small muted">${t("wizardImportHint")}</span>
          <pre><code data-code="import-magpie">magpie-rust import-magpie --dry-run\nmagpie-rust import-magpie</code></pre>
          <div><button type="button" data-copy="import-magpie">${t("copy")}</button></div>
        </div>` : ""}
      </section>`;
  }

  function controls() {
    return `<section class="card controls-panel">
      <div class="links">${AGENTS.map(([id, name]) => {
        const on = app.clients[id];
        return `<div><strong>${name}</strong><span class="${on ? "ok" : "muted"}">${t(on ? "connected" : "disconnected")}</span>
          <button data-wire="${on ? "disconnect" : "connect"}" data-client="${id}" ${app.busy ? "disabled" : ""}>${t(on ? "disconnect" : "connect")}</button></div>`;
      }).join("")}</div>
      <button data-wire="doctor" ${app.busy ? "disabled" : ""}>${t("doctor")}</button>
      ${diagnosis()}
    </section>`;
  }

  function diagnosis() {
    const d = app.diagnostics;
    if (!d) return "";
    const listen = d.listen ?? app.setup.listen;
    const portLine = d.gateway_running
      ? t("running", { address: listen })
      : `${listen} · ${t(d.port_available ? "free" : "busy")}`;
    const regErr = d.registry_error ? `<p class="bad">${escape(d.registry_error)}</p>` : "";
    return `<p>${escape(portLine)}</p>${regErr}${servers(d.upstreams)}`;
  }

  function servers(list = []) {
    return list.map(u => `<div class="server"><code>${escape(u.url)}</code>
      <span class="${u.reachable === false ? "bad" : "muted"}">${escape(u.reachable ? t("connectTime", { ms: u.connect_ms }) : t(u.reachable === false ? "unreachable" : "unknown"))}</span></div>`).join("");
  }

  function connect() {
    const s = app.setup;
    const hasManagedKeys = (app.status?.providers ?? []).some((p) => p.api_key_configured || p.oauth?.configured);
    return `
      <section class="card" data-testid="connect">
        <h2>${t("connectTitle")}</h2>
        <p class="muted">${t("connectIntro")}</p>
        ${hasManagedKeys ? `<p class="small muted">${t("connectIntroManaged")}</p>` : ""}
        ${controls()}
        <details data-drawer="manual" ${app.manual ? "open" : ""}><summary>${t("manual")}</summary>
        <div class="snippets">
          ${snippets({ listen: s.listen, model: s.model, configDir: s.configDir }).map((snip) => `
            <article class="snippet">
              <header><strong>${escape(snip.title)}</strong><span class="muted">${escape(snip.note)}</span>
                <button data-copy="${escape(snip.id)}">${t("copy")}</button></header>
              <pre><code data-code="${escape(snip.id)}">${escape(snip.code)}</code></pre>
            </article>`).join("")}
        </div></details>
      </section>`;
  }

  const AGENTS = [
    ["claude", "Claude Code", "anthropic"],
    ["codex", "Codex", "openai-responses"],
    ["opencode", "OpenCode", "openai"],
    ["gemini", "Gemini CLI", "gemini"],
  ];
  const num = (n) => (n == null ? "–" : n >= 1e6 ? `${(n / 1e6).toFixed(2)}M` : n >= 1e3 ? `${(n / 1e3).toFixed(1)}k` : String(n));

  function providerHealth(st, p, now) {
    if (!p || !p.enabled) return { dot: "", isWarn: false, isErr: false, cdSec: 0, r429: 0 };
    const u = st.usage_ledger?.by_provider?.[p.name] ?? {};
    const r429 = Number(u.status_429 ?? 0) || 0;
    const succ = Number(u.success ?? 0) || 0;
    const cdUntil = providerCooldownUntil(st, p.name, now);
    const cdSec = cdUntil ? Math.max(1, Math.ceil((cdUntil - now) / 1000)) : 0;
    const oa = oauthPresentation(p);
    if (oa && (oa.statusMeta.dot === "err")) return { dot: "err", isWarn: false, isErr: true, cdSec, r429 };
    const configured = Boolean(p.api_key_configured || p.oauth?.configured);
    if (!configured) return { dot: "warn", isWarn: true, isErr: false, cdSec, r429 };
    if (cdSec > 0 || r429 >= 3 || (r429 > 0 && succ === 0)) return { dot: "warn", isWarn: true, isErr: false, cdSec, r429 };
    if (oa && oa.statusMeta.dot === "warn") return { dot: "warn", isWarn: true, isErr: false, cdSec, r429 };
    return { dot: "on", isWarn: false, isErr: false, cdSec: 0, r429 };
  }

  function directTargets(st) {
    const out = [];
    for (const p of st.providers ?? []) {
      if (!p.enabled) continue;
      if (Array.isArray(p.models) && p.models.length) {
        for (const m of p.models) out.push(`${p.name}/${m}`);
      } else {
        out.push(p.name);
      }
    }
    return out;
  }

  function groupTargets(st) {
    return (st.groups ?? []).map((g) => `group/${g.name}`);
  }

  function agentsCard(st) {
    const now = Date.now();
    const routes = st.agent_routes ?? {};
    const providers = st.providers ?? [];
    const groups = st.groups ?? [];
    const pMap = new Map(providers.map((p) => [p.name, p]));
    const gMap = new Map(groups.map((g) => [g.name, g]));
    const dTargets = directTargets(st);
    const gTargets = groupTargets(st);
    const recent = st.recent_requests ?? [];
    const latestGroupHit = (gName) => {
      for (let i = recent.length - 1; i >= 0; i -= 1) {
        const r = recent[i];
        if ((r.group === gName || r.request_model === `group/${gName}`) && r.provider && r.status < 400) {
          return r.provider;
        }
      }
      return st.current_provider || null;
    };
    const cliText = AGENTS.map(([id]) => `magpie-rust ${id} ${routes[id] || "<provider/model | group/name>"}`).join("\n");

    return `<section class="card" data-testid="agents">
      <div class="card-head">
        <h2>${t("agents")}</h2>
        <div class="cli-wrap">
          <button type="button" data-action="toggle-agent-cli">⌘ CLI</button>
          ${app.agentCliOpen ? `<div class="cli-pop" data-testid="agent-cli-pop">
            <span class="small muted">${t("agentCliTitle")}</span>
            <pre><code data-code="agents-cli">${escape(cliText)}</code></pre>
            <div><button type="button" data-copy="agents-cli">${t("copy")}</button></div>
          </div>` : ""}
        </div>
      </div>
      <div class="agents-list">${AGENTS.map(([id, name, nativeProto]) => {
        const route = routes[id] ?? "";
        const isGroup = route.startsWith("group/");
        const wired = Boolean(app.clients[id]);
        const choices = isGroup ? gTargets : dTargets;
        const selectOpts = choices.includes(route) || !route ? choices : [route, ...choices];
        let detailHtml = "";
        if (isGroup) {
          const gName = route.slice(6);
          const groupObj = gMap.get(gName);
          const hit = latestGroupHit(gName);
          if (groupObj) {
            const hops = (groupObj.targets ?? []).map((x, i) => {
              const pName = x.provider;
              const p = pMap.get(pName);
              const h = providerHealth(st, p, now);
              const isCur = Boolean(hit && hit === pName && !h.isErr && !h.isWarn);
              const cls = isCur ? "is-current" : h.isErr ? "is-err" : h.isWarn ? "is-warn" : "";
              const badge = h.r429 > 0
                ? `<span class="tag ${h.isErr ? "warn" : "amber"}">${h.r429}×429</span>`
                : h.cdSec > 0
                  ? `<span class="tag amber">${countdown(h.cdSec)}</span>`
                  : "";
              return `${i > 0 ? '<span class="hop-arrow">→</span>' : ""}<span class="hop ${cls}" data-hop-provider="${escape(pName)}"><span class="dot ${h.dot}"></span><span>${escape(pName)}</span>${badge}</span>`;
            }).join("");
            detailHtml = `<div class="hop-chain">${hops}</div>`;
          } else {
            detailHtml = `<span class="tag amber" data-testid="group-unresolved">${escape(t("groupUnresolved"))}</span>`;
          }
        } else if (route) {
          const provName = route.split("/")[0];
          const provObj = pMap.get(provName);
          const cacheOk = Boolean(provObj && (
            provObj.protocol === nativeProto ||
            (id === "codex" && provObj.protocol === "openai") ||
            (id === "opencode" && (provObj.protocol === "openai" || provObj.protocol === "anthropic"))
          ));
          detailHtml = `<span class="agent-hint">${cacheOk ? `<span class="tag ok">${t("cacheFriendly")}</span> ` : ""}${t("directHint")}</span>`;
        } else {
          detailHtml = "";
        }

        return `<div class="agent-row" data-agent="${id}">
          <div class="agent-name">
            <span class="dot ${wired ? "on" : ""}"></span>
            <strong>${name}</strong>
          </div>
          <div class="seg" role="group" aria-label="${escape(name)} mode">
            <button type="button" class="seg-btn ${route && !isGroup ? "on" : ""}" data-agent-mode="direct" data-agent-id="${id}" ${!dTargets.length || app.busy ? "disabled" : ""}>${t("modeDirect")}</button>
            <button type="button" class="seg-btn ${isGroup ? "on" : ""}" data-agent-mode="group" data-agent-id="${id}" ${!gTargets.length || app.busy ? "disabled" : ""}>${t("modeGroup")}</button>
          </div>
          <div class="agent-route-col">
            <div class="agent-route-top">
              ${selectOpts.length ? `<select class="agent-select" data-agent-target="${id}" aria-label="${escape(name)} target">
                ${!route ? `<option value="">${t("notBound")}</option>` : ""}
                ${selectOpts.map((opt) => `<option value="${escape(opt)}" ${opt === route ? "selected" : ""}>${escape(opt)}</option>`).join("")}
              </select>` : `<code class="muted">${escape(route || t("notBound"))}</code>`}
            </div>
            ${detailHtml}
          </div>
          <div class="agent-actions">
            <button type="button" data-wire="${wired ? "disconnect" : "connect"}" data-client="${id}" ${app.busy ? "disabled" : ""}>${t(wired ? "disconnect" : "connect")}</button>
          </div>
        </div>`;
      }).join("")}</div>
    </section>`;
  }

  function oauthPresentation(p) {
    if (p.auth !== "oauth") return null;
    const o = p.oauth ?? {};
    const status = typeof o.status === "string" ? o.status : o.configured ? "valid" : "missing";
    const provider = safeOAuthProvider(o.provider);
    const plan = safePlan(o.plan);
    const hasRefresh = Boolean(o.has_refresh_token);
    const exp = o.expires_in_seconds != null && Number.isFinite(Number(o.expires_in_seconds))
      ? relativeExpiry(Math.floor(Date.now() / 1000) + Number(o.expires_in_seconds))
      : relativeExpiry(o.expires_at_unix_s);
    const importSource = safeOAuthProvider(o.import_source) || (o.import_source === "magpie" ? "magpie" : null);
    const rh = o.refresh_health ?? {};
    const statusMeta = {
      valid: { dot: "on", cls: "ok", label: t("oauthStatusValid") },
      expiring_soon: { dot: "warn", cls: "amber", label: t("oauthStatusExpiring") },
      refresh_required: { dot: "warn", cls: "amber", label: t("oauthStatusRefreshRequired") },
      expired: { dot: "err", cls: "warn", label: t("oauthStatusExpired") },
      missing: { dot: "", cls: "warn", label: t("oauthStatusMissing") },
    }[status] ?? { dot: "", cls: "", label: status };
    const effectiveDot = rh.state === "relogin_required"
      ? "err"
      : rh.state === "degraded" && statusMeta.dot !== "err"
        ? "warn"
        : statusMeta.dot;
    const healthBadge = rh.state === "relogin_required"
      ? `<span class="tag warn" data-testid="oauth-health">${escape(t("oauthRefreshRelogin"))}</span>`
      : rh.state === "degraded"
        ? `<span class="tag amber" data-testid="oauth-health">${escape(rh.last_error_code ? t("oauthRefreshDegraded", { code: rh.last_error_code }) : t("oauthStatusRefreshRequired"))}</span>`
        : "";
    const metaParts = [];
    if (importSource) metaParts.push(escape(t("oauthSource", { source: importSource })));
    if (exp) metaParts.push(escape(exp.state === "future" ? t("oauthExpiresIn", { time: exp.label }) : t("oauthExpiredAgo", { time: exp.label })));
    if (rh.state === "healthy") metaParts.push(escape(t("oauthRefreshHealthy")));
    else if (rh.state === "relogin_required") metaParts.push(escape(t("oauthRefreshRelogin")));
    else if (rh.state === "degraded" && rh.last_error_code) metaParts.push(escape(t("oauthRefreshDegraded", { code: rh.last_error_code })));
    else metaParts.push(escape(hasRefresh ? t("oauthAutoRefresh") : t("oauthManualReimport")));
    let cmdHint = "";
    if (rh.state === "relogin_required") {
      cmdHint = `<code>${escape(`magpie-rust auth import ${provider ?? "codex"}`)}</code>`;
    } else if (rh.state === "degraded" || status === "expired" || status === "expiring_soon" || status === "refresh_required") {
      const cmd = hasRefresh ? `magpie-rust auth refresh ${p.name}` : `magpie-rust auth import ${provider ?? "codex"}`;
      cmdHint = `<code>${escape(cmd)}</code>`;
    }
    return { status, provider, plan, hasRefresh, statusMeta: { ...statusMeta, dot: effectiveDot }, healthBadge, metaParts, cmdHint };
  }

  function channelLabel(method) {
    const key = CHANNEL_KEYS[method];
    return key ? t(key) : method ? String(method) : null;
  }

  function cooldownBadges(st) {
    const now = Date.now();
    return (st.cooldowns ?? []).map((cd) => {
      const until = Number(cd.until_unix_ms);
      if (!Number.isFinite(until) || until <= now) return "";
      const seconds = Math.ceil((until - now) / 1000);
      return `<span class="tag amber cooldown" data-testid="cooldown">${t("cooldown")} · ${escape(cd.key || cd.provider)} · <time data-until="${until}">${countdown(seconds)}</time></span>`;
    }).join("");
  }

  function providerCooldownUntil(st, name, now) {
    let until = 0;
    for (const cd of st.cooldowns ?? []) {
      const u = Number(cd.until_unix_ms);
      if (!Number.isFinite(u) || u <= now) continue;
      if (cd.provider === name || cd.key === name || String(cd.key ?? "").startsWith(`${name}#`)) {
        if (u > until) until = u;
      }
    }
    return until || null;
  }

  function updateCooldowns() {
    const now = Date.now();
    let providerExpired = false;
    for (const timer of root.querySelectorAll(".cooldown time, .prov-cd time")) {
      const seconds = Math.ceil((Number(timer.dataset.until) - now) / 1000);
      if (seconds <= 0) {
        if (timer.parentElement.classList.contains("prov-cd")) providerExpired = true;
        timer.parentElement.remove();
      } else {
        timer.textContent = countdown(seconds);
      }
    }
    if (providerExpired && app.status) render();
  }

  function providerEditor(p) {
    const editable = p.auth === "api-key";
    const protocols = ["anthropic", "openai", "openai-responses"];
    const credential = p.uses_env ? "api_key_env" : "api_key";
    return `<form class="provider-editor" data-form="provider" autocomplete="off">
      <fieldset>
        <label class="wide">${t("upstreamUrl")}<input name="base_url" ${NO_AUTOFILL_ATTRS} value="${escape(p.base_url)}" ${editable ? "" : "disabled"}></label>
        <label>${t("providerProtocol")}<select name="protocol" ${editable ? "" : "disabled"}>
          ${protocols.map(v => `<option ${v === p.protocol ? "selected" : ""}>${v}</option>`).join("")}
        </select></label>
        <label class="toggle-inline"><input type="checkbox" name="enabled" ${NO_AUTOFILL_ATTRS} ${p.enabled ? "checked" : ""}> ${t("providerEnabled")}</label>
        <label>${t("providerPriority")}<input type="number" name="priority" ${NO_AUTOFILL_ATTRS} min="0" max="4294967295" value="${p.priority}"></label>
        <label>${t("providerWeight")}<input type="number" name="weight" ${NO_AUTOFILL_ATTRS} min="1" max="100" value="${p.weight}"></label>
        <label class="wide">${t("providerModels")}<input name="models" ${NO_AUTOFILL_ATTRS} value="${escape(p.models.join(", "))}"></label>
        ${editable ? `<label class="wide">${t(p.uses_env ? "providerEnv" : "providerKey")}
          <input type="${p.uses_env ? "text" : "password"}" name="${credential}" ${NO_AUTOFILL_ATTRS} placeholder="${t("providerKeep")}"></label>
          <span class="wide muted small">${t(p.fixed_origin ? "providerFixedOrigin" : "providerNewOrigin")}</span>` : ""}
        <div class="wide provider-actions">
          <button type="submit" class="primary">${t("providerSaveSingle")}</button>
          <button type="button" data-action="cancel-provider">${t("providerCancel")}</button>
        </div>
      </fieldset>
      <span class="bad small" role="alert"></span>
    </form>`;
  }

  function providerRow(name, summary, meta = "") {
    const editing = app.editor?.name === name;
    const notice = app.providerNotice?.name === name ? app.providerNotice : null;
    return `<div class="provider" data-testid="provider">
      <div class="provider-top">${summary}
        <button type="button" class="small" data-edit-provider="${escape(name)}" ${app.editor ? "disabled" : ""} aria-expanded="${editing}">${t("providerEdit")}</button>
      </div>
      ${meta}
      ${editing && app.editor.data ? providerEditor(app.editor.data) : ""}
      ${notice ? `<span role="status" class="small ${notice.error ? "bad" : "ok"}">${t(notice.key)}</span>` : ""}
    </div>`;
  }

  function offlinePool() {
    if (!app.offlineProviders?.length) return "";
    const rows = app.offlineProviders.map(name => providerRow(name, `<strong class="mono push">${escape(name)}</strong>`));
    return `<section class="card" data-testid="routes"><h2>${t("providers")}</h2><div class="providers">${rows.join("")}</div></section>`;
  }

  function poolCard(st) {
    const now = Date.now();
    const providers = st.providers ?? [];
    const providerMap = new Map(providers.map((p) => [p.name, p]));
    const used = st.usage_ledger?.by_provider ?? {};
    const current = st.current_upstream ?? "";
    const hasCurrentProv = Boolean(st.current_provider);
    const fallbackMatches = !hasCurrentProv && current
      ? providers.filter((p) => p.enabled && !providerCooldownUntil(st, p.name, now) && p.base_url && current.startsWith(p.base_url))
      : [];
    const fallbackName = fallbackMatches.length === 1 ? fallbackMatches[0].name : null;
    const hasAnyOAuth = providers.some((p) => p.auth === "oauth");
    const pq = app.providerSearch.trim().toLowerCase();
    const filtered = providers.filter((p) => !pq || String(p.name ?? "").toLowerCase().includes(pq) || String(p.protocol ?? "").toLowerCase().includes(pq));
    const shown = app.providerExpanded ? filtered : filtered.slice(0, 10);

    const rows = shown.map((p) => {
      const u = used[p.name] ?? {};
      const health = providerHealth(st, p, now);
      const cdUntil = p.enabled ? providerCooldownUntil(st, p.name, now) : null;
      const cdSec = cdUntil ? Math.max(1, Math.ceil((cdUntil - now) / 1000)) : 0;
      const live = Boolean(p.enabled && (hasCurrentProv ? st.current_provider === p.name : fallbackName === p.name));
      const configured = Boolean(p.api_key_configured || p.oauth?.configured);
      const oa = oauthPresentation(p);
      const oauthBadge = oa
        ? `<span class="tag">${escape(oa.provider ? `OAuth · ${oa.provider}` : "OAuth")}</span>${oa.plan ? `<span class="tag">${escape(oa.plan)}</span>` : ""}<span class="tag ${oa.statusMeta.cls}" data-testid="oauth-status">${escape(oa.statusMeta.label)}</span>${oa.healthBadge}`
        : "";
      const cdBadge = cdUntil
        ? `<span class="tag amber prov-cd" data-testid="provider-cooldown">${t("cooldown")} · <time data-until="${cdUntil}">${countdown(cdSec)}</time></span>`
        : "";
      const state = !p.enabled
        ? `<span class="tag off">${t("providerOff")}</span>`
        : !configured
          ? `<span class="tag warn">${t("keyNone")}</span>`
          : `${cdBadge}${live ? `<span class="tag live" data-testid="provider-current">${t("current")}</span>` : ""}`;
      const totTok = u.total_tokens ?? ((u.input_tokens ?? 0) + (u.output_tokens ?? 0));
      const tokMeta = totTok > 0
        ? `<span>${escape(t("tokensTotal", { n: num(totTok) }))} · ${escape(cost(u))}</span>`
        : "";
      const metaLine = oa
        ? `<div class="provider-meta" data-testid="oauth-meta"><span>${oa.metaParts.join(" · ")}</span>${tokMeta}${oa.cmdHint}</div>`
        : tokMeta
          ? `<div class="provider-meta">${tokMeta}</div>`
          : "";
      return providerRow(p.name, `<span class="dot ${health.dot}"></span>
          <strong class="mono">${escape(p.name)}</strong><span class="muted mono small">${escape(p.protocol)}</span>${oauthBadge}${state}
          <span class="muted mono small push">${escape(num(u.requests ?? 0))} ${t("attempts")}${u.status_429 || u.status_503 ? ` · <b class="${(u.status_429 ?? 0) >= 3 ? "bad" : "amber"}">${escape(u.status_429 ?? 0)}×429 ${escape(u.status_503 ?? 0)}×503</b>` : ""}</span>`, metaLine);
    }).join("");

    const moreBtn = filtered.length > 10
      ? `<div class="list-more"><button type="button" data-action="toggle-providers-more">${app.providerExpanded ? t("collapse") : t("showAll", { n: filtered.length })}</button></div>`
      : "";

    const groups = (st.groups ?? []).map((g) => {
      const hasOAuthTarget = g.targets.some((x) => providerMap.get(x.provider)?.auth === "oauth");
      const hasApiTarget = g.targets.some((x) => {
        const prov = providerMap.get(x.provider);
        return prov && prov.auth !== "oauth";
      });
      const isHybrid = hasOAuthTarget && hasApiTarget;
      return `<div class="group" data-testid="group"><div class="group-head"><code>group/${escape(g.name)}</code><span class="tag">${escape(g.strategy)}</span>${isHybrid ? `<span class="tag hybrid" data-testid="hybrid-badge">${escape(t("hybridFailover"))}</span>` : ""}</div>
      <ol class="chain">${g.targets.map((x) => {
        const prov = providerMap.get(x.provider);
        const h = providerHealth(st, prov, now);
        const isSub = prov?.auth === "oauth";
        const isExpired = isSub && (prov?.oauth?.status === "expired" || prov?.oauth?.refresh_health?.state === "relogin_required");
        const isCur = Boolean(st.current_provider && st.current_provider === x.provider && !h.isErr && !h.isWarn);
        const roleTag = isHybrid ? `<span class="role ${isSub ? "sub" : "api"}">${escape(isSub ? t("roleSub") : t("roleApi"))}</span>` : "";
        const liCls = isExpired ? "is-expired" : isCur ? "is-current" : h.isWarn ? "is-warn" : "";
        return `<li class="${liCls}"><code><span class="dot ${h.dot}"></span>${roleTag}${escape(x.spec)}</code></li>`;
      }).join("")}</ol></div>`;
    }).join("");

    const events = (st.failovers ?? []).slice(-3).reverse().map((e) => {
      const from = e.provider_from || String(e.from ?? "").replace(/^https?:\/\//, "");
      const to = e.provider_to || String(e.to ?? "").replace(/^https?:\/\//, "");
      return `<li><span class="mono muted">${escape(clock(e.time_unix_ms))}</span> <code>${escape(e.reason)}</code> <span class="mono">${escape(from)} → ${escape(to)}${e.group ? ` [group/${escape(e.group)}]` : ""}</span></li>`;
    }).join("");

    return `<section class="card" data-testid="routes">
      <div class="card-head">
        <h2>${t("providers")}</h2>
        ${hasAnyOAuth ? `<span class="tag ok">${escape(t("oauthZeroPii"))}</span>` : ""}
        <span class="tag ${st.failover_count ? "live" : ""}">${t("failovers")} · ${escape(st.failover_count ?? 0)}</span>
        ${providers.length > 5 ? `<input type="search" class="search-input push" data-provider-search ${NO_AUTOFILL_ATTRS} placeholder="${escape(t("searchFilter"))}" value="${escape(app.providerSearch)}">` : ""}
      </div>
      <div class="cooldowns">${cooldownBadges(st)}</div>
      <div class="providers">${rows || servers(st.upstreams)}</div>
      ${moreBtn}
      ${groups ? `<h3 class="sub">${t("groupsTitle")}</h3><div class="groups">${groups}</div>` : ""}
      ${events ? `<ul class="events">${events}</ul>` : ""}
    </section>`;
  }

  function profilesCard(st) {
    const list = st.profiles ?? [];
    if (!list.length) return "";
    return `<section class="card" data-testid="profiles"><div class="card-head"><h2>${t("profilesTitle")}</h2></div>
      <div class="profiles">${list.map((p) => `<div class="profile ${p.active ? "on" : ""}"><div><strong class="mono">${escape(p.name)}</strong>${p.active ? `<span class="tag live">${t("active")}</span>` : ""}</div>
        <span class="muted mono small">${Object.entries(p.agent_routes).map(([a, r]) => `${escape(a)} → ${escape(r)}`).join(" · ")}</span></div>`).join("")}</div></section>`;
  }

  function alertsBanner(st) {
    const alerts = st.alerts ?? [];
    if (!alerts.length) return "";
    return `<div class="quota-alerts" data-testid="quota-alerts" role="status">${alerts.map((a) => `
      <div class="quota-alert ${a.severity === "critical" ? "critical" : "warning"}" data-severity="${escape(a.severity)}">
        <span>${escape(a.message)}</span>
        <span class="mono">${a.used_percent != null ? `${Number(a.used_percent).toFixed(1)}%` : ""}</span>
      </div>`).join("")}</div>`;
  }

  function cost(b) {
    if (b.priced === false || b.unpriced_requests) {
      return (b.cost_usd ? usd(b.cost_usd) + " + " : "") + t("unpriced");
    }
    return usd(b.cost_usd ?? 0);
  }

  function quotaCard(st) {
    const l = st.usage_ledger;
    if (!l) return "";
    const win = app.quotaWindow;
    const winObj = (win !== "all" && st.usage_windows?.[win]) ? st.usage_windows[win] : null;
    const tot = winObj ?? (l.totals ?? {});
    const cacheRead = tot.cache_read_tokens ?? 0;
    const cacheWrite = tot.cache_write_tokens ?? 0;
    const hitPct = tot.cache_hit_rate_pct ?? (tot.input_tokens ? Math.min(100, Math.round((cacheRead / tot.input_tokens) * 1000) / 10) : 0);
    const savedUsd = tot.cache_saved_usd ?? l.cache?.saved_usd ?? 0;
    const burn = st.burn_rate ?? {};
    const attempts = tot.upstream_attempts ?? tot.requests ?? 0;
    const requests = tot.client_requests ?? Math.max(0, attempts - (tot.failovers ?? 0));
    const count = (n, key) => `${num(n)} ${n === 1 && app.locale === "en" ? t(key).slice(0, -1) : t(key)}`;
    const observed = burn.observed_seconds ?? (burn.window_minutes ?? 0) * 60;
    const showRate = burn.samples == null || burn.samples >= 2 || observed >= 60;
    const rate = burn.unpriced_requests && !burn.usd_per_hour
      ? t("unpriced")
      : usd(burn.usd_per_hour ?? 0) + "/h" + (burn.unpriced_requests ? " + " + t("unpriced") : "");

    const dimKey = app.quotaDim === "model"
      ? "by_model"
      : app.quotaDim === "client"
        ? "by_client"
        : app.quotaDim === "account"
          ? "by_account"
          : app.quotaDim === "auth"
            ? "by_auth"
            : "by_provider";
    const dimMap = winObj?.[dimKey] ?? l[dimKey] ?? {};
    const by = Object.entries(dimMap).sort((a, b) => ((b[1].total_tokens ?? ((b[1].input_tokens ?? 0) + (b[1].output_tokens ?? 0))) - (a[1].total_tokens ?? ((a[1].input_tokens ?? 0) + (a[1].output_tokens ?? 0)))));
    const max = Math.max(1, ...by.map(([, b]) => b.total_tokens ?? ((b.input_tokens ?? 0) + (b.output_tokens ?? 0))));
    const winTabs = [["today", "windowToday"], ["7d", "window7d"], ["all", "windowAll"]]
      .map(([w, key]) => `<button class="seg-btn ${win === w ? "on" : ""}" data-quota-window="${w}">${t(key)}</button>`).join("");
    const hasAccount = Boolean(Object.keys(winObj?.by_account ?? l.by_account ?? {}).length);
    const hasAuth = Boolean(Object.keys(winObj?.by_auth ?? l.by_auth ?? {}).length);
    const dimChoices = [
      ["provider", "dimProvider"],
      ["model", "dimModel"],
      ["client", "dimClient"],
      ...(hasAccount ? [["account", "dimAccount"]] : []),
      ...(hasAuth ? [["auth", "dimAuth"]] : []),
    ];
    const dimTabs = dimChoices
      .map(([d, key]) => `<button class="seg-btn ${app.quotaDim === d ? "on" : ""}" data-quota-dim="${d}">${t(key)}</button>`).join("");
    const knownProviders = new Set([
      ...(st.providers ?? []).map((p) => p.name),
      ...Object.keys(l.by_provider ?? {}),
    ]);
    const formatDimName = (name) => {
      if (app.quotaDim === "auth") {
        return name === "subscription" ? t("authSub") : name === "api_key" ? t("authApiKey") : name === "passthrough" ? t("authPassthrough") : name;
      }
      if (app.quotaDim === "account") {
        return formatAccountLabel(name, knownProviders, t);
      }
      return name;
    };

    return `<section class="card" data-testid="quota">
      <div class="card-head">
        <h2>${t("quotaTitle")}</h2>
        <div class="seg" role="group">${winTabs}</div>
        <button class="small-btn" data-action="export-csv">${t("exportCsv")}</button>
      </div>
      <div class="kpis kpis-6">
        <div><span class="label">${t("spendUsd")}</span><strong>${escape(cost(tot))}</strong><span class="muted small">${count(requests, "clientRequests")} · ${count(attempts, "attempts")}</span></div>
        <div><span class="label">${t("tokensIn")}</span><strong>${escape(num(tot.input_tokens ?? 0))}</strong><span class="muted mono small">rd ${escape(num(cacheRead))} · wr ${escape(num(cacheWrite))}</span></div>
        <div><span class="label">${t("tokensOut")}</span><strong>${escape(num(tot.output_tokens ?? 0))}</strong><span class="muted mono small">${t("rateLimits")}: <b class="${tot.status_429 || tot.status_503 ? "bad" : ""}">${escape(tot.status_429 ?? 0)}/${escape(tot.status_503 ?? 0)}</b></span></div>
        <div><span class="label">${t("cacheSaved")}</span><strong class="good">${escape(usd(savedUsd))}</strong><span class="muted mono small">${escape(t("cacheHit", { pct: Number(hitPct).toFixed(1) }))}</span></div>
        <div><span class="label">${t("burnRate")} · ${t("observed")} ${countdown(observed)}</span><strong>${showRate ? escape(rate) : "—"}</strong><span class="muted mono small">${showRate ? Number(burn.tokens_per_minute ?? 0).toFixed(0) + " tok/min" : "—"}</span></div>
      </div>
      <div class="dim-bar"><div class="seg" role="group">${dimTabs}</div></div>
      <div class="usage" data-testid="usage-breakdown">${by.length ? by.map(([name, b]) => {
        const sum = (b.input_tokens ?? 0) + (b.output_tokens ?? 0);
        const label = formatDimName(name);
        return `<div class="usage-row"><span class="mono" title="${escape(label)}">${escape(label)}</span><div class="meter thin"><span class="${app.quotaDim === "auth" && name === "subscription" ? "ok" : ""}" style="width:${percent(sum, max)}%"></span></div><span class="mono muted small">${num(sum)} · ${escape(cost(b))}</span></div>`;
      }).join("") : `<p class="muted small">${t("noRequests")}</p>`}</div>
      <p class="small muted" style="margin:.55rem 0 0">${t("costNote")}</p>
    </section>`;
  }

  function quotaWindowsCard(st) {
    const uq = (st.upstream_quotas ?? []).filter((q) => q.ok);
    const rl = st.rate_limits ?? [];
    if (!uq.length && !rl.length) return "";
    const rows = [
      ...uq.map((q) => {
        const p = Math.min(100, Math.round(q.used_percent ?? 0));
        const cls = p >= 90 ? "full" : p >= 80 ? "warn" : "ok";
        return `<div class="budget" data-testid="quota-window">
          <div class="budget-head"><span class="mono" title="${escape(`${q.provider}/${q.group}`)}">${escape(q.provider)}/${escape(q.group)}</span>
            <span class="mono">${Number(q.used_percent ?? 0).toFixed(1)}%${q.remaining != null ? ` · ${q.remaining.toFixed(2)} ${escape(q.unit ?? "")}` : ""}</span></div>
          <div class="meter" role="progressbar" aria-valuenow="${p}" aria-valuemin="0" aria-valuemax="100"><span class="${cls}" style="width:${p}%"></span></div></div>`;
      }),
      ...rl.map((w) => {
        const p = Math.min(100, Math.round(w.used_percent ?? 0));
        const cls = p >= 90 ? "full" : p >= 80 ? "warn" : "ok";
        const remPart = w.remaining != null && w.limit != null && w.unit !== "%"
          ? `${num(w.remaining)}/${num(w.limit)} · `
          : "";
        const reset = w.reset_in_seconds != null ? ` · ${t("resetsIn", { time: countdown(w.reset_in_seconds) })}` : "";
        return `<div class="budget" data-testid="quota-window">
          <div class="budget-head"><span class="mono" title="${escape(`${w.provider} · ${w.window}`)}">${escape(w.provider)} · ${escape(w.window)}</span>
            <span class="mono">${remPart}${w.used_percent != null ? `${Number(w.used_percent).toFixed(1)}%` : "–"}${reset}</span></div>
          <div class="meter" role="progressbar" aria-valuenow="${p}" aria-valuemin="0" aria-valuemax="100"><span class="${cls}" style="width:${p}%"></span></div></div>`;
      }),
    ].join("");
    return `<section class="card" data-testid="quota-windows"><div class="card-head"><h2>${t("quotaWindowsTitle")}</h2><span class="hint mono">80% / 90%</span></div><div class="tasks">${rows}</div></section>`;
  }

  function todayStrip(st) {
    const l = st.usage_ledger;
    if (!l) return "";
    const tot = st.usage_windows?.today ?? l.totals ?? {};
    const attempts = tot.upstream_attempts ?? tot.requests ?? 0;
    const requests = tot.client_requests ?? Math.max(0, attempts - (tot.failovers ?? 0));
    const cacheRead = tot.cache_read_tokens ?? 0;
    const hitPct = tot.cache_hit_rate_pct ?? (tot.input_tokens ? Math.min(100, Math.round((cacheRead / tot.input_tokens) * 1000) / 10) : 0);
    const savedUsd = tot.cache_saved_usd ?? l.cache?.saved_usd ?? 0;
    const r429 = tot.status_429 ?? 0;
    const r503 = tot.status_503 ?? 0;
    return `<section class="today-kpis" data-testid="today-kpis">
      <div class="today-cell"><span class="label">${t("spendUsd")} · ${t("windowToday")}</span><strong>${escape(cost(tot))}</strong><span class="muted small">${num(requests)} ${t("clientRequests")} · ${num(attempts)} ${t("attempts")}</span></div>
      <div class="today-cell"><span class="label">${t("tokensIn")} / ${t("tokensOut")}</span><strong>${escape(num(tot.input_tokens ?? 0))} / ${escape(num(tot.output_tokens ?? 0))}</strong><span class="muted mono small">rd ${escape(num(cacheRead))}</span></div>
      <div class="today-cell"><span class="label">${t("cacheSaved")}</span><strong class="good">${escape(usd(savedUsd))}</strong><span class="muted mono small">${escape(t("cacheHit", { pct: Number(hitPct).toFixed(1) }))}</span></div>
      <div class="today-cell"><span class="label">${t("rateLimits")}</span><strong class="${r429 || r503 ? "amber" : ""}">${escape(`429 × ${r429}`)}</strong><span class="muted mono small">${r503 ? `503 × ${r503}` : `${t("uptime")} ${uptime(st.uptime_s)}`}</span></div>
    </section>`;
  }

  function diagTiles(st) {
    if (!st) return "";
    const cfg = st.config ?? {};
    const up = st.upstream ?? {};
    const upText = up.reachable === true ? t("reachable") : up.reachable === false ? t("unreachable") : t("unknown");
    const lat = st.latency ?? {};
    const gateText = st.gate === "open"
      ? t("gateTripped")
      : st.gate === "paused"
        ? t("gatePaused")
        : st.gate === "active"
          ? t("gateActive")
          : t("gateOpen");
    const gateCls = st.gate === "open" || st.gate === "paused" ? "bad" : st.gate === "active" ? "good" : "";
    return `<div class="diag-row">
      <div class="diag-cell" data-testid="upstream">
        <span class="label">${t("upstream")}</span>
        <strong class="${up.reachable === false ? "bad" : up.reachable ? "good" : ""}">${upText}</strong>
        <span class="muted mono small">${escape(st.current_upstream ?? cfg.upstream ?? "")}</span>
        <span class="muted small">${escape(up.reachable ? t("connectTime", { ms: up.connect_ms }) : errorText(up.error ?? ""))}</span>
      </div>
      <div class="diag-cell" data-testid="latency">
        <span class="label">${t("latency")}</span>
        <strong>${escape(lat.samples ? t("latencyValue", { p50: ms(lat.p50_ms), p99: ms(lat.p99_ms) }) : "–")}</strong>
        <span class="muted small">${escape(lat.samples ? `${lat.samples} ${t("requests")}` : t("noSamples"))}</span>
      </div>
      <div class="diag-cell" data-testid="gate">
        <span class="label">${t("gate")}</span>
        <strong class="${gateCls}">${gateText}</strong>
        <span class="muted mono small">${t("uptime")} ${uptime(st.uptime_s)}</span>
      </div>
    </div>`;
  }

  function protectionCard(st) {
    const cfg = st.config ?? {};
    const budgetOn = Number(cfg.max_task_requests ?? 0) > 0;
    const loopOn = Number(cfg.max_identical_requests ?? 0) > 0 && Number(cfg.duplicate_window_ms ?? 0) > 0;
    const privOn = Boolean(st.privacy?.enabled);
    return `<section class="card guard-card" data-testid="protection">
      <div class="card-head" style="margin-bottom:0">
        <h2>${t("protectionTitle")}</h2>
        <div class="guard-bar">
          <span class="guard-pill"><span class="dot ${budgetOn ? "on" : ""}"></span>${t("protectionBudget")} <span class="muted small">${budgetOn ? `${t("protectionOn")} (${cfg.max_task_requests} / ${bytes(cfg.max_task_input_bytes)})` : t("protectionOff")}</span></span>
          <span class="guard-pill"><span class="dot ${loopOn ? "on" : ""}"></span>${t("protectionLoop")} <span class="muted small">${loopOn ? `${t("protectionOn")} (≤${cfg.max_identical_requests} / ${Math.round((cfg.duplicate_window_ms ?? 0) / 1000)}s)` : t("protectionOff")}</span></span>
          <span class="guard-pill"><span class="dot ${privOn ? "on" : ""}"></span>${t("protectionPrivacy")} <span class="muted small">${privOn ? t("protectionOn") : t("protectionOff")}</span></span>
        </div>
        <button type="button" class="small-btn" data-wire="doctor" ${app.busy ? "disabled" : ""}>${t("doctor")}</button>
      </div>
      <details class="guard-drawer" data-drawer="diag" ${app.diagOpen ? "open" : ""}>
        <summary>${t("protectionDetails")}</summary>
        ${diagTiles(st)}
      </details>
      ${diagnosis()}
    </section>`;
  }

  function footerBar(st) {
    const rss = st?.process?.rss_bytes;
    const version = st?.version || app.setup?.appVersion || "0.14.15";
    const text = Number.isFinite(Number(rss)) && Number(rss) > 0
      ? t("memFooter", { mb: Math.max(1, Math.round(Number(rss) / 1048576)), version })
      : t("memFooterNoMem", { version });
    return `<footer class="app-footer" data-testid="mem-footer"><span class="mono">${escape(text)}</span></footer>`;
  }

  function dashboard() {
    const st = app.status;
    if (!app.gateway.running || !st) {
      return `
        <section class="card stopped-hero" data-testid="not-running">
          <h1>${t("stopped")}</h1>
          <p>${t("gatewayNotRunning")}</p>
          <div class="stopped-actions">
            <button type="button" class="primary" data-action="toggle" ${app.busy ? "disabled" : ""}>${t("start")}</button>
            <button type="button" data-wire="doctor" ${app.busy ? "disabled" : ""}>${t("doctor")}</button>
          </div>
          ${diagnosis()}
        </section>
        ${offlinePool()}`;
    }

    const providers = st.providers ?? [];
    if (!providers.length) {
      return `
        ${stepBar(st)}
        <section class="card wizard" data-testid="empty-onboarding">
          <div>
            <h1>${t("emptyTitle")}</h1>
            <p class="muted">${t("emptyIntro")}</p>
          </div>
          <div class="preset-grid">${PROVIDER_PRESETS.map((p) => `
            <button type="button" class="preset-chip ${app.wizardPreset === p.id ? "on" : ""}" data-wizard-preset="${p.id}">
              <span class="preset-badge">${escape(p.abbr)}</span>
              <span>${escape(p.name)}</span>
            </button>`).join("")}</div>
          <div style="display:flex;flex-wrap:wrap;gap:.55rem">
            <button type="button" class="primary" data-tab="settings">${t("addProviderCta")}</button>
            <button type="button" data-action="toggle-wizard-import">${t("wizardImportMagpie")}</button>
          </div>
          ${app.wizardImportOpen ? `<div class="wizard-import">
            <span class="small muted">${t("wizardImportHint")}</span>
            <pre><code data-code="import-magpie">magpie-rust import-magpie --dry-run\nmagpie-rust import-magpie</code></pre>
            <div><button type="button" data-copy="import-magpie">${t("copy")}</button></div>
          </div>` : ""}
        </section>`;
    }

    const gateBanner = st.gate === "open"
      ? `<div class="quota-alert critical" data-testid="gate-banner" role="alert"><span>${escape(t("gateBannerOpen"))}</span><span class="mono">HTTP 503 · OPEN</span></div>`
      : st.gate === "paused"
        ? `<div class="quota-alert warning" data-testid="gate-banner" role="alert"><span>${escape(t("gateBannerPaused"))}</span><span class="mono">HTTP 503 · PAUSED</span></div>`
        : "";

    const lastReq = (st.recent_requests ?? []).length ? st.recent_requests[st.recent_requests.length - 1] : null;
    const liveHtml = renderLiveCard(liveState.list(), {
      t,
      escape,
      now: Date.now(),
      lastRequest: lastReq,
      listen: st.config?.listen ?? app.setup?.listen ?? "",
      sseState: app.sseState,
    });

    const mergedTasks = mergeTasks(st.tasks ?? []);
    const tasksHtml = mergedTasks.length
      ? mergedTasks.map((task) => {
          const bar = (b, label, fmt) => {
            const p = percent(b.used, b.limit);
            return `<div class="budget"><div class="budget-head"><span>${label}</span><span class="mono">${fmt(b.used)} / ${fmt(b.limit)} · ${t("remaining", { n: fmt(b.remaining) })}</span></div>
              <div class="meter" role="progressbar" aria-valuenow="${p}" aria-valuemin="0" aria-valuemax="100"><span class="${p >= 100 ? "full" : p >= 80 ? "warn" : "ok"}" style="width:${p}%"></span></div></div>`;
          };
          const totTok = task.total_tokens ?? ((task.model_tokens?.input ?? 0) + (task.model_tokens?.output ?? 0));
          const tokLine = totTok > 0
            ? `<div class="budget-head"><span>${t("colTokens")}</span><span class="mono">${escape(num(task.model_tokens?.input ?? 0))}/${escape(num(task.model_tokens?.output ?? 0))}${task.cache_read_tokens ? ` · rd ${escape(num(task.cache_read_tokens))}` : ""} · ${escape(t("tokensTotal", { n: num(totTok) }))}${task.cost_usd ? ` · ${escape(usd(task.cost_usd))}` : ""}</span></div>`
            : "";
          return `<article class="task" data-testid="task"><h3 class="mono">${escape(task.id)}${task.count > 1 ? `<span class="tag">×${task.count}</span>` : ""}</h3>
            ${bar(task.requests, t("requests"), (n) => String(n))}${bar(task.input_bytes, t("inputBytes"), bytes)}${tokLine}</article>`;
        }).join("")
      : `<p class="muted">${t("noTasks")}</p>`;

    const tq = app.traceSearch.trim().toLowerCase();
    const recentFiltered = (st.recent_requests ?? []).slice().reverse().filter((r) => {
      const isErr = r.blocked || r.status >= 400 || (r.flags ?? []).includes("incomplete_stream");
      if (app.errorsOnly || app.traceFilter === "errors") {
        if (!isErr) return false;
      } else if (app.traceFilter === "failover") {
        if (!(r.flags ?? []).includes("failover") && !r.failover_from) return false;
      } else if (app.traceFilter === "blocked") {
        if (!r.blocked) return false;
      }
      if (tq) {
        const hay = [r.client, r.agent, r.provider, r.routed_model, r.request_model, r.reason, r.status, ...(r.flags ?? [])].join(" ").toLowerCase();
        if (!hay.includes(tq)) return false;
      }
      return true;
    });
    const recentShown = app.traceExpanded ? recentFiltered : recentFiltered.slice(0, 10);
    const traceMoreBtn = recentFiltered.length > 10
      ? `<div class="list-more"><button type="button" data-action="toggle-traces-more">${app.traceExpanded ? t("collapse") : t("showAll", { n: recentFiltered.length })}</button></div>`
      : "";

    const rows = recentShown.map((r) => {
      const target = r.provider ? (r.routed_model ? `${r.provider}/${r.routed_model}` : r.provider) : r.path;
      const routeText = r.request_model && r.request_model !== r.routed_model && r.request_model !== target ? `${r.request_model} → ${target}` : target;
      const timing = r.ttfb_ms != null && Math.abs((r.duration_ms ?? 0) - r.ttfb_ms) >= 1
        ? `${ms(r.ttfb_ms)} / ${ms(r.duration_ms)}`
        : ms(r.duration_ms);
      const tokText = (r.input_tokens || r.output_tokens || r.cache_read_tokens)
        ? `${num(r.input_tokens ?? 0)}/${num(r.output_tokens ?? 0)}${r.cache_read_tokens ? ` (${num(r.cache_read_tokens)}c)` : ""}`
        : "–";
      const isShield = Boolean(r.blocked) && (!r.reason || isShieldFlag(r.reason) || (r.flags ?? []).some(isShieldFlag));
      const isErr = !isShield && (r.status >= 400 || (r.flags ?? []).includes("incomplete_stream"));
      const flags = (r.flags ?? []).map((f) => {
        const label = f === "failover" && r.failover_from
          ? `failover:${r.failover_from}${r.failover_reason ? `(${r.failover_reason})` : ""}`
          : f;
        const cls = isShieldFlag(f) ? "shield" : f === "incomplete_stream" ? "warn" : f === "failover" ? "amber" : "live";
        return `<span class="tag ${cls}">${isShieldFlag(f) ? "🛡 " : ""}${escape(label)}</span>`;
      }).join(" ");
      const resultHtml = r.blocked
        ? `<span class="tag shield">🛡 ${escape(t("blocked", { reason: r.reason }))}</span>${flags ? ` ${flags}` : ""}`
        : r.status >= 400
          ? `<span class="tag warn">${escape(r.reason || r.status)}</span> ${flags}`
          : (flags || `<span class="muted">${t("forwarded")}</span>`);
      const rowCls = r.blocked ? "blocked" : isErr ? "is-err" : "";
      return `
      <tr class="${rowCls}" data-testid="request-row">
        <td class="mono">${escape(clock(r.time_unix_ms))}</td>
        <td>${escape(r.client ?? r.method)}</td>
        <td class="mono path" title="${escape(routeText)}">${escape(routeText)}</td>
        <td class="mono">${escape(r.status)}</td>
        <td class="mono">${escape(timing)}</td>
        <td class="mono">${escape(tokText)}</td>
        <td class="mono">${escape(r.priced === false || r.cost_usd ? cost(r) : "–")}</td>
        <td>${resultHtml}</td></tr>`;
    }).join("");

    return `
      ${gateBanner}
      ${alertsBanner(st)}
      ${stepBar(st)}
      ${liveHtml}
      ${agentsCard(st)}
      ${todayStrip(st)}
      ${protectionCard(st)}
      <div class="split">
        ${poolCard(st)}
        <div class="stack">${quotaCard(st)}${quotaWindowsCard(st)}${profilesCard(st)}</div>
      </div>
      <div class="split wide-right">
        <section class="card"><h2>${t("tasks")}</h2><div class="tasks">${tasksHtml}</div></section>
        <section class="card" data-testid="recent-requests">
          <div class="card-head">
            <h2>${t("recent")}</h2>
            <input type="search" class="search-input" data-trace-search ${NO_AUTOFILL_ATTRS} placeholder="${escape(t("searchFilter"))}" value="${escape(app.traceSearch)}">
            <div class="seg" role="group">${[["all", "filterAll"], ["errors", "filterErrors"], ["failover", "filterFailover"], ["blocked", "filterBlocked"]].map(([f, key]) => `<button type="button" class="seg-btn ${(app.errorsOnly ? "errors" : app.traceFilter) === f ? "on" : ""}" data-trace-filter="${f}">${t(key)}</button>`).join("")}</div>
            <label class="toggle-inline small muted"><input type="checkbox" data-action="errors-only" ${NO_AUTOFILL_ATTRS} ${app.errorsOnly ? "checked" : ""}> ${t("errorsOnly")}</label>
          </div>
          ${rows ? `<div class="scroll"><table><thead><tr><th>${t("colTime")} · ${t("localTime")}</th><th>${t("colClient")}</th><th>${t("colRoute")}</th><th>${t("colStatus")}</th><th>${t("colDuration")}</th><th>${t("colTokens")}</th><th>${t("colCost")}</th><th>${t("colResult")}</th></tr></thead><tbody>${rows}</tbody></table></div>${traceMoreBtn}` : `<p class="muted">${t("noRequests")}</p>`}
        </section>
      </div>`;
  }

  function updateBanner() {
    const u = app.update;
    if (!u || !u.update_available || !u.latest_version || app.updateDismissed) return "";
    if (u.skipped_version === u.latest_version || u.dismissed_version === u.latest_version) return "";
    const ch = channelLabel(u.install_method);
    return `
      <div class="notice update-banner" role="status" data-testid="update-banner">
        <div class="update-banner-copy">
          ${ch ? `<span class="tag live">${escape(ch)}</span>` : ""}
          <span>${escape(t("updateBanner", { latest: u.latest_version, current: u.current_version }))}</span>
        </div>
        <div class="update-actions">
          <button class="primary" data-update-action="open">${t("updateOpenRelease")}</button>
          <button data-update-action="skip" data-version="${escape(u.latest_version)}">${escape(t("updateSkip", { version: u.latest_version }))}</button>
          <button data-update-action="dismiss" data-version="${escape(u.latest_version)}">${t("updateDismiss")}</button>
        </div>
      </div>`;
  }

  function updatesCard() {
    const u = app.update;
    const current = u?.current_version || app.setup?.appVersion || app.status?.version || "–";
    const autoOn = u ? u.auto_check !== false : true;
    const ch = channelLabel(u?.install_method);
    let statusLine = "";
    if (app.updateChecking) {
      statusLine = `<span class="muted">${t("checkingUpdates")}</span>`;
    } else if (u) {
      if (u.status === "update_available" && u.latest_version) {
        statusLine = `<span class="ok">${escape(t("updateBanner", { latest: u.latest_version, current }))}</span>`;
      } else if (u.status === "offline") {
        statusLine = `<span class="muted">${t("updateOffline")}</span>`;
      } else if (u.status === "rate_limited") {
        statusLine = `<span class="muted">${t("updateRateLimited")}</span>`;
      } else if (u.status === "disabled") {
        statusLine = `<span class="muted">${t("updateDisabled")}</span>`;
      } else {
        statusLine = `<span class="muted">${escape(t("updateUpToDate", { current }))}</span>`;
      }
    }
    return `
      <section class="card" data-testid="updates">
        <div class="card-head">
          <h2>${t("updatesTitle")}</h2>
          <span class="hint mono">${t("currentVersion")}: v${escape(current)}</span>
        </div>
        <p class="muted">${t("updatesIntro")}</p>
        ${ch ? `<div class="update-channel-row" data-testid="update-channel"><span class="muted">${t("updateChannel")}:</span><span class="tag live">${escape(ch)}</span><span class="muted mono small">magpie-rust update</span></div>` : ""}
        <div class="update-row">
          <button data-action="check-update" ${app.updateChecking ? "disabled" : ""}>${app.updateChecking ? t("checkingUpdates") : t("checkUpdates")}</button>
          ${u?.update_available ? `<button class="primary" data-update-action="open">${t("updateOpenRelease")}</button>` : ""}
          ${u?.skipped_version ? `<button data-update-action="clear-skip">${t("updateClearSkip")} (v${escape(u.skipped_version)})</button>` : ""}
          ${statusLine}
        </div>
        ${u?.upgrade_command ? `<div class="small muted">${t("updateCommandLabel")}</div><pre class="update-cmd"><code data-code="upgrade-cmd">${escape(u.upgrade_command)}</code><button data-copy="upgrade-cmd">${t("copy")}</button></pre>` : ""}
        <label class="toggle-line">
          <input type="checkbox" data-action="toggle-auto-update" ${NO_AUTOFILL_ATTRS} ${autoOn ? "checked" : ""}>
          <span>${t("autoCheckUpdates")}</span>
        </label>
        <p class="muted small">${t("updateConfigPreserved")}</p>
      </section>`;
  }

  function settings() {
    const values = app.setup?.settings ?? {};
    return `
      <section class="card" data-testid="settings">
        <h2>${t("settingsTitle")}</h2><p class="muted">${t("settingsIntro")}</p>
        <form data-form="settings" class="grid-form" autocomplete="off">
          <div class="route-fields">
            <label>${t("upstreamUrl")}<input required type="url" name="upstream" ${NO_AUTOFILL_ATTRS} value="${escape(app.setup.upstream)}"></label>
            ${["anthropic", "openai"].map(id => `<label>${id === "openai" ? "OpenAI" : "Anthropic"} · ${t("optional")}<input type="url" name="${id}-upstream" ${NO_AUTOFILL_ATTRS} value="${escape(app.setup.routes?.[id + "-upstream"])}"></label>`).join("")}
            <label>${t("fallback")}<input name="fallback" ${NO_AUTOFILL_ATTRS} value="${escape(app.setup.routes?.fallback)}"></label>
            <span class="muted small">${t("trust")}</span>
          </div>
          ${SETTINGS.map(([name, label, def, isBytes]) => {
            const val = values[name] ?? def;
            const human = isBytes ? ` <span class="muted small mono">(${escape(t("humanUnitHint", { human: bytes(Number(val) || 0) }))})</span>` : "";
            return `<label><span>${t(label)}${human}</span><input name="${name}" type="number" ${NO_AUTOFILL_ATTRS} min="0" step="1" value="${escape(val)}"></label>`;
          }).join("")}
          <div style="grid-column:1/-1;display:flex;gap:.55rem">
            <button class="primary" type="submit">${t("saveSettings")}</button>
          </div>
        </form>
        <div class="settings-actions">
          <button data-wire="doctor">${t("doctor")}</button>
        </div>
        ${diagnosis()}
      </section>
      ${app.status ? `<section class="card" data-testid="settings-diagnostics"><h2>${t("diagnosticsTitle")}</h2>${diagTiles(app.status)}</section>` : ""}
      ${updatesCard()}`;
  }

  function probeSummary(row) {
    if (!row) return "";
    const state = row.state === "ok" ? "ok" : row.state === "auth" ? "auth" : "error";
    const stateCls = state === "ok" ? "ok" : state === "auth" ? "amber" : "warn";
    const stateLabel = state === "ok" ? t("extProbeStateOk") : state === "auth" ? t("extProbeStateAuth") : t("extProbeStateError");
    const parts = [`<span class="tag ${stateCls}" data-testid="ext-probe-state">${escape(stateLabel)}</span>`];
    parts.push(`<span class="tag">${escape(t("extProbeNote"))}</span>`);
    if (typeof row.protocol === "string" && SAFE_PROTOCOL_RE.test(row.protocol)) {
      parts.push(`<span class="mono muted">MCP ${escape(row.protocol)}</span>`);
    }
    if (Number.isFinite(Number(row.list_ms))) {
      parts.push(`<span class="mono muted">${escape(Math.max(0, Math.round(Number(row.list_ms))))} ms</span>`);
    }
    if (state === "ok") {
      const toolsCount = Number.isFinite(Number(row.tools)) ? Math.max(0, Math.floor(Number(row.tools))) : 0;
      parts.push(`<span class="mono">${escape(t("extProbeTools", { n: toolsCount }))}</span>`);
      const visibleEntries = Object.entries(row.clients ?? {})
        .filter(([k, v]) => MCP_CLIENTS.includes(k) && Number.isFinite(Number(v)))
        .map(([k, v]) => `${clientLabel(k)}: ${Math.max(0, Math.floor(Number(v)))}`);
      if (visibleEntries.length) parts.push(`<span class="mono muted">${escape(visibleEntries.join(" · "))}</span>`);
      if (row.drift === true) parts.push(`<span class="tag amber" data-testid="ext-probe-drift">${escape(t("extProbeDrift"))}</span>`);
      else if (row.drift === false) parts.push(`<span class="tag ok">${escape(t("extProbePinnedOk"))}</span>`);
    } else {
      if (typeof row.why === "string" && SAFE_PROBE_WHY.has(row.why)) {
        parts.push(`<span class="mono bad">${escape(t("extProbeReason", { why: row.why }))}</span>`);
      }
      if (typeof row.detail === "string" && Object.hasOwn(PROBE_DETAIL_KEYS, row.detail)) {
        parts.push(`<span class="ext-probe-detail" data-testid="ext-probe-detail" data-probe-detail="${escape(row.detail)}">${escape(t(PROBE_DETAIL_KEYS[row.detail]))}</span>`);
      }
    }
    return `<div class="ext-probe" data-testid="ext-probe-result">${parts.join("")}</div>`;
  }

  function confirmBar(kind, name, targetEnabled) {
    const c = app.ext.confirm;
    if (!c || c.kind !== kind || c.name !== name || c.enabled !== targetEnabled) return "";
    const msgKey = kind === "mcp"
      ? (targetEnabled ? "extConfirmMcpEnable" : "extConfirmMcpDisable")
      : (targetEnabled ? "extConfirmPluginEnable" : "extConfirmPluginDisable");
    const busy = app.ext.loading || app.ext.busyTarget === `${kind}:${name}`;
    return `<div class="ext-confirm" data-testid="ext-confirm" role="alertdialog">
      <span>${escape(t(msgKey, { name }))}</span>
      <div class="ext-confirm-actions">
        <button type="button" class="primary" data-ext-confirm="yes" ${busy ? "disabled" : ""}>${t("extConfirm")}</button>
        <button type="button" data-ext-confirm="no" ${busy ? "disabled" : ""}>${t("extCancel")}</button>
      </div>
    </div>`;
  }

  function extensionsView() {
    const ext = app.ext;
    const snap = ext.data;
    const mcp = snap?.mcp ?? null;
    const ph = snap?.plugin_host ?? null;
    const pr = snap?.plugin_routes ?? null;
    const servers = mcp?.servers ?? [];
    const enabledCount = servers.filter((s) => s.enabled).length;
    const probeSupported = Boolean(mcp?.probe_supported) && !ext.probeUnsupported;
    const filterClient = ext.clientFilter;
    const queryLower = ext.query.trim().toLowerCase();
    const filteredServers = servers.filter((s) => !queryLower || String(s.name ?? "").toLowerCase().includes(queryLower));
    const visibleForFilter = filterClient === "all"
      ? enabledCount
      : servers.filter((s) => Array.isArray(s.visible_clients) && s.visible_clients.includes(filterClient)).length;

    const mcpHeaderMeta = mcp?.supported
      ? `${mcp.offline_ok === true ? `<span class="tag ok">${escape(t("extMcpOk"))}</span>` : ""}<span class="tag">${escape(t("extMcpCount", { n: servers.length }))}</span>`
      : "";

    let mcpBody = "";
    if (!snap && ext.loading) {
      mcpBody = `<p class="muted">${escape(t("unknown"))}</p>`;
    } else if (!snap && ext.snapshotError) {
      mcpBody = `<div class="ext-banner err" role="status">${escape(extErrorText(ext.snapshotError))}</div>`;
    } else if (mcp && !mcp.supported) {
      mcpBody = `<div class="ext-banner" data-testid="ext-mcp-unsupported">${escape(t("extMcpUnsupported"))}</div>`;
    } else {
      const banners = [];
      if (mcp?.error) banners.push(`<div class="ext-banner err" role="status">${escape(extErrorText(mcp.error))}</div>`);
      if (ext.mcpActionError) banners.push(`<div class="ext-banner err" data-testid="ext-mcp-error" role="status">${escape(extErrorText(ext.mcpActionError))}</div>`);
      if (mcp?.supported && !probeSupported) banners.push(`<div class="ext-banner" data-testid="ext-probe-unsupported">${escape(t("extProbeUnsupported"))}</div>`);
      if (ext.probeError) banners.push(`<div class="ext-banner err" role="status">${escape(extErrorText(ext.probeError))}</div>`);
      const clientPills = [
        `<button type="button" class="seg-btn ${filterClient === "all" ? "on" : ""}" data-ext-client="all">${escape(t("extClientAll"))}</button>`,
        ...MCP_CLIENTS.map((c) => `<button type="button" class="seg-btn ${filterClient === c ? "on" : ""}" data-ext-client="${c}">${escape(clientLabel(c))}</button>`),
      ].join("");
      const toolbar = `<div class="ext-toolbar">
        <div class="seg" role="group" aria-label="${escape(t("extClientFilter"))}">${clientPills}</div>
        ${filterClient !== "all" ? `<span class="tag live" data-testid="ext-visible-count">${escape(t("extVisibleCount", { shown: visibleForFilter, total: servers.length, client: clientLabel(filterClient) }))}</span>` : ""}
        <input type="search" class="ext-filter" data-ext-filter ${NO_AUTOFILL_ATTRS} aria-label="${escape(t("extFilterPlaceholder"))}" placeholder="${escape(t("extFilterPlaceholder"))}" value="${escape(ext.query)}">
      </div>`;
      const rowsHtml = filteredServers.length
        ? `<div class="ext-list">${filteredServers.map((s) => {
            const name = String(s.name ?? "");
            const transport = s.transport === "http" ? "http" : "stdio";
            const enabled = Boolean(s.enabled);
            const visibleList = Array.isArray(s.visible_clients) ? s.visible_clients.filter((c) => MCP_CLIENTS.includes(c)) : [];
            const scopeClients = Array.isArray(s.clients) ? s.clients.filter((c) => MCP_CLIENTS.includes(c)) : [];
            const visibleNow = filterClient === "all" ? enabled : visibleList.includes(filterClient);
            const scopeHtml = s.all_clients
              ? `<span class="tag">${escape(t("extScopeAll"))}</span>`
              : scopeClients.map((c) => `<span class="tag ${filterClient === c ? "live" : ""}">${escape(clientLabel(c))}</span>`).join("");
            const filterTag = filterClient !== "all"
              ? `<span class="tag ${visibleNow ? "ok" : ""}" data-testid="ext-visibility-badge">${escape(t(visibleNow ? "extVisibleTo" : "extHiddenFrom", { client: clientLabel(filterClient) }))}</span>`
              : "";
            const targetEnabled = !enabled;
            const busy = ext.busyTarget === `mcp:${name}`;
            const probingThis = ext.probing?.scope === "all" || (ext.probing?.scope === "server" && ext.probing.name === name);
            const probeRow = ext.probes[name];
            return `<div class="ext-row" data-testid="mcp-server" data-server="${escape(name)}">
              <div class="ext-row-top">
                <span class="dot ${enabled ? "on" : ""}"></span>
                <strong class="mono">${escape(name)}</strong>
                <span class="tag">${escape(transport)}</span>
                <span class="tag ${enabled ? "ok" : ""}">${escape(t(enabled ? "extStatusEnabled" : "extStatusDisabled"))}</span>
                ${filterTag}
                <div class="ext-row-actions">
                  ${probeSupported ? `<button type="button" data-ext-probe-server="${escape(name)}" ${!enabled || ext.probing ? "disabled" : ""}>${probingThis ? t("extProbing") : t("extProbeOne")}</button>` : ""}
                  <button type="button" data-ext-toggle-kind="mcp" data-ext-toggle-name="${escape(name)}" data-ext-toggle-next="${targetEnabled ? "1" : "0"}" ${busy ? "disabled" : ""}>${t(enabled ? "extDisable" : "extEnable")}</button>
                </div>
              </div>
              <div class="ext-meta"><span>${escape(t("extClientFilter"))}:</span>${scopeHtml}</div>
              ${confirmBar("mcp", name, targetEnabled)}
              ${probeSummary(probeRow)}
            </div>`;
          }).join("")}</div>`
        : `<p class="muted">${escape(t("extMcpEmpty"))}</p>`;
      mcpBody = `${banners.join("")}${toolbar}${rowsHtml}`;
    }

    let pluginBody = "";
    const pluginActionBanner = ext.pluginActionError
      ? `<div class="ext-banner err" data-testid="ext-plugin-error" role="status">${escape(extErrorText(ext.pluginActionError))}</div>`
      : "";
    if (!snap && ext.loading) {
      pluginBody = `<p class="muted">${escape(t("unknown"))}</p>`;
    } else if (ph && !ph.supported) {
      pluginBody = `${pluginActionBanner}<div class="ext-banner" data-testid="ext-plugin-unsupported">${escape(t("extPluginUnsupported"))}</div>`;
    } else if (ph?.error) {
      pluginBody = `${pluginActionBanner}<div class="ext-banner err" role="status">${escape(extErrorText(ph.error))}</div>`;
    } else {
      const plugins = ph?.plugins ?? [];
      const listHtml = plugins.length
        ? `<div class="ext-list">${plugins.map((p) => {
            const name = String(p.name ?? "");
            const status = ["enabled", "disabled", "changed", "unavailable"].includes(p.status) ? p.status : "unavailable";
            const dotCls = status === "enabled" ? "on" : status === "changed" ? "warn" : status === "unavailable" ? "err" : "";
            const statusBadge = status === "enabled"
              ? `<span class="tag ok">${escape(t("extStatusEnabled"))}</span>`
              : status === "disabled"
                ? `<span class="tag">${escape(t("extStatusDisabled"))}</span>`
                : status === "changed"
                  ? `<span class="tag amber" data-testid="plugin-trust-changed">${escape(t("extPluginStatusChanged"))}</span>`
                  : `<span class="tag warn" data-testid="plugin-unavailable">${escape(t("extPluginStatusUnavailable"))}</span>`;
            const metaParts = [];
            const pkg = safePackage(p.package);
            const ver = safeVersion(p.version);
            const entry = safeEntry(p.entry);
            if (pkg) metaParts.push(`<span class="mono">${escape(pkg)}${ver ? `@${escape(ver)}` : ""}</span>`);
            else if (ver) metaParts.push(`<span class="mono">v${escape(ver)}</span>`);
            if (entry) metaParts.push(`<span class="mono">${escape(entry)}</span>`);
            if (typeof p.digest_prefix === "string" && SAFE_DIGEST_PREFIX_RE.test(p.digest_prefix)) {
              metaParts.push(`<span class="mono">sha256:${escape(p.digest_prefix)}…</span>`);
            }
            const blocked = status === "changed" || status === "unavailable";
            const targetEnabled = status !== "enabled";
            const busy = ext.busyTarget === `plugin:${name}`;
            const actionBtn = blocked
              ? ""
              : `<button type="button" data-ext-toggle-kind="plugin" data-ext-toggle-name="${escape(name)}" data-ext-toggle-next="${targetEnabled ? "1" : "0"}" ${busy ? "disabled" : ""}>${t(status === "enabled" ? "extDisable" : "extEnable")}</button>`;
            const warningHtml = status === "changed"
              ? `<div class="ext-banner warn">${escape(t("extPluginChangedHelp"))}</div>`
              : status === "unavailable"
                ? `<div class="ext-banner err">${escape(t("extPluginUnavailableHelp"))}</div>`
                : "";
            return `<div class="ext-row" data-testid="plugin-item" data-plugin="${escape(name)}">
              <div class="ext-row-top">
                <span class="dot ${dotCls}"></span>
                <strong class="mono">${escape(name)}</strong>
                ${statusBadge}
                <div class="ext-row-actions">${actionBtn}</div>
              </div>
              ${metaParts.length ? `<div class="ext-meta">${metaParts.join(" · ")}</div>` : ""}
              ${warningHtml}
              ${!blocked ? confirmBar("plugin", name, targetEnabled) : ""}
            </div>`;
          }).join("")}</div>`
        : `<p class="muted">${escape(t("extPluginEmpty"))}</p>`;
      pluginBody = `${pluginActionBanner}${listHtml}`;
    }

    const routes = (pr?.routes ?? []).filter(
      (r) => typeof r.model === "string" && r.model.startsWith("plugin/") && typeof r.gateway === "string" && SAFE_LOOPBACK_RE.test(r.gateway),
    );
    const routesSection = routes.length
      ? `<h3 class="sub">${escape(t("extRoutesTitle"))}</h3><div class="ext-list">${routes.map((r) => `
          <div class="ext-row" data-testid="plugin-route">
            <div class="ext-row-top">
              <strong class="mono">${escape(r.model)}</strong>
              <span class="muted mono small">${escape(r.gateway)}</span>
              ${r.key_required ? `<span class="tag">${escape(t("extRoutesKeyRequired"))}</span>` : ""}
            </div>
          </div>`).join("")}</div>`
      : "";

    const guideClient = MCP_CLIENTS.includes(ext.guideClient) ? ext.guideClient : "codex";
    const mcpClientSupported = Boolean(mcp?.mcp_client_supported);
    const projectPath = guideClient === "openwork" ? "/abs/path/to/workspace" : "/abs/path/to/project";
    const addCmd = `magpie-rust mcp add local --client ${guideClient} -- /abs/path/to/server`;
    const mcpClientCmd = [
      `magpie-rust mcp-client preview ${guideClient} --project ${projectPath}`,
      `magpie-rust mcp-client connect ${guideClient} --project ${projectPath}`,
    ].join("\n");
    const scopeKey = {
      claude: "extQuickstartScopeClaude",
      openwork: "extQuickstartScopeOpenwork",
      codex: "extQuickstartScopeCodex",
      opencode: "extQuickstartScopeOpencode",
      gemini: "extQuickstartScopeGemini",
      cursor: "extQuickstartScopeCursor",
    }[guideClient];
    const manualSnippet = (() => {
      const cmd = "/abs/path/to/magpie-rust";
      const args = ["mcp", "serve", "--client", guideClient];
      if (guideClient === "codex") {
        return {
          file: ".codex/config.toml",
          code: `[mcp_servers.magpie-rust]\ncommand = "${cmd}"\nargs = ["mcp", "serve", "--client", "codex"]`,
        };
      }
      if (guideClient === "openwork") {
        return {
          file: "<workspace>/opencode.jsonc",
          code: JSON.stringify({ mcp: { "magpie-rust": { type: "local", command: [cmd, ...args] } } }, null, 2),
        };
      }
      if (guideClient === "opencode") {
        return {
          file: "opencode.jsonc",
          code: JSON.stringify({ mcp: { servers: { "magpie-rust": { type: "local", command: [cmd, ...args] } } } }, null, 2),
        };
      }
      const file = guideClient === "claude" ? ".mcp.json" : guideClient === "gemini" ? ".gemini/settings.json" : ".cursor/mcp.json";
      return {
        file,
        code: JSON.stringify({ mcpServers: { "magpie-rust": { command: cmd, args } } }, null, 2),
      };
    })();
    const mcpAddPluginSupported = Boolean(mcp?.mcp_add_plugin_supported);
    const pluginRegisterCmd = mcpAddPluginSupported
      ? `magpie-rust mcp add math --plugin calc --client ${guideClient}`
      : `magpie-rust mcp add calc --client ${guideClient} -- /abs/path/to/magpie-rust plugin host mcp --name calc`;
    const pluginCmd = [
      "magpie-rust plugin host inspect /abs/path/to/plugin --json",
      "magpie-rust plugin host trust --name calc /abs/path/to/plugin --sha256 REVIEWED_DIGEST",
      "magpie-rust plugin host enable --name calc",
      pluginRegisterCmd,
    ].join("\n");
    const pluginNoteKey = mcpAddPluginSupported ? "extQuickstartPluginShortNote" : "extQuickstartPluginNote";
    const guidePills = MCP_CLIENTS.map((c) => `<button type="button" class="seg-btn ${guideClient === c ? "on" : ""}" data-ext-guide-client="${c}">${escape(clientLabel(c))}</button>`).join("");

    return `
      <section class="card" data-testid="extensions">
        <div class="card-head">
          <h2>${t("extTitle")}</h2>
          <div class="ext-head-actions">
            <button type="button" data-ext-action="refresh" ${ext.loading || ext.busyTarget ? "disabled" : ""}>${t("extRefresh")}</button>
            ${probeSupported ? `<button type="button" class="primary" data-ext-probe-all ${enabledCount === 0 || ext.probing ? "disabled" : ""}>${ext.probing?.scope === "all" ? t("extProbing") : t("extProbeAll")}</button>` : ""}
          </div>
        </div>
        <p class="muted">${t("extIntro")}</p>
        ${snap && ext.snapshotError ? `<div class="ext-banner err" role="status">${escape(extErrorText(ext.snapshotError))}</div>` : ""}
      </section>
      <section class="card" data-testid="mcp-backends">
        <div class="card-head">
          <h2>${t("extMcpTitle")}</h2>
          ${mcpHeaderMeta}
          <span class="hint">${escape(t("extProbeNote"))}</span>
        </div>
        ${mcpBody}
      </section>
      <section class="card" data-testid="plugin-host">
        <div class="card-head">
          <h2>${t("extPluginTitle")}</h2>
          <span class="hint">${escape(t("extPluginHint"))}</span>
        </div>
        ${pluginBody}
        ${routesSection}
      </section>
      <section class="card" data-testid="ext-quickstart">
        <div class="card-head">
          <h2>${t("extQuickstartTitle")}</h2>
          <div class="seg" role="group">${guidePills}</div>
        </div>
        <p class="muted small">${t("extQuickstartIntro")}</p>
        <div class="ext-guide">
          <div class="ext-guide-step">
            <div class="ext-guide-head"><span>${escape(t("extQuickstartAdd"))}</span><button type="button" data-copy="ext-add">${t("copy")}</button></div>
            <pre><code data-code="ext-add">${escape(addCmd)}</code></pre>
            <span class="muted small">${escape(t("extQuickstartReplaceHint"))}</span>
          </div>
          <div class="ext-guide-step" data-testid="ext-guide-client">
            <div class="ext-guide-head"><span>${escape(t("extQuickstartClient", { client: clientLabel(guideClient) }))}</span><button type="button" data-copy="ext-connect">${t("copy")}</button></div>
            ${!mcpClientSupported ? `<div class="ext-banner" data-testid="ext-mcp-client-prereq">${escape(t("extQuickstartMcpClientPrereq"))}</div>` : ""}
            <pre><code data-code="ext-connect">${escape(mcpClientCmd)}</code></pre>
            <span class="muted small" data-testid="ext-guide-scope">${escape(t(scopeKey))}</span>
            ${!mcpClientSupported ? `<div class="ext-guide-head"><span>${escape(t("extQuickstartManual", { client: clientLabel(guideClient), file: manualSnippet.file }))}</span><button type="button" data-copy="ext-manual">${t("copy")}</button></div>
            <pre><code data-code="ext-manual">${escape(manualSnippet.code)}</code></pre>` : ""}
          </div>
          <div class="ext-guide-step" data-testid="ext-guide-plugin">
            <div class="ext-guide-head"><span>${escape(t("extQuickstartPlugin", { client: clientLabel(guideClient) }))}</span>${ph && !ph.supported ? `<span class="tag">${escape(t("extQuickstartPluginPrereq"))}</span>` : ""}<button type="button" data-copy="ext-plugin">${t("copy")}</button></div>
            <pre><code data-code="ext-plugin">${escape(pluginCmd)}</code></pre>
            <span class="muted small">${escape(t(pluginNoteKey))}</span>
          </div>
        </div>
      </section>`;
  }

  function updateSiblings(current, incoming) {
    while (current.previousSibling) current.previousSibling.remove();
    while (current.nextSibling) current.nextSibling.remove();
    const parent = incoming.parentNode;
    if (parent) {
      while (parent.firstChild && parent.firstChild !== incoming) {
        current.before(parent.firstChild);
      }
    }
    let anchor = current;
    while (incoming.nextSibling) {
      const nextNode = incoming.nextSibling;
      anchor.after(nextNode);
      anchor = nextNode;
    }
  }

  function refreshDashboard(html) {
    const list = root.querySelector(".providers");
    if (!list) return false;
    const template = document.createElement("template");
    template.innerHTML = html;
    const next = template.content.querySelector(".providers");
    if (!next || list.children.length !== next.children.length) return false;
    const buttons = [...list.querySelectorAll("[data-edit-provider]")];
    const replacements = [...next.querySelectorAll("[data-edit-provider]")];
    if (!buttons.length || buttons.length !== replacements.length ||
        !buttons.every((button, i) => button.isEqualNode(replacements[i]))) return false;
    for (let a = list, b = next; a !== root; a = a.parentNode, b = b.parentNode) {
      if (!b || a.className !== b.className || a.tagName !== b.tagName) return false;
    }
    for (const [i, button] of buttons.entries()) {
      const replacement = replacements[i];
      if (button.closest(".provider").isEqualNode(replacement.closest(".provider"))) continue;
      updateSiblings(button, replacement);
      updateSiblings(button.parentNode, replacement.parentNode);
    }
    let current = list;
    let incoming = next;
    while (current !== root) {
      updateSiblings(current, incoming);
      current = current.parentNode;
      incoming = incoming.parentNode;
    }
    return true;
  }

  function captureFormDrafts() {
    const provForm = root.querySelector('[data-form="provider"]');
    if (provForm && app.editor) {
      const draft = {};
      for (const field of provForm.querySelectorAll("[name]")) {
        draft[field.name] = field.type === "checkbox" ? Boolean(field.checked) : field.value;
      }
      app.editor.draft = draft;
    }
    const settingsForm = root.querySelector('[data-form="settings"]');
    if (settingsForm) {
      app.settingsDraft = Object.fromEntries(new FormData(settingsForm));
    }
  }

  function render(refreshing = false) {
    if (!app.skipDraftCapture) captureFormDrafts();
    app.skipDraftCapture = false;
    const activeEl = globalThis.document?.activeElement;
    const focusSel = activeEl?.matches?.("[data-ext-filter]")
      ? "[data-ext-filter]"
      : activeEl?.matches?.("[data-trace-search]")
        ? "[data-trace-search]"
        : activeEl?.matches?.("[data-provider-search]")
          ? "[data-provider-search]"
          : null;
    const selStart = focusSel ? activeEl.selectionStart : null;
    const selEnd = focusSel ? activeEl.selectionEnd : null;
    document.documentElement.lang = app.locale;
    document.title = t("appName");
    const body = app.tab === "extensions"
      ? extensionsView()
      : !app.setup?.configured
        ? offlinePool() + wizard()
        : app.tab === "setup"
          ? connect()
          : app.tab === "settings"
            ? settings()
            : dashboard();
    const noticeKind = app.notice?.kind === "error" ? "error" : app.notice?.kind === "ok" ? "ok" : "";
    const notice = app.notice ? `<div class="notice ${noticeKind}" role="status">${escape(app.notice.kind === "error" ? t("errorPrefix", { message: errorText(app.notice.text) }) : app.notice.text)}</div>` : "";
    const html = `${header()}<main>${updateBanner()}${notice}${body}</main>${footerBar(app.status)}`;
    const restoreFocus = () => {
      if (!focusSel) return;
      const el = root.querySelector(focusSel);
      if (el) {
        el.focus();
        if (selStart != null && selEnd != null) {
          try { el.setSelectionRange(selStart, selEnd); } catch {}
        }
      }
    };
    if (refreshing && refreshDashboard(html)) {
      restoreFocus();
      return;
    }
    root.innerHTML = html;
    const form = root.querySelector('[data-form="provider"]');
    if (form && app.editor?.draft) {
      for (const [name, value] of Object.entries(app.editor.draft)) {
        const next = form.elements.namedItem(name);
        if (!next) continue;
        if (next.type === "checkbox") next.checked = Boolean(value);
        else next.value = value;
      }
    }
    if (form) {
      form.querySelector("fieldset").disabled = app.editor.saving;
      form.querySelector('[role="alert"]').textContent = app.editor.error ? t(app.editor.error) : "";
    }
    const nextSettings = root.querySelector('[data-form="settings"]');
    if (app.settingsDraft && nextSettings) {
      for (const [k, v] of Object.entries(app.settingsDraft)) {
        const next = nextSettings.elements.namedItem(k);
        if (next && "value" in next) next.value = v;
      }
    }
    restoreFocus();
  }

  function expireProbe(name) {
    delete app.ext.probes[name];
    app.ext.probing?.expired.add(name);
  }

  function expireLocalProbes() {
    for (const server of app.ext.data?.mcp?.servers ?? []) {
      if (server.transport === "stdio") expireProbe(server.name);
    }
  }

  async function loadExtensions({ preserveActionErrors = false } = {}) {
    if (app.ext.loading) return;
    app.ext.loading = true;
    app.ext.snapshotError = null;
    if (!preserveActionErrors) {
      app.ext.mcpActionError = null;
      app.ext.pluginActionError = null;
      app.ext.probeError = null;
    }
    render();
    try {
      const snap = await bridge.invoke("extensions", { request: { action: "snapshot" } });
      const previous = app.ext.data;
      if (previous && !preserveActionErrors &&
          JSON.stringify(previous.plugin_host?.plugins) !== JSON.stringify(snap?.plugin_host?.plugins)) {
        expireLocalProbes();
      }
      app.ext.data = snap;
      app.ext.loaded = true;
      app.ext.probeUnsupported = !snap?.mcp?.probe_supported;
      const serverMap = new Map((snap?.mcp?.servers ?? []).map((s) => [s.name, s]));
      for (const server of previous?.mcp?.servers ?? []) {
        const current = serverMap.get(server.name);
        if (!current?.enabled || current.transport !== server.transport) expireProbe(server.name);
      }
      if (app.ext.confirm) {
        const { kind, name, enabled } = app.ext.confirm;
        if (kind === "mcp") {
          const s = serverMap.get(name);
          if (!s || Boolean(s.enabled) === enabled) app.ext.confirm = null;
        } else if (kind === "plugin") {
          const p = (snap?.plugin_host?.plugins ?? []).find((item) => item.name === name);
          if (!p || p.status === "changed" || p.status === "unavailable" || (p.status === "enabled") === enabled) {
            app.ext.confirm = null;
          }
        }
      }
    } catch (err) {
      app.ext.snapshotError = String(err?.message ?? err);
    }
    app.ext.loading = false;
    render();
  }

  async function runMcpProbe(request) {
    if (app.ext.probing) return;
    const scope = request.action === "mcp_probe_all" ? "all" : "server";
    const expired = new Set();
    app.ext.probing = { scope, name: request.name, expired };
    app.ext.probeError = null;
    render();
    try {
      const res = await bridge.invoke("extensions", { request });
      if (res && res.supported === false) {
        app.ext.probeUnsupported = true;
      } else {
        for (const row of res?.results ?? []) {
          if (typeof row?.name !== "string" || expired.has(row.name)) continue;
          if (scope === "server" && row.name !== request.name) continue;
          app.ext.probes[row.name] = row;
        }
      }
    } catch (err) {
      if (scope === "all" || !expired.has(request.name)) app.ext.probeError = String(err?.message ?? err);
    }
    app.ext.probing = null;
    render();
  }

  async function confirmExtensionToggle() {
    const c = app.ext.confirm;
    if (!c || app.ext.busyTarget || app.ext.loading) return;
    const action = `${c.kind}_${c.enabled ? "enable" : "disable"}`;
    app.ext.busyTarget = `${c.kind}:${c.name}`;
    if (c.kind === "mcp") app.ext.mcpActionError = null;
    else app.ext.pluginActionError = null;
    render();
    try {
      await bridge.invoke("extensions", { request: { action, name: c.name } });
      if (c.kind === "plugin") expireLocalProbes();
      else expireProbe(c.name);
      app.ext.confirm = null;
      app.ext.busyTarget = null;
      await loadExtensions();
      return;
    } catch (err) {
      const code = String(err?.message ?? err);
      if (c.kind === "mcp") app.ext.mcpActionError = code;
      else app.ext.pluginActionError = code;
      app.ext.busyTarget = null;
      if (code === "extPluginChanged" || code === "extPluginUnknown" || code === "extMcpUnknown") {
        app.ext.confirm = null;
        await loadExtensions({ preserveActionErrors: true });
        return;
      }
    }
    app.ext.busyTarget = null;
    render();
  }

  async function runUpdateCheck(manual = false) {
    if (app.updateChecking) return;
    app.updateChecking = true;
    if (manual) render();
    try {
      app.update = await bridge.invoke("check_update", { manual });
      if (manual) app.updateDismissed = false;
    } catch {
      if (manual) {
        app.update = {
          ...(app.update ?? {}),
          current_version: app.setup?.appVersion || app.status?.version || "",
          update_available: false,
          status: "offline",
        };
      }
    }
    app.updateChecking = false;
    render(!manual && !app.editor);
  }

  async function bindAgentRoute(agent, target) {
    if (!agent || !target || app.busy) return;
    app.busy = true;
    app.notice = null;
    render();
    try {
      await bridge.invoke("bind_agent", { agent, target });
      if (app.status) {
        app.status.agent_routes = { ...(app.status.agent_routes ?? {}), [agent]: target };
      }
      app.notice = { kind: "ok", text: t("bindSaved", { agent, target }) };
    } catch (err) {
      app.notice = { kind: "error", text: err?.message ?? String(err) };
    }
    app.busy = false;
    render();
  }

  async function refresh() {
    if (app.editor) return;
    try {
      if (app.setup?.configured && app.tab !== "settings") {
        app.clients = (await bridge.invoke("wiring", { action: "clients", client: "all" })).clients;
      }
      const gateway = await bridge.invoke("gateway_state");
      const status = gateway.running ? await bridge.invoke("gateway_status") : null;
      const names = status ? null : app.offlineProviders ??
        await bridge.invoke("provider_editor", { request: { action: "list" } });
      if (app.editor) return;
      app.gateway = gateway;
      app.status = status;
      app.offlineProviders = names;
      if (status?.in_flight_requests) {
        liveState.syncSnapshot(status.in_flight_requests);
      } else if (!gateway.running) {
        liveState.clear();
      }
      syncLiveFeed();
      if (app.gateway.error) app.notice = { kind: "error", text: app.gateway.error };
    } catch (err) {
      if (app.editor) return;
      app.notice = { kind: "error", text: String(err).startsWith("provider") ? t(err) : err.message ?? err };
    }
    render(true);
  }

  async function openProvider(name) {
    const editor = { name };
    app.editor = editor;
    app.providerNotice = null;
    render();
    try {
      editor.data = await bridge.invoke("provider_editor", { request: { action: "read", name } });
    } catch (err) {
      if (app.editor !== editor) return;
      app.editor = null;
      app.providerNotice = { name, error: true, key: String(err) };
    }
    if (app.editor === editor || !app.editor) render();
  }

  async function saveProvider(form) {
    const editor = app.editor;
    if (!editor || editor.saving) return;
    const { name, data } = editor;
    const patch = {};
    for (const [key, raw] of new FormData(form)) {
      if (key === "enabled") continue;
      const value = raw.trim();
      if (!value) continue;
      if (key === "models") {
        if (raw === data.models.join(", ")) continue;
        const models = value.split(",").map(model => model.trim());
        if (JSON.stringify(models) !== JSON.stringify(data.models)) patch.models = models;
      } else if (key === "weight" || key === "priority") {
        if (Number(value) !== data[key]) patch[key] = Number(value);
      } else if (value !== data[key]) patch[key] = value;
    }
    if (form.elements.enabled.checked !== data.enabled) patch.enabled = form.elements.enabled.checked;
    if (!Object.keys(patch).length) {
      editor.error = "providerUnchanged";
      form.querySelector('[role="alert"]').textContent = t(editor.error);
      return;
    }
    editor.saving = true;
    editor.error = null;
    form.querySelector("fieldset").disabled = true;
    form.querySelector('[role="alert"]').textContent = "";
    let result;
    try {
      result = await bridge.invoke("provider_editor", {
        request: { action: "update", name, revision: data.revision, patch },
      });
    } catch (err) {
      editor.saving = false;
      editor.error = String(err);
      render();
      return;
    }
    app.editor = null;
    app.providerNotice = { name, key: result.restart ? "providerRestart" : "providerSaved" };
    app.offlineProviders = null;
    app.setup = await bridge.invoke("load_setup").catch(() => app.setup);
    await refresh();
  }

  root.addEventListener("click", async (event) => {
    const target = event.target.closest("button");
    if (!target) return;
    if (target.dataset.wizardPreset) {
      app.wizardPreset = target.dataset.wizardPreset;
      const preset = PROVIDER_PRESETS.find((p) => p.id === app.wizardPreset);
      if (preset && app.setup) {
        app.setup = { ...app.setup, upstream: preset.url, model: preset.model };
      }
      render();
    } else if (target.dataset.action === "toggle-wizard-import") {
      app.wizardImportOpen = !app.wizardImportOpen;
      render();
    } else if (target.dataset.action === "toggle-agent-cli") {
      app.agentCliOpen = !app.agentCliOpen;
      render();
    } else if (target.dataset.agentMode && target.dataset.agentId) {
      const mode = target.dataset.agentMode;
      const agent = target.dataset.agentId;
      const st = app.status;
      if (!st) return;
      const candidates = mode === "group" ? groupTargets(st) : directTargets(st);
      const current = st.agent_routes?.[agent] ?? "";
      const alreadyInMode = mode === "group" ? current.startsWith("group/") : Boolean(current && !current.startsWith("group/"));
      if (!alreadyInMode && candidates.length) {
        await bindAgentRoute(agent, candidates[0]);
      }
    } else if (target.dataset.action === "toggle-providers-more") {
      app.providerExpanded = !app.providerExpanded;
      render();
    } else if (target.dataset.action === "toggle-traces-more") {
      app.traceExpanded = !app.traceExpanded;
      render();
    } else if (target.dataset.editProvider !== undefined) {
      if (!app.editor) await openProvider(target.dataset.editProvider);
    } else if (target.dataset.action === "cancel-provider") {
      app.editor = null;
      app.offlineProviders = null;
      await refresh();
    } else if (target.dataset.wire) {
      if (app.editor) return;
      const action = target.dataset.wire;
      const form = root.querySelector('[data-form="settings"]');
      if (form && !form.reportValidity()) return;
      const draft = form ? Object.fromEntries(new FormData(form)) : null;
      app.busy = true;
      app.notice = null;
      target.disabled = true;
      try {
        const result = await bridge.invoke("wiring", { action, client: target.dataset.client ?? "all", routes: draft });
        Object.assign(app.clients, result.clients);
        if (action === "doctor") app.diagnostics = result;
      } catch (err) {
        app.notice = { kind: "error", text: err.message ?? err };
      }
      app.busy = false;
      render();
      if (draft) {
        for (const input of root.querySelectorAll("input[name]")) input.value = draft[input.name];
      }
    } else if (target.dataset.tab) {
      if (app.editor?.saving) return;
      captureFormDrafts();
      app.tab = target.dataset.tab;
      app.manual = false;
      app.diagnostics = null;
      app.notice = null;
      render();
      if (app.tab === "extensions" && !app.ext.loaded && !app.ext.loading) {
        void loadExtensions();
      }
    } else if (target.dataset.extAction === "refresh") {
      await loadExtensions();
    } else if (target.dataset.extClient) {
      app.ext.clientFilter = target.dataset.extClient;
      render();
    } else if (target.dataset.extGuideClient) {
      app.ext.guideClient = target.dataset.extGuideClient;
      render();
    } else if (target.dataset.extProbeAll !== undefined) {
      await runMcpProbe({ action: "mcp_probe_all" });
    } else if (target.dataset.extProbeServer !== undefined) {
      await runMcpProbe({ action: "mcp_probe_server", name: target.dataset.extProbeServer });
    } else if (target.dataset.extToggleKind && target.dataset.extToggleName) {
      app.ext.confirm = {
        kind: target.dataset.extToggleKind,
        name: target.dataset.extToggleName,
        enabled: target.dataset.extToggleNext === "1",
      };
      render();
    } else if (target.dataset.extConfirm === "yes") {
      await confirmExtensionToggle();
    } else if (target.dataset.extConfirm === "no") {
      app.ext.confirm = null;
      render();
    } else if (target.dataset.action === "refresh") {
      await refresh();
    } else if (target.dataset.action === "toggle") {
      if (app.editor?.saving) return;
      app.editor = null;
      app.busy = true;
      render();
      try {
        app.gateway = await bridge.invoke(app.gateway.running ? "stop_gateway" : "start_gateway");
        app.notice = app.gateway.error ? { kind: "error", text: app.gateway.error } : null;
      } catch (err) {
        app.notice = { kind: "error", text: err.message ?? err };
      }
      app.busy = false;
      await refresh();
    } else if (target.dataset.action === "theme") {
      app.theme = isDarkTheme(app.theme) ? "light" : "dark";
      storage?.setItem?.(THEME_STORAGE_KEY, app.theme);
      applyTheme();
      render();
    } else if (target.dataset.action === "check-update") {
      await runUpdateCheck(true);
    } else if (target.dataset.updateAction) {
      const action = target.dataset.updateAction;
      if (action === "open" && app.update?.release_url) {
        try {
          await bridge.invoke("open_release_url", { url: app.update.release_url });
        } catch (err) {
          app.notice = { kind: "error", text: err.message ?? err };
          render();
        }
      } else if (action === "skip" && target.dataset.version) {
        try {
          app.update = await bridge.invoke("set_update_pref", { action: "skip", version: target.dataset.version });
          app.updateDismissed = true;
        } catch {
          app.updateDismissed = true;
        }
        render();
      } else if (action === "dismiss") {
        app.updateDismissed = true;
        if (target.dataset.version) {
          await bridge.invoke("set_update_pref", { action: "dismiss", version: target.dataset.version }).catch(() => {});
        }
        render();
      } else if (action === "clear-skip") {
        try {
          app.update = await bridge.invoke("set_update_pref", { action: "clear_skip" });
          app.updateDismissed = false;
        } catch {}
        render();
      }
    } else if (target.dataset.quotaWindow) {
      app.quotaWindow = target.dataset.quotaWindow;
      render();
    } else if (target.dataset.quotaDim) {
      app.quotaDim = target.dataset.quotaDim;
      render();
    } else if (target.dataset.traceFilter) {
      app.traceFilter = target.dataset.traceFilter;
      app.errorsOnly = app.traceFilter === "errors";
      render();
    } else if (target.dataset.action === "export-csv") {
      let csvText = null;
      try {
        csvText = await bridge.invoke("gateway_quota", { window: app.quotaWindow, format: "csv" });
      } catch {}
      const built = buildQuotaCsv(app.status, app.quotaWindow);
      const finalCsv = csvText || built.csv;
      const rowCount = Math.max(0, finalCsv.trim().split("\n").length - 1);
      if (typeof Blob !== "undefined" && typeof URL !== "undefined" && typeof URL.createObjectURL === "function" && !/jsdom/i.test(globalThis.navigator?.userAgent ?? "")) {
        const blob = new Blob([finalCsv], { type: "text/csv;charset=utf-8" });
        const url = URL.createObjectURL(blob);
        const a = document.createElement("a");
        a.href = url;
        a.download = `magpie-rust-quota-${app.quotaWindow}.csv`;
        document.body.appendChild(a);
        a.click();
        a.remove();
        setTimeout(() => URL.revokeObjectURL(url), 1000);
      }
      app.lastExportedCsv = finalCsv;
      app.notice = { kind: "ok", text: t("exportedCsv", { rows: rowCount }) };
      render();
    } else if (target.dataset.copy) {
      const codeEl = [...root.querySelectorAll("[data-code]")].find((el) => el.dataset.code === target.dataset.copy);
      const code = codeEl?.textContent ?? "";
      await globalThis.navigator?.clipboard?.writeText(code).catch(() => {});
      target.textContent = t("copied");
    }
  });

  root.addEventListener("input", (event) => {
    if (event.target.matches("[data-ext-filter]")) {
      app.ext.query = event.target.value;
      render();
    } else if (event.target.matches("[data-trace-search]")) {
      app.traceSearch = event.target.value;
      render();
    } else if (event.target.matches("[data-provider-search]")) {
      app.providerSearch = event.target.value;
      render();
    } else if (event.target.closest('[data-form="settings"], [data-form="provider"]')) {
      captureFormDrafts();
    }
  });

  root.addEventListener("toggle", event => {
    if (!event.target.matches("details") || !event.target.isConnected) return;
    const drawer = event.target.dataset.drawer;
    if (drawer === "diag") app.diagOpen = event.target.open;
    else if (drawer === "wizard-advanced") app.wizardAdvOpen = event.target.open;
    else app.manual = event.target.open;
  }, true);

  root.addEventListener("change", async (event) => {
    if (event.target.dataset.action === "locale") {
      app.locale = event.target.value;
      saveLocale(app.locale, storage);
      if (app.notice?.kind === "ok") app.notice = null;
      render();
    } else if (event.target.dataset.agentTarget) {
      const agent = event.target.dataset.agentTarget;
      const target = event.target.value;
      if (target) await bindAgentRoute(agent, target);
    } else if (event.target.dataset.action === "errors-only") {
      app.errorsOnly = Boolean(event.target.checked);
      app.traceFilter = app.errorsOnly ? "errors" : "all";
      render();
    } else if (event.target.dataset.action === "toggle-auto-update") {
      const enabled = Boolean(event.target.checked);
      try {
        app.update = await bridge.invoke("set_update_pref", { action: "set_auto", enabled });
      } catch (err) {
        app.notice = { kind: "error", text: err.message ?? err };
      }
      render();
    } else if (event.target.closest('[data-form="settings"], [data-form="provider"]')) {
      captureFormDrafts();
    }
  });

  root.addEventListener("submit", async (event) => {
    event.preventDefault();
    const form = event.target;
    if (form.dataset.form === "provider") return saveProvider(form);
    const data = Object.fromEntries(new FormData(form));
    try {
      if (form.dataset.form === "setup") {
        const result = await bridge.invoke("save_setup", { setup: data });
        app.setup = await bridge.invoke("load_setup");
        app.tab = "setup";
        app.notice = { kind: "ok", text: t("saved", { path: result.path }) };
      } else {
        const settings = Object.fromEntries(SETTINGS.map(([k]) => [k, Number(data[k])]));
        const routes = Object.fromEntries(Object.entries(data).filter(([k]) => !(k in settings)));
        await bridge.invoke("save_settings", { settings, routes });
        app.diagnostics = null;
        app.settingsDraft = null;
        app.skipDraftCapture = true;
        app.setup = await bridge.invoke("load_setup");
        app.notice = { kind: "ok", text: t("restartToApply") };
      }
    } catch (err) {
      app.notice = { kind: "error", text: err.message ?? err };
    }
    render();
  });

  app.start = async () => {
    try {
      app.setup = await bridge.invoke("load_setup");
    } catch (err) {
      app.notice = { kind: "error", text: err.message ?? err };
    }
    await refresh();
    if (app.tab === "extensions" && !app.ext.loaded) {
      await loadExtensions();
    }
    if (autoCheckUpdates) {
      void runUpdateCheck(false);
    }
    app.cooldownTimer = setInterval(() => {
      updateCooldowns();
      if (liveState.list().length && app.tab === "dashboard" && !app.editor) render(true);
    }, 1000);
    if (pollMs) resetPollTimer(pollMs);
  };
  app.stop = () => {
    clearInterval(app.cooldownTimer);
    clearInterval(app.timer);
    if (app.sseFeed) {
      app.sseFeed.close();
      app.sseFeed = null;
    }
  };
  app.render = render;
  app.refresh = refresh;
  app.loadExtensions = loadExtensions;
  app.checkUpdate = runUpdateCheck;
  return app;
}

if (typeof window !== "undefined" && document.getElementById("app") && !globalThis.__MAGPIE_RUST_NO_AUTOSTART__) {
  const params = new URLSearchParams(location.search);
  const app = createApp(document.getElementById("app"), {
    languages: params.get("lang") ? [params.get("lang")] : undefined,
    storage: params.get("lang") ? null : globalThis.localStorage,
    pollMs: params.has("static") ? 0 : 1000,
    autoCheckUpdates: !params.has("static"),
  });
  if (params.get("tab")) app.tab = params.get("tab");
  app.start();
}
