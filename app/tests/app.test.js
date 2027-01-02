import { beforeEach, describe, expect, it, vi } from "vitest";
import { validatePluginSource } from "../ui/src/plugins.js";
import { createBridge } from "../ui/src/bridge.js";
import { bytes, ms, percent, relativeExpiry, uptime } from "../ui/src/format.js";
import { LOCALES, initialLocale, messages, systemLocale, translate } from "../ui/src/i18n.js";
import { PROVIDER_PRESETS, normalizeBaseUrl } from "../ui/src/providers.js";
import { snippets } from "../ui/src/snippets.js";
import { firstRunMock, runningMock } from "./mock-status.js";

globalThis.__MAGPIE_RUST_NO_AUTOSTART__ = true;
const { createApp, escapeHtml } = await import("../ui/src/main.js");

const memoryStorage = () => {
  const data = new Map();
  return { getItem: (k) => data.get(k) ?? null, setItem: (k, v) => data.set(k, v) };
};

async function mount(mock, languages = ["en-US"], bridge = createBridge(mock)) {
  document.body.innerHTML = '<div id="root"></div>';
  const root = document.getElementById("root");
  const app = createApp(root, { bridge, storage: memoryStorage(), languages, pollMs: 0 });
  await app.start();
  return { app, root };
}

describe("single provider editor", () => {
  it("keeps the edit button clickable across a live telemetry refresh", async () => {
    const bridge = createBridge(runningMock);
    const { app, root } = await mount(runningMock, ["en"], bridge);
    const button = root.querySelector('[data-edit-provider="ollama"]');
    bridge.state.status.uptime_s++;
    bridge.state.status.usage_ledger.by_provider.ollama = { requests: 123 };
    await app.refresh();
    expect(button.isConnected).toBe(true);
    expect(button.closest(".provider").textContent).toContain("123");
    button.click();
    await vi.waitFor(() => expect(root.querySelector(".provider-editor")).not.toBeNull());
    app.stop();
  });

  async function open(bridge, name) {
    const { app, root } = await mount(runningMock, ["en"], bridge);
    expect(root.querySelector(".provider-editor")).toBeNull();
    root.querySelector(`[data-edit-provider="${name}"]`).click();
    await vi.waitFor(() => expect(root.querySelector(".provider-editor")).not.toBeNull());
    return { app, root, form: root.querySelector(".provider-editor") };
  }

  it("sends only changed fields and keeps a blank secret out of the patch", async () => {
    const bridge = createBridge(runningMock);
    const before = structuredClone(bridge.state.status.providers);
    const invoke = vi.spyOn(bridge, "invoke");
    const { app, root, form } = await open(bridge, "ollama");
    expect(form.elements.api_key.type).toBe("password");
    expect(form.elements.api_key.value).toBe("");
    form.elements.api_key.value = "   ";
    form.elements.enabled.checked = true;
    form.elements.weight.value = "4";
    await app.refresh();
    expect(form.isConnected).toBe(true);
    form.requestSubmit();
    await vi.waitFor(() => expect(root.querySelector(".provider-editor")).toBeNull());
    expect(invoke).toHaveBeenCalledWith("provider_editor", { request: {
      action: "update", name: "ollama", revision: "0", patch: { enabled: true, weight: 4 },
    } });
    expect(bridge.state.status.providers.slice(0, 3)).toEqual(before.slice(0, 3));
    expect(root.textContent).toContain("Updated 2 field(s) on ollama only.");
    app.stop();
  });

  it("preserves a draft on conflict and reloads on reopen", async () => {
    const bridge = createBridge(runningMock);
    const { app, root, form } = await open(bridge, "openai");
    expect(form.elements.api_key_env.value).toBe("");
    expect(form.textContent).not.toContain("OPENAI_API_KEY");
    form.elements.priority.value = "13";
    bridge.state.status.providers[1].revision = 1;
    bridge.state.status.providers[1].priority = 9;
    form.requestSubmit();
    await vi.waitFor(() => expect(root.textContent).toContain(messages.en.providerStale));
    expect(root.querySelector('[name="priority"]').value).toBe("13");
    root.querySelector('[data-action="cancel-provider"]').click();
    await vi.waitFor(() => expect(root.querySelector(".provider-editor")).toBeNull());
    root.querySelector('[data-edit-provider="openai"]').click();
    await vi.waitFor(() => expect(root.querySelector('[name="priority"]')?.value).toBe("9"));
    app.stop();
  });

  it("opens a stopped gateway's provider and protects OAuth settings", async () => {
    const bridge = createBridge(runningMock);
    bridge.state.running = false;
    bridge.state.status.providers[0].auth = "oauth";
    const { app, form } = await open(bridge, "anthropic");
    expect(form.elements.base_url.disabled).toBe(true);
    expect(form.elements.protocol.disabled).toBe(true);
    expect(form.querySelector('input[type="password"]')).toBeNull();
    app.stop();
  });
});

describe("i18n", () => {
  it("matches the first supported language and Chinese script", () => {
    expect(systemLocale(["zh-CN"])).toBe("zh-CN");
    expect(systemLocale(["zh-Hans-CN", "en"])).toBe("zh-CN");
    expect(systemLocale(["fr-FR", "en-US"])).toBe("fr");
    expect(systemLocale(["zh-Hant-HK"])).toBe("zh-TW");
    expect(systemLocale(["it", "ja-JP"])).toBe("ja");
    expect(systemLocale([])).toBe("en");
  });
  it("prefers a saved choice over the system language", () => {
    const storage = memoryStorage();
    storage.setItem("magpie-rust.locale", "zh-CN");
    expect(initialLocale(storage, ["en-US"])).toBe("zh-CN");
  });
  it("provides complete translations and matching placeholders in all eight languages", () => {
    expect(Object.keys(messages)).toEqual(["en", "zh-CN", "zh-TW", "ja", "ko", "es", "de", "fr"]);
    const placeholders = text => (text.match(/[{][^}]+[}]/g) ?? []).sort();
    for (const bundle of Object.values(messages)) {
      expect(Object.keys(bundle).sort()).toEqual(Object.keys(messages.en).sort());
      for (const [key, text] of Object.entries(bundle)) {
        expect(text.trim()).not.toBe("");
        expect(placeholders(text)).toEqual(placeholders(messages.en[key]));
      }
    }
  });
  it("fills placeholders", () => {
    expect(translate("en", "running", { address: "127.0.0.1:8787" })).toBe("Running on 127.0.0.1:8787");
  });
});

describe("format", () => {
  it("formats bytes, durations and percentages", () => {
    expect(bytes(512)).toBe("512 B");
    expect(bytes(1048576)).toBe("1.0 MiB");
    expect(ms(0.21)).toBe("210 µs");
    expect(ms(412.6)).toBe("413 ms");
    expect(percent(29, 32)).toBe(91);
    expect(percent(40, 32)).toBe(100);
    const now = Date.UTC(2026, 11, 25, 12, 0, 0);
    expect(relativeExpiry(now / 1000 + 7200, now)).toEqual({ state: "future", label: "2h" });
    expect(relativeExpiry(now / 1000 + 3900, now)).toEqual({ state: "future", label: "1h 5m" });
    expect(relativeExpiry(now / 1000 - 600, now)).toEqual({ state: "past", label: "10m" });
    expect(relativeExpiry(null, now)).toBeNull();
  });
});

describe("client snippets", () => {
  it("quotes a literal config directory for both client commands", () => {
    const [, codex, opencode] = snippets({ listen: "127.0.0.1:8787", model: "demo", configDir: "/Users/O'Brien/工作 $dir" });
    expect(codex.code).toContain("cp -i '/Users/O'\\''Brien/工作 $dir'/codex.config.toml");
    expect(opencode.code).toContain("OPENCODE_CONFIG='/Users/O'\\''Brien/工作 $dir'/opencode.json");
  });

  it("match the README setup for each client", () => {
    const [claude, codex, opencode, gemini] = snippets({ listen: "127.0.0.1:9000", model: "m", configDir: "~/.config/magpie-rust" });
    expect(claude.code).toContain("ANTHROPIC_BASE_URL=http://127.0.0.1:9000");
    expect(codex.code).toContain("magpie-rust.config.toml");
    expect(codex.code).toContain("codex --profile magpie-rust");
    expect(opencode.code).toContain("OPENCODE_CONFIG=~/.config/magpie-rust/opencode.json");
    expect(gemini.code).toContain("GOOGLE_GEMINI_BASE_URL=http://127.0.0.1:9000");
  });
});

describe("app", () => {
  beforeEach(() => {
    document.body.innerHTML = "";
  });

  it("shows the setup wizard on first run, then the client commands", async () => {
    const { root } = await mount(firstRunMock);
    expect(root.querySelector('[data-testid="wizard"]')).not.toBeNull();
    expect(root.querySelector('[data-action="toggle"]').disabled).toBe(true);
    const form = root.querySelector('[data-form="setup"]');
    form.querySelector('[name="upstream"]').value = "http://127.0.0.1:8080";
    form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    await new Promise((r) => setTimeout(r, 0));
    expect(root.querySelector('[data-testid="connect"]')).not.toBeNull();
    expect(root.textContent).toContain("ANTHROPIC_BASE_URL=http://127.0.0.1:8787");
    expect(root.textContent).toContain("~/.config/magpie-rust/magpie-rust.env");
  });

  it("starts and stops the gateway", async () => {
    const { root } = await mount({ ...runningMock, running: false });
    expect(root.querySelector('[data-testid="not-running"]')).not.toBeNull();
    root.querySelector('[data-action="toggle"]').click();
    await new Promise((r) => setTimeout(r, 0));
    expect(root.querySelector('[data-testid="gateway-state"]').textContent).toContain("Running on 127.0.0.1:8787");
    root.querySelector('[data-action="toggle"]').click();
    await new Promise((r) => setTimeout(r, 0));
    expect(root.querySelector('[data-testid="gateway-state"]').textContent).toBe("Stopped");
  });

  it("renders budgets, upstream, latency and blocked requests in red with the reason", async () => {
    const { root } = await mount(runningMock);
    expect(root.querySelectorAll('[data-testid="task"]')).toHaveLength(3);
    const bars = [...root.querySelectorAll('[role="progressbar"]')].map((b) => b.getAttribute("aria-valuenow"));
    expect(bars).toContain("100");
    expect(root.querySelector(".meter span.full")).not.toBeNull();
    expect(root.querySelector('[data-testid="upstream"]').textContent).toContain("Reachable");
    expect(root.querySelector('[data-testid="latency"]').textContent).toContain("p50 413 ms");
    const blocked = root.querySelectorAll("tr.blocked");
    expect(blocked).toHaveLength(2);
    expect(blocked[0].textContent).toContain("blocked: duplicate_request");
    expect(root.querySelectorAll('[data-testid="request-row"]')).toHaveLength(5);
  });

  it("switches language by hand and follows the system language by default", async () => {
    const zh = await mount(runningMock, ["zh-CN"]);
    expect(zh.root.textContent).toContain("任务预算");
    const select = zh.root.querySelector('[data-action="locale"]');
    select.value = "en";
    select.dispatchEvent(new Event("change", { bubbles: true }));
    expect(zh.root.textContent).toContain("Task budgets");
    expect(document.documentElement.lang).toBe("en");
  });

  it.each(Object.keys(messages))("renders every screen and errors in %s", async (locale) => {
    const strings = messages[locale];
    const setup = await mount(firstRunMock, [locale]);
    expect(setup.root.textContent).toContain(strings.wizardIntro);
    const { root, app } = await mount(runningMock, [locale]);
    expect(root.querySelectorAll('[data-action="locale"] option')).toHaveLength(8);
    expect(document.documentElement.lang).toBe(locale);
    expect(root.textContent).toContain(strings.tasks);
    expect(root.textContent).toContain(strings.reachable);
    root.querySelector('[data-tab="providers"]').click();
    expect(root.textContent).toContain(strings.providersTabIntro);
    root.querySelector('[data-tab="plugins"]').click();
    await new Promise((r) => setTimeout(r, 0));
    expect(root.textContent).toContain(strings.extIntro);
    root.querySelector('[data-tab="settings"]').click();
    expect(root.textContent).toContain(strings.duplicateWindowMs);
    app.notice = { kind: "error", text: "Magpie-Rust Desktop only listens on 127.0.0.1 or ::1" };
    app.render();
    expect(root.querySelector(".notice").textContent).toContain(strings.loopbackOnly);
  });

  it("saves settings", async () => {
    const bridge = createBridge(runningMock);
    document.body.innerHTML = '<div id="root"></div>';
    const root = document.getElementById("root");
    const app = createApp(root, { bridge, storage: memoryStorage(), languages: ["en"], pollMs: 0 });
    await app.start();
    root.querySelector('[data-tab="settings"]').click();
    const form = root.querySelector('[data-form="settings"]');
    form.querySelector('[name="max_task_requests"]').value = "8";
    form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    await new Promise((r) => setTimeout(r, 0));
    expect(bridge.state.setup.settings.max_task_requests).toBe(8);
    expect(root.textContent).toContain("Restart the gateway to apply");
  });
});

it("shows route history, changes client wiring (including Gemini) and runs diagnostics without false port conflict", async () => {
  const { root } = await mount(runningMock);
  expect(root.querySelector('[data-testid="routes"]').textContent).toContain("http_503");
  expect(root.textContent).toContain("api.deepseek.com");
  root.querySelector('[data-client="codex"]').click();
  await new Promise(resolve => setTimeout(resolve, 0));
  expect(root.querySelector('[data-client="codex"]').dataset.wire).toBe("connect");
  root.querySelector('[data-client="gemini"]').click();
  await new Promise(resolve => setTimeout(resolve, 0));
  expect(root.querySelector('[data-client="gemini"]').dataset.wire).toBe("disconnect");
  root.querySelector('[data-wire="doctor"]').click();
  await new Promise(resolve => setTimeout(resolve, 0));
  expect(root.textContent).toContain("Running on 127.0.0.1:8787");
  expect(root.textContent).not.toContain("Port in use");
});

it("reports external port conflicts and registry errors in diagnostics", async () => {
  const { root } = await mount({
    ...runningMock,
    running: false,
    doctor: {
      port_available: false,
      gateway_running: false,
      registry_error: "invalid magpie.json: expected value",
      upstreams: [],
    },
  });
  root.querySelector('[data-wire="doctor"]').click();
  await new Promise(resolve => setTimeout(resolve, 0));
  expect(root.textContent).toContain("Port in use");
  expect(root.textContent).toContain("invalid magpie.json");
});

it("keeps unsaved settings while checking the proposed route", async () => {
  const {root} = await mount(runningMock);
  root.querySelector('[data-tab="settings"]').click();
  root.querySelector('[name="fallback"]').value = "http://127.0.0.1:9000";
  root.querySelector('[data-wire="doctor"]').click();
  await new Promise(resolve => setTimeout(resolve, 0));
  expect(root.querySelector('[name="fallback"]').value).toBe("http://127.0.0.1:9000");
});

it("shows agent routes, provider pool, failover groups, profiles and the usage ledger", async () => {
  const { root } = await mount(runningMock);
  const agents = root.querySelector('[data-testid="agents"]').textContent;
  expect(agents).toContain("group/opus-pool");
  expect(agents).toContain("Gemini CLI");
  expect(root.querySelectorAll('[data-testid="provider"]')).toHaveLength(4);
  expect(root.querySelector('[data-testid="routes"]').textContent).toContain("5×429");
  expect(root.querySelectorAll('[data-testid="group"]')).toHaveLength(2);
  expect(root.querySelector(".profile.on").textContent).toContain("work");
  expect(root.querySelector('[data-testid="quota"]').textContent).toContain("1.11M");
  expect(root.querySelector('[data-testid="gate"]').textContent).toContain("Armed");
});

it("renders OAuth subscription providers with OAuth badge and without false missing-key warning", async () => {
  const oauthMock = {
    ...runningMock,
    status: {
      ...runningMock.status,
      providers: [
        {
          name: "codex-oauth",
          protocol: "openai-responses",
          auth: "oauth",
          base_url: "https://chatgpt.com/backend-api/codex",
          models: ["gpt-5.3-codex"],
          priority: 50,
          weight: 1,
          enabled: true,
          api_key_configured: true,
          api_key_source: "oauth:codex",
          oauth: { provider: "codex", configured: true, status: "valid", has_refresh_token: true },
        },
      ],
    },
  };
  const { root } = await mount(oauthMock);
  const prov = root.querySelector('[data-testid="provider"]');
  expect(prov.textContent).toContain("codex-oauth");
  expect(prov.textContent).toContain("OAuth");
  expect(prov.textContent).not.toContain("No key");
  expect(prov.querySelector(".dot.on")).not.toBeNull();
});

describe("updates", () => {
  it("shows a non-intrusive update banner that can be opened, skipped, or dismissed", async () => {
    const mock = {
      ...runningMock,
      update: {
        current_version: "0.9.2",
        latest_version: "0.9.3",
        update_available: true,
        status: "update_available",
        cached: true,
        auto_check: true,
        skipped_version: null,
        dismissed_version: null,
        release_url: "https://github.com/wnzai/magpie-rust/releases/tag/v0.9.3",
        install_method: "desktop-macos",
        upgrade_command: "curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/v0.9.3/scripts/install.sh | sh -s -- --desktop v0.9.3",
      },
    };
    const bridge = createBridge(mock);
    document.body.innerHTML = '<div id="root"></div>';
    const root = document.getElementById("root");
    const app = createApp(root, { bridge, storage: memoryStorage(), languages: ["en"], pollMs: 0 });
    await app.start();
    await new Promise((r) => setTimeout(r, 0));

    const banner = root.querySelector('[data-testid="update-banner"]');
    expect(banner).not.toBeNull();
    expect(banner.textContent).toContain("v0.9.3");

    // Clicking Download opens verified release page (never silent install).
    banner.querySelector('[data-update-action="open"]').click();
    await new Promise((r) => setTimeout(r, 0));
    expect(bridge.state.openedUrls).toEqual(["https://github.com/wnzai/magpie-rust/releases/tag/v0.9.3"]);

    // Skipping persists skipped_version and hides the banner.
    banner.querySelector('[data-update-action="skip"]').click();
    await new Promise((r) => setTimeout(r, 0));
    expect(bridge.state.update.skipped_version).toBe("0.9.3");
    expect(root.querySelector('[data-testid="update-banner"]')).toBeNull();

    // Settings tab allows clearing skip, toggling auto-check, and manual checking.
    root.querySelector('[data-tab="settings"]').click();
    const updates = root.querySelector('[data-testid="updates"]');
    expect(updates.textContent).toContain("Clear skipped version");
    updates.querySelector('[data-update-action="clear-skip"]').click();
    await new Promise((r) => setTimeout(r, 0));
    expect(bridge.state.update.skipped_version).toBeNull();

    const toggle = root.querySelector('[data-action="toggle-auto-update"]');
    toggle.checked = false;
    toggle.dispatchEvent(new Event("change", { bubbles: true }));
    await new Promise((r) => setTimeout(r, 0));
    expect(bridge.state.update.auto_check).toBe(false);
  });

  it("handles offline and rate-limited manual update checks cleanly without blocking", async () => {
    const offlineMock = {
      ...runningMock,
      update: {
        current_version: "0.9.2",
        latest_version: null,
        update_available: false,
        status: "offline",
        cached: false,
        auto_check: true,
        skipped_version: null,
        dismissed_version: null,
        release_url: "https://github.com/wnzai/magpie-rust/releases/latest",
        install_method: "desktop-macos",
        upgrade_command: "",
      },
    };
    const { root } = await mount(offlineMock);
    await new Promise((r) => setTimeout(r, 0));
    expect(root.querySelector('[data-testid="update-banner"]')).toBeNull();
    root.querySelector('[data-tab="settings"]').click();
    expect(root.querySelector('[data-testid="updates"]').textContent).toContain("Offline");
  });

  it("displays detected install channel and channel-aware upgrade command", async () => {
    const brewMock = {
      ...runningMock,
      update: {
        current_version: "0.11.0",
        latest_version: "0.11.1",
        update_available: true,
        status: "update_available",
        cached: true,
        auto_check: true,
        skipped_version: null,
        dismissed_version: null,
        release_url: "https://github.com/wnzai/magpie-rust/releases/tag/v0.11.1",
        install_method: "homebrew",
        upgrade_command: "brew update && brew upgrade wnzai/tap/magpie-rust",
      },
    };
    const { root } = await mount(brewMock);
    await new Promise((r) => setTimeout(r, 0));
    expect(root.querySelector('[data-testid="update-banner"]').textContent).toContain("Homebrew");
    root.querySelector('[data-tab="settings"]').click();
    const updates = root.querySelector('[data-testid="updates"]');
    expect(updates.querySelector('[data-testid="update-channel"]').textContent).toContain("Homebrew");
    expect(updates.textContent).toContain("brew update && brew upgrade wnzai/tap/magpie-rust");
  });
});

describe("v0.11.0 OAuth subscriptions, hybrid failover, theme toggle, and zero-PII guard", () => {
  it("visualizes OAuth expiry/refresh states and hybrid subscription-to-API failover chains", async () => {
    const nowS = Math.floor(Date.now() / 1000);
    const hybridMock = {
      ...runningMock,
      status: {
        ...runningMock.status,
        providers: [
          {
            name: "codex-oauth",
            protocol: "openai-responses",
            auth: "oauth",
            base_url: "https://chatgpt.com/backend-api/codex",
            models: ["gpt-5.3-codex"],
            priority: 10,
            weight: 1,
            enabled: true,
            api_key_configured: true,
            api_key_source: "oauth:codex",
            oauth: { provider: "codex", configured: true, status: "valid", has_refresh_token: true, expires_at_unix_s: nowS + 7200, expired: false, plan: "plus" },
          },
          {
            name: "claude-oauth",
            protocol: "anthropic",
            auth: "oauth",
            base_url: "https://api.anthropic.com",
            models: ["claude-sonnet-4-5"],
            priority: 20,
            weight: 1,
            enabled: true,
            api_key_configured: true,
            api_key_source: "oauth:claude",
            oauth: { provider: "claude", configured: true, status: "expiring_soon", has_refresh_token: true, expires_at_unix_s: nowS + 180, expired: false, plan: "max" },
          },
          {
            name: "gemini-oauth",
            protocol: "openai",
            auth: "oauth",
            base_url: "https://generativelanguage.googleapis.com",
            models: ["gemini-2.5-pro"],
            priority: 30,
            weight: 1,
            enabled: true,
            api_key_configured: true,
            api_key_source: "oauth:gemini",
            oauth: { provider: "gemini", configured: true, status: "expired", has_refresh_token: false, expires_at_unix_s: nowS - 600, expired: true, plan: null },
          },
          {
            name: "openai",
            protocol: "openai-responses",
            auth: "api-key",
            base_url: "https://api.openai.com",
            models: ["gpt-5.5"],
            priority: 40,
            weight: 1,
            enabled: true,
            api_key_configured: true,
            api_key_source: "env:OPENAI_API_KEY",
          },
        ],
        groups: [
          {
            name: "sub-hybrid",
            strategy: "failover",
            targets: [
              { provider: "codex-oauth", model: "gpt-5.3-codex", spec: "codex-oauth/gpt-5.3-codex" },
              { provider: "gemini-oauth", model: "gemini-2.5-pro", spec: "gemini-oauth/gemini-2.5-pro" },
              { provider: "openai", model: "gpt-5.5", spec: "openai/gpt-5.5" },
            ],
          },
        ],
      },
    };
    const { root } = await mount(hybridMock);
    const providers = [...root.querySelectorAll('[data-testid="provider"]')];
    expect(providers).toHaveLength(4);
    expect(providers[0].textContent).toContain("OAuth · codex");
    expect(providers[0].textContent).toContain("plus");
    expect(providers[0].textContent).toContain("Valid");
    expect(providers[0].querySelector(".dot.on")).not.toBeNull();

    expect(providers[1].textContent).toContain("Expiring soon");
    expect(providers[1].textContent).toContain("magpie-rust auth refresh claude-oauth");
    expect(providers[1].querySelector(".dot.warn")).not.toBeNull();

    expect(providers[2].textContent).toContain("Expired");
    expect(providers[2].textContent).toContain("magpie-rust auth import gemini");
    expect(providers[2].querySelector(".dot.err")).not.toBeNull();

    const hybridBadge = root.querySelector('[data-testid="hybrid-badge"]');
    expect(hybridBadge).not.toBeNull();
    expect(hybridBadge.textContent).toContain("Hybrid");
    const groupText = root.querySelector('[data-testid="group"]').textContent;
    expect(groupText).toContain("SUB");
    expect(groupText).toContain("API");
    expect(root.querySelector(".chain li.is-expired")).not.toBeNull();
  });

  it("never renders sensitive OAuth tokens, emails, account IDs, or unsafe plan values", async () => {
    const piiTokens = [
      "eyJ_SECRET_ACCESS_TOKEN_123",
      "rt_SECRET_REFRESH_TOKEN_456",
      "id_SECRET_ID_TOKEN_789",
      "acct_SECRET_ACCOUNT_ID_000",
      "owner-secret@example.invalid",
      "sk-SECRET-INLINE-KEY-999",
    ];
    const poisonedMock = {
      ...runningMock,
      status: {
        ...runningMock.status,
        providers: [
          {
            name: "codex-oauth",
            protocol: "openai-responses",
            auth: "oauth",
            base_url: "https://chatgpt.com/backend-api/codex",
            enabled: true,
            api_key: piiTokens[5],
            api_key_configured: true,
            oauth: {
              provider: "codex",
              configured: true,
              status: "valid",
              has_refresh_token: true,
              access_token: piiTokens[0],
              refresh_token: piiTokens[1],
              id_token: piiTokens[2],
              account_id: piiTokens[3],
              email: piiTokens[4],
              plan: piiTokens[4], // email-shaped plan must be rejected by safePlan
            },
          },
        ],
      },
    };
    const { root } = await mount(poisonedMock);
    const html = root.innerHTML;
    const text = root.textContent;
    for (const secret of piiTokens) {
      expect(html).not.toContain(secret);
      expect(text).not.toContain(secret);
    }
  });

  it("toggles and persists light/dark theme cleanly", async () => {
    const storage = memoryStorage();
    document.body.innerHTML = '<div id="root"></div>';
    const root = document.getElementById("root");
    const app = createApp(root, { bridge: createBridge(runningMock), storage, languages: ["en"], pollMs: 0 });
    await app.start();
    const themeBtn = root.querySelector('[data-action="theme"]');
    expect(themeBtn).not.toBeNull();
    themeBtn.click();
    expect(document.documentElement.dataset.theme).toBe("dark");
    expect(storage.getItem("magpie-rust.theme")).toBe("dark");
    root.querySelector('[data-action="theme"]').click();
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(storage.getItem("magpie-rust.theme")).toBe("light");
    delete document.documentElement.dataset.theme;
  });

  it("escapes HTML and attribute characters (& < > \" ' `) against malicious provider, version, and error strings", async () => {
    expect(escapeHtml(`a&b<c>d"e'f\`g`)).toBe("a&amp;b&lt;c&gt;d&quot;e&#39;f&#96;g");
    const maliciousProvider = `evil"'/><img src=x onerror=1>`;
    const maliciousVersion = `0.12.0"' data-pwn="1"><svg onload=1>`;
    const maliciousError = `boom'"><script>window.__xss=1</script>`;
    const xssMock = {
      ...runningMock,
      status: {
        ...runningMock.status,
        providers: [
          {
            name: maliciousProvider,
            protocol: `openai"'><b id="pwn">`,
            auth: "oauth",
            base_url: "https://example.invalid",
            enabled: true,
            api_key_configured: true,
            oauth: { provider: "codex", configured: true, status: "expired", has_refresh_token: true },
          },
        ],
        upstream: { reachable: false, error: maliciousError },
      },
      update: {
        current_version: "0.11.0",
        latest_version: maliciousVersion,
        update_available: true,
        status: "update_available",
        cached: true,
        auto_check: true,
        skipped_version: null,
        dismissed_version: null,
        release_url: "https://github.com/wnzai/magpie-rust/releases/latest",
        install_method: `homebrew'"><img src=x>`,
        upgrade_command: `brew upgrade '"><img src=x>`,
      },
    };
    const { root } = await mount(xssMock);
    await new Promise((r) => setTimeout(r, 0));
    expect(root.querySelector("img[src='x']")).toBeNull();
    expect(root.querySelector("svg[onload]")).toBeNull();
    expect(root.querySelector("script")).toBeNull();
    expect(root.querySelector("#pwn")).toBeNull();
    const skipBtn = root.querySelector('[data-update-action="skip"]');
    expect(skipBtn).not.toBeNull();
    expect(skipBtn.dataset.version).toBe(maliciousVersion);
    expect(skipBtn.hasAttribute("data-pwn")).toBe(false);
    expect(root.querySelector('[data-testid="provider"]').textContent).toContain(maliciousProvider);
    expect(root.querySelector('[data-testid="upstream"]').textContent).toContain(maliciousError);
  });
});

describe("observability dashboard", () => {
  it("renders 80%/90% alerts, today/7d/all windows, model/client breakdowns, cache savings, rate-limit bars, errors-only filter, and CSV export", async () => {
    const { app, root } = await mount(runningMock);

    // Alerts banner (critical + warning)
    const alerts = root.querySelector('[data-testid="quota-alerts"]');
    expect(alerts).not.toBeNull();
    expect(alerts.textContent).toContain("92.0%");
    expect(alerts.textContent).toContain("85.0%");

    // Rate-limit windows with progress bars and countdowns
    const winCard = root.querySelector('[data-testid="quota-windows"]');
    expect(winCard).not.toBeNull();
    expect(winCard.textContent).toContain("codex_primary");
    expect(winCard.textContent).toContain("resets in 2m 5s");

    // Switch window to Today and verify Today spend & cache savings
    root.querySelector('[data-quota-window="today"]').click();
    const quota = root.querySelector('[data-testid="quota"]').textContent;
    expect(quota).toContain("$1.42");
    expect(quota).toContain("$0.9600");
    expect(quota).toContain("hit 75.0%");

    // Switch dimension to Model and Client
    root.querySelector('[data-quota-dim="model"]').click();
    expect(root.querySelector('[data-testid="usage-breakdown"]').textContent).toContain("claude-opus-5-5");
    root.querySelector('[data-quota-dim="client"]').click();
    expect(root.querySelector('[data-testid="usage-breakdown"]').textContent).toContain("Claude Code");

    // Export CSV generates RFC-4180 CSV with model & client dimensions
    root.querySelector('[data-action="export-csv"]').click();
    await new Promise((r) => setTimeout(r, 0));
    expect(app.lastExportedCsv).toContain("window,dimension,name,requests,");
    expect(app.lastExportedCsv).toContain("today,model,claude-opus-5-5,");
    expect(app.lastExportedCsv).toContain("today,client,Claude Code,");

    // Errors-only filter restricts request stream to blocked/error rows
    const errToggle = root.querySelector('[data-action="errors-only"]');
    errToggle.checked = true;
    errToggle.dispatchEvent(new Event("change", { bubbles: true }));
    expect(root.querySelectorAll('[data-testid="request-row"]')).toHaveLength(2);
  });
});

describe("dashboard attribution and cooldowns", () => {
  it.each([undefined, null, NaN, Infinity, -Infinity])("handles missing or non-finite uptime %s", (value) => {
    expect(uptime(value)).toBe("—");
  });

  it.each([["en", "429 cooldown", "Unpriced"], ["zh-CN", "429 冷却", "未定价"]])(
    "shows escaped, active cooldowns and distinguishes attempts in %s",
    async (locale, label, price) => {
      const mock = structuredClone(runningMock);
      const st = mock.status;
      st.uptime_s = undefined;
      st.cooldowns = [
        { key: '<img src=x onerror="alert(1)">', until_unix_ms: Date.now() + 60000 },
        { key: "expired", until_unix_ms: Date.now() - 1000 },
      ];
      st.usage_windows.today = { requests: 2, failovers: 1, unpriced_requests: 1 };
      st.burn_rate = { samples: 1, observed_seconds: 2, tokens_per_minute: 7671 };
      st.recent_requests = [{ ...st.recent_requests[1], request_model: "openai/gpt-5.5", status: 429, priced: false, cost_usd: 0, flags: [] }];
      const { app, root } = await mount(mock, [locale]);
      app.stop();
      root.querySelector('[data-quota-window="today"]').click();
      const badge = root.querySelector('[data-testid="cooldown"]');
      expect(badge.textContent).toContain(label);
      expect(badge.textContent).toContain("<img");
      expect(badge.querySelector("img")).toBeNull();
      expect(root.querySelectorAll('[data-testid="cooldown"]')).toHaveLength(1);
      const row = root.querySelector('[data-testid="request-row"]');
      expect(row.textContent).not.toContain("→");
      expect(row.lastElementChild.textContent).toContain("429");
      expect(row.textContent).toContain(price);
      const quota = root.querySelector('[data-testid="quota"]').textContent;
      expect(quota).toContain(price);
      expect(quota).toContain("2s");
      expect(quota).not.toContain("7671 tok/min");
      expect(quota).toContain(locale === "en" ? "1 client request · 2 upstream attempts" : "1 次客户端请求 · 2 次上游尝试");
      expect(root.textContent).not.toContain("NaNs");
    },
  );

  it("renders OAuth source/refresh health, window-scoped breakdowns, task tokens, and trace filters", async () => {
    const mock = structuredClone(runningMock);
    const st = mock.status;
    st.current_provider = "openai";
    st.providers[0].auth = "oauth";
    st.providers[0].oauth = {
      provider: "claude",
      configured: true,
      status: "valid",
      has_refresh_token: true,
      expires_in_seconds: 5400,
      import_source: "claude",
      plan: "max",
      refresh_health: { state: "healthy", success_count: 2, failure_count: 0 },
    };
    st.usage_windows.today.by_provider = {
      openai: { requests: 12, input_tokens: 50000, output_tokens: 2000, total_tokens: 52000, cost_usd: 0.42 },
    };
    st.tasks[0].total_tokens = 853200;
    st.tasks[0].cache_read_tokens = 600000;
    st.tasks[0].cost_usd = 1.25;
    st.recent_requests[1].failover_from = "anthropic";
    st.recent_requests[1].failover_reason = "http_429";

    const { app, root } = await mount(mock, ["en"]);
    app.stop();

    // OAuth source & healthy refresh state rendered
    const firstProv = root.querySelector('[data-testid="provider"]');
    expect(firstProv.textContent).toContain("source: claude");
    expect(firstProv.textContent).toContain("Refresh healthy");

    // Task tokens & cost rendered
    expect(root.querySelector('[data-testid="task"]').textContent).toContain("total 853.2k");
    expect(root.querySelector('[data-testid="task"]').textContent).toContain("$1.25");

    // Failover source & reason displayed in recent requests
    expect(root.querySelector('[data-testid="recent-requests"]').textContent).toContain("failover:anthropic(http_429)");

    // Window switching updates breakdown rows to Today's by_provider
    root.querySelector('[data-quota-window="today"]').click();
    const breakdown = root.querySelector('[data-testid="usage-breakdown"]').textContent;
    expect(breakdown).toContain("openai");
    expect(breakdown).toContain("52.0k");
    expect(breakdown).not.toContain("deepseek");

    // Trace filter pills work for Failovers and Blocked
    root.querySelector('[data-trace-filter="failover"]').click();
    expect(root.querySelectorAll('[data-testid="request-row"]')).toHaveLength(1);
    root.querySelector('[data-trace-filter="blocked"]').click();
    expect(root.querySelectorAll('[data-testid="request-row"]')).toHaveLength(2);
    root.querySelector('[data-trace-filter="all"]').click();
    expect(root.querySelectorAll('[data-testid="request-row"]')).toHaveLength(5);
  });

  it("marks only current_provider as Current and shows amber cooldown state for cooling same-origin provider", async () => {
    const mock = structuredClone(runningMock);
    const now = Date.now();
    mock.status.current_provider = "anth-backup";
    mock.status.current_upstream = "http://127.0.0.1:53303/pok";
    mock.status.providers = [
      {
        name: "anth-backup",
        protocol: "anthropic",
        base_url: "http://127.0.0.1:53303",
        auth: "api-key",
        api_key_configured: true,
        enabled: true,
        priority: 100,
        weight: 1,
        models: ["claude-opus-5-5"],
      },
      {
        name: "anth-primary",
        protocol: "anthropic",
        base_url: "http://127.0.0.1:53303",
        auth: "api-key",
        api_key_configured: true,
        enabled: true,
        priority: 100,
        weight: 1,
        models: ["claude-opus-5-5"],
      },
    ];
    mock.status.cooldowns = [
      {
        key: "anth-primary",
        provider: "anth-primary",
        reason: "rate_limited",
        retry_after_seconds: 60,
        remaining_seconds: 46,
        until_unix_ms: now + 46_000,
        started_unix_ms: now - 14_000,
      },
    ];
    mock.status.rate_limits = [
      {
        provider: "anth-backup",
        window: "requests",
        limit: 100,
        remaining: 72,
        used_percent: 28,
        unit: "requests",
        reset_in_seconds: 105,
      },
    ];

    const { app, root } = await mount(mock, ["en"]);
    app.stop();

    const currentTags = root.querySelectorAll('[data-testid="provider-current"]');
    expect(currentTags).toHaveLength(1);

    const rows = [...root.querySelectorAll('[data-testid="provider"]')];
    const backupRow = rows.find((r) => r.textContent.includes("anth-backup"));
    const primaryRow = rows.find((r) => r.textContent.includes("anth-primary"));
    expect(backupRow).toBeTruthy();
    expect(primaryRow).toBeTruthy();

    expect(backupRow.querySelector('[data-testid="provider-current"]')).not.toBeNull();
    expect(backupRow.querySelector(".dot").classList.contains("on")).toBe(true);
    expect(backupRow.querySelector('[data-testid="provider-cooldown"]')).toBeNull();

    expect(primaryRow.querySelector('[data-testid="provider-current"]')).toBeNull();
    expect(primaryRow.querySelector(".dot").classList.contains("warn")).toBe(true);
    expect(primaryRow.querySelector(".dot").classList.contains("on")).toBe(false);
    const cdTag = primaryRow.querySelector('[data-testid="provider-cooldown"]');
    expect(cdTag).not.toBeNull();
    expect(cdTag.textContent).toContain("429 cooldown");
    expect(cdTag.textContent).toContain("46s");

    const winLabel = root.querySelector('[data-testid="quota-window"] .budget-head span');
    expect(winLabel.getAttribute("title")).toBe("anth-backup · requests");
  });

  it("built-in web dashboard marks only current_provider as Serving, warns on cooldown provider, and keeps rate-limit label wide", async () => {
    const fs = await import("node:fs");
    const path = await import("node:path");
    const rsPath = path.resolve(process.cwd(), "../src/dashboard_html.rs");
    const raw = fs.readFileSync(rsPath, "utf8");
    const html = raw.split('r##"')[1].split('"##;')[0];
    expect(html).toContain("#windows .bar-row{grid-template-columns:minmax(0,max-content)");

    const now = Date.now();
    const statusPayload = {
      current_provider: "anth-backup",
      current_upstream: "http://127.0.0.1:53303/pok",
      failover_count: 1,
      providers: [
        { name: "anth-backup", protocol: "anthropic", base_url: "http://127.0.0.1:53303", auth: "api-key", api_key_configured: true, enabled: true },
        { name: "anth-primary", protocol: "anthropic", base_url: "http://127.0.0.1:53303", auth: "api-key", api_key_configured: true, enabled: true },
      ],
      cooldowns: [
        { key: "anth-primary", provider: "anth-primary", remaining_seconds: 46, until_unix_ms: now + 46_000 },
      ],
      groups: [],
      failovers: [],
      tasks: [],
      usage_ledger: { by_provider: {} },
    };
    const quotaPayload = {
      totals: { input_tokens: 2400, output_tokens: 680, requests: 3, failovers: 1, cost_usd: 0.087 },
      by_provider: {},
      by_model: {},
      by_client: {},
      rate_limits: [
        { provider: "anth-backup", window: "requests", limit: 100, remaining: 72, used_percent: 28, unit: "requests", reset_in_seconds: 105 },
      ],
      alerts: [],
      cache: {},
      burn_rate: {},
    };

    const origFetch = globalThis.fetch;
    const origEventSource = globalThis.EventSource;
    const origMatchMedia = window.matchMedia;
    const origSetInterval = globalThis.setInterval;
    const timers = [];
    globalThis.setInterval = (fn, ms) => {
      const id = origSetInterval(fn, ms);
      timers.push(id);
      return id;
    };
    globalThis.EventSource = class {
      addEventListener() {}
      close() {}
    };
    window.matchMedia = () => ({ matches: false, addEventListener() {} });
    globalThis.fetch = async (url) => ({
      ok: true,
      json: async () => (String(url).includes("/api/status") ? statusPayload : quotaPayload),
    });

    try {
      const bodyMatch = html.match(/<body>([\s\S]*)<script>([\s\S]*)<\/script>/);
      expect(bodyMatch).not.toBeNull();
      document.body.innerHTML = bodyMatch[1];
      // Run inline dashboard script in current jsdom window
      new Function(bodyMatch[2])();
      await new Promise((r) => setTimeout(r, 20));

      expect(document.getElementById("serving-pill").textContent).toContain("anth-backup");
      const servingTags = document.querySelectorAll(".prov-serving");
      expect(servingTags).toHaveLength(1);

      const backup = document.querySelector('.prov-item[data-provider="anth-backup"]');
      const primary = document.querySelector('.prov-item[data-provider="anth-primary"]');
      expect(backup.querySelector(".prov-serving")).not.toBeNull();
      expect(backup.querySelector(".dot").classList.contains("ok")).toBe(true);
      expect(backup.querySelector(".prov-cd")).toBeNull();

      expect(primary.querySelector(".prov-serving")).toBeNull();
      expect(primary.querySelector(".dot").classList.contains("warn")).toBe(true);
      expect(primary.querySelector(".dot").classList.contains("ok")).toBe(false);
      expect(primary.querySelector(".prov-cd").textContent).toContain("46s");

      const rlSpan = document.querySelector("#windows .bar-row > span:first-child");
      expect(rlSpan.textContent).toBe("anth-backup · requests");
      expect(rlSpan.getAttribute("title")).toBe("anth-backup · requests");
    } finally {
      for (const id of timers) clearInterval(id);
      globalThis.setInterval = origSetInterval;
      globalThis.fetch = origFetch;
      globalThis.EventSource = origEventSource;
      window.matchMedia = origMatchMedia;
    }
  });
});

describe("extensions panel", () => {
  it("loads offline snapshot once on tab open, never auto-probes or polls extensions", async () => {
    const bridge = createBridge(runningMock);
    const invoke = vi.spyOn(bridge, "invoke");
    document.body.innerHTML = '<div id="root"></div>';
    const root = document.getElementById("root");
    const app = createApp(root, { bridge, storage: memoryStorage(), languages: ["en"], pollMs: 25, autoCheckUpdates: false });
    await app.start();
    expect(invoke).not.toHaveBeenCalledWith("extensions", expect.anything());

    root.querySelector('[data-tab="plugins"]').click();
    await vi.waitFor(() => expect(root.querySelectorAll('[data-testid="mcp-server"]')).toHaveLength(3));

    await new Promise((r) => setTimeout(r, 90));
    const extCalls = invoke.mock.calls.filter(([cmd]) => cmd === "extensions");
    expect(extCalls).toHaveLength(1);
    expect(extCalls[0][1]).toEqual({ request: { action: "snapshot" } });
    expect(root.querySelector('[data-testid="ext-probe-result"]')).toBeNull();
    app.stop();
  });

  it("shows per-client visibility, requires confirmation before enable/disable, and blocks changed plugins", async () => {
    const bridge = createBridge(runningMock);
    const invoke = vi.spyOn(bridge, "invoke");
    const { app, root } = await mount(runningMock, ["en"], bridge);
    root.querySelector('[data-tab="plugins"]').click();
    await vi.waitFor(() => expect(root.querySelectorAll('[data-testid="mcp-server"]')).toHaveLength(3));

    // Filter visibility by Codex: 2 of 3 visible (docs-local + search-http).
    root.querySelector('[data-ext-client="codex"]').click();
    expect(root.querySelector('[data-testid="ext-visible-count"]').textContent).toContain("2 of 3 visible to Codex");
    const archiveRow = root.querySelector('[data-server="archive-off"]');
    expect(archiveRow.textContent).toContain("Hidden from Codex");

    // Clicking Disable opens confirmation and does NOT invoke CLI yet.
    const docsRow = root.querySelector('[data-server="docs-local"]');
    docsRow.querySelector('[data-ext-toggle-kind="mcp"]').click();
    expect(root.querySelector('[data-testid="ext-confirm"]').textContent).toContain("Disable MCP backend docs-local?");
    expect(invoke).not.toHaveBeenCalledWith("extensions", { request: { action: "mcp_disable", name: "docs-local" } });

    // Cancel closes confirmation without invoking CLI.
    root.querySelector('[data-ext-confirm="no"]').click();
    expect(root.querySelector('[data-testid="ext-confirm"]')).toBeNull();

    // Confirm executes mcp_disable and updates client visibility count.
    root.querySelector('[data-server="docs-local"] [data-ext-toggle-kind="mcp"]').click();
    root.querySelector('[data-ext-confirm="yes"]').click();
    await vi.waitFor(() => expect(root.querySelector('[data-testid="ext-visible-count"]').textContent).toContain("1 of 3 visible to Codex"));
    expect(invoke).toHaveBeenCalledWith("extensions", { request: { action: "mcp_disable", name: "docs-local" } });

    // Local plugin trust change (`formatter`) shows warning and offers NO Enable button.
    const changedPlugin = root.querySelector('[data-plugin="formatter"]');
    expect(changedPlugin.querySelector('[data-testid="plugin-trust-changed"]')).not.toBeNull();
    expect(changedPlugin.querySelector('[data-ext-toggle-kind="plugin"]')).toBeNull();

    // Disabled unchanged plugin (`notes`) requires confirmation before enabling.
    const notesPlugin = root.querySelector('[data-plugin="notes"]');
    notesPlugin.querySelector('[data-ext-toggle-kind="plugin"]').click();
    expect(root.querySelector('[data-testid="ext-confirm"]').textContent).toContain("OS user privileges");
    root.querySelector('[data-ext-confirm="yes"]').click();
    await vi.waitFor(() => expect(root.querySelector('[data-plugin="notes"]').textContent).toContain("Enabled"));
    expect(invoke).toHaveBeenCalledWith("extensions", { request: { action: "plugin_enable", name: "notes" } });
    app.stop();
  });

  it("runs discovery-only probe only on explicit click and renders protocol, tools, drift, and auth errors", async () => {
    const mock = structuredClone(runningMock);
    mock.extensions.probes["docs-local"] = {
      name: "docs-local",
      state: "auth",
      why: "auth",
      protocol: null,
      list_ms: 19,
      tools: 0,
      clients: {},
      drift: null,
    };
    const bridge = createBridge(mock);
    const invoke = vi.spyOn(bridge, "invoke");
    const { app, root } = await mount(mock, ["en"], bridge);
    root.querySelector('[data-tab="plugins"]').click();
    await vi.waitFor(() => expect(root.querySelectorAll('[data-testid="mcp-server"]')).toHaveLength(3));

    root.querySelector('[data-ext-probe-server="search-http"]').click();
    await vi.waitFor(() => expect(root.querySelector('[data-server="search-http"] [data-testid="ext-probe-result"]')).not.toBeNull());
    expect(invoke).toHaveBeenCalledWith("extensions", { request: { action: "mcp_probe_server", name: "search-http" } });
    const searchProbe = root.querySelector('[data-server="search-http"] [data-testid="ext-probe-result"]').textContent;
    expect(searchProbe).toContain("Connection OK");
    expect(searchProbe).toContain("Starts approved servers to read tool lists only · no tool calls, no auto-approval");
    expect(searchProbe).toContain("MCP 2025-11-25");
    expect(searchProbe).toContain("3 tools");
    expect(searchProbe).toContain("Tool pin drift detected");

    root.querySelector('[data-ext-probe-server="docs-local"]').click();
    await vi.waitFor(() => expect(root.querySelector('[data-server="docs-local"] [data-testid="ext-probe-result"]')).not.toBeNull());
    const authProbe = root.querySelector('[data-server="docs-local"] [data-testid="ext-probe-result"]').textContent;
    expect(authProbe).toContain("Auth required");
    expect(authProbe).toContain("Reason: auth");
    app.stop();
  });

  it("distinguishes single-row server named 'all' from probe-all action without starting unrelated servers", async () => {
    const mock = structuredClone(runningMock);
    mock.extensions.mcp.servers = [
      { name: "all", transport: "stdio", enabled: true, all_clients: false, clients: ["codex"], visible_clients: ["codex"] },
      { name: "other", transport: "stdio", enabled: true, all_clients: false, clients: ["claude"], visible_clients: ["claude"] },
    ];
    mock.extensions.probes = {};
    const bridge = createBridge(mock);
    const invoke = vi.spyOn(bridge, "invoke");
    const { app, root } = await mount(mock, ["en"], bridge);
    root.querySelector('[data-tab="plugins"]').click();
    await vi.waitFor(() => expect(root.querySelectorAll('[data-testid="mcp-server"]')).toHaveLength(2));

    // Clicking single-row `all` dispatches `mcp_probe_server` with name `"all"` and never probes `other`.
    root.querySelector('[data-server="all"] [data-ext-probe-server="all"]').click();
    await vi.waitFor(() => expect(root.querySelector('[data-server="all"] [data-testid="ext-probe-result"]')).not.toBeNull());
    expect(invoke).toHaveBeenCalledWith("extensions", { request: { action: "mcp_probe_server", name: "all" } });
    expect(invoke).not.toHaveBeenCalledWith("extensions", { request: { action: "mcp_probe_all" } });
    expect(root.querySelector('[data-server="other"] [data-testid="ext-probe-result"]')).toBeNull();

    // Clicking full-probe button dispatches distinct `mcp_probe_all` action and probes both.
    root.querySelector("[data-ext-probe-all]").click();
    await vi.waitFor(() => expect(root.querySelector('[data-server="other"] [data-testid="ext-probe-result"]')).not.toBeNull());
    expect(invoke).toHaveBeenCalledWith("extensions", { request: { action: "mcp_probe_all" } });
    app.stop();
  });

  it("expires local diagnostics on plugin changes without re-probing or losing HTTP results", async () => {
    const bridge = createBridge(runningMock);
    const local = bridge.state.extensions.probes["docs-local"];
    Object.assign(local, { state: "error", why: "exited", detail: "plugin_disabled" });
    const spy = vi.spyOn(bridge, "invoke");
    const { app, root } = await mount(runningMock, ["en"], bridge);
    const result = (name) => root.querySelector(`[data-server="${name}"] [data-testid="ext-probe-result"]`);
    const toggle = () => {
      root.querySelector('[data-plugin="notes"] [data-ext-toggle-kind="plugin"]').click();
      root.querySelector('[data-ext-confirm="yes"]').click();
    };
    root.querySelector('[data-tab="plugins"]').click();
    await vi.waitFor(() => expect(root.querySelector("[data-ext-probe-all]")).not.toBeNull());
    root.querySelector("[data-ext-probe-all]").click();
    await vi.waitFor(() => expect(result("docs-local")?.textContent).toContain(messages.en.extProbeDetailPluginDisabled));
    toggle();
    await vi.waitFor(() => expect(result("docs-local")).toBeNull());
    expect(result("search-http").textContent).toContain("Connection OK");
    Object.assign(local, { state: "ok", why: null, detail: null });
    root.querySelector('[data-ext-probe-server="docs-local"]').click();
    await vi.waitFor(() => expect(result("docs-local")?.textContent).toContain("Connection OK"));
    toggle();
    await vi.waitFor(() => expect(result("docs-local")).toBeNull());
    expect(result("search-http").textContent).toContain("Connection OK");
    const filter = root.querySelector("[data-ext-filter]");
    filter.value = "docs";
    filter.dispatchEvent(new Event("input", { bubbles: true }));
    root.querySelector('[data-ext-probe-server="docs-local"]').click();
    await vi.waitFor(() => expect(result("docs-local")).not.toBeNull());
    bridge.state.extensions.plugin_host.plugins.find((p) => p.name === "notes").status = "enabled";
    root.querySelector('[data-ext-action="refresh"]').click();
    await vi.waitFor(() => expect(result("docs-local")).toBeNull());
    expect(root.querySelector("[data-ext-filter]").value).toBe("docs");
    expect(spy.mock.calls.filter(([, args]) => args?.request?.action?.startsWith("mcp_probe"))).toHaveLength(3);
    app.stop();
  });

  it.each(["all", "server"])("ignores a late local %s probe after plugin enable", async (scope) => {
    const bridge = createBridge(runningMock);
    const { app, root } = await mount(runningMock, ["en"], bridge);
    root.querySelector('[data-tab="plugins"]').click();
    await vi.waitFor(() => expect(root.querySelector("[data-ext-probe-all]")).not.toBeNull());
    let finish;
    vi.spyOn(bridge, "invoke").mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    root.querySelector(scope === "all" ? "[data-ext-probe-all]" : '[data-ext-probe-server="docs-local"]').click();
    root.querySelector('[data-plugin="notes"] [data-ext-toggle-kind="plugin"]').click();
    root.querySelector('[data-ext-confirm="yes"]').click();
    await vi.waitFor(() => expect(root.querySelector('[data-plugin="notes"]').textContent).toContain("Enabled"));
    finish({ supported: true, results: Object.values(bridge.state.extensions.probes) });
    await vi.waitFor(() => expect(root.querySelector("[data-ext-probe-all]").disabled).toBe(false));
    expect(root.querySelector('[data-server="docs-local"] [data-testid="ext-probe-result"]')).toBeNull();
    if (scope === "all") expect(root.querySelector('[data-server="search-http"] [data-testid="ext-probe-result"]')).not.toBeNull();
    app.stop();
  });

  it("keeps MCP list, filter draft, and probe results visible when a localized plugin toggle fails", async () => {
    const bridge = createBridge(runningMock);
    const { app, root } = await mount(runningMock, ["en"], bridge);
    root.querySelector('[data-tab="plugins"]').click();
    await vi.waitFor(() => expect(root.querySelectorAll('[data-testid="mcp-server"]')).toHaveLength(3));

    const filter = root.querySelector("[data-ext-filter]");
    filter.value = "docs";
    filter.dispatchEvent(new Event("input", { bubbles: true }));
    root.querySelector('[data-ext-probe-server="docs-local"]').click();
    await vi.waitFor(() => expect(root.querySelector('[data-server="docs-local"] [data-testid="ext-probe-result"]')).not.toBeNull());

    // Open Enable confirmation on `notes`, then mutate plugin status to `changed` before confirming.
    root.querySelector('[data-plugin="notes"] [data-ext-toggle-kind="plugin"]').click();
    expect(root.querySelector('[data-testid="ext-confirm"]')).not.toBeNull();
    bridge.state.extensions.plugin_host.plugins.find((p) => p.name === "notes").status = "changed";
    root.querySelector('[data-ext-confirm="yes"]').click();

    await vi.waitFor(() => expect(root.querySelector('[data-testid="ext-plugin-error"]')).not.toBeNull());
    // MCP filter, backend row, and probe result remain visible while plugin error renders locally.
    expect(root.querySelector("[data-ext-filter]").value).toBe("docs");
    expect(root.querySelector('[data-server="docs-local"]')).not.toBeNull();
    expect(root.querySelector('[data-server="docs-local"] [data-testid="ext-probe-result"]')).not.toBeNull();
    expect(root.querySelector('[data-plugin="notes"] [data-testid="plugin-trust-changed"]')).not.toBeNull();
    expect(root.querySelector('[data-testid="ext-confirm"]')).toBeNull();
    app.stop();
  });

  it("preserves Settings draft and Dashboard provider editor draft across tab switches", async () => {
    const { app, root } = await mount(runningMock, ["en"]);

    // 1. Settings form draft survives Settings -> Extensions -> Settings.
    root.querySelector('[data-tab="settings"]').click();
    const upstreamInput = root.querySelector('[data-form="settings"] [name="upstream"]');
    upstreamInput.value = "http://127.0.0.1:41414/draft";
    upstreamInput.dispatchEvent(new Event("input", { bubbles: true }));
    root.querySelector('[data-tab="plugins"]').click();
    await vi.waitFor(() => expect(root.querySelector('[data-testid="extensions"]')).not.toBeNull());
    root.querySelector('[data-tab="settings"]').click();
    expect(root.querySelector('[data-form="settings"] [name="upstream"]').value).toBe("http://127.0.0.1:41414/draft");

    // 2. Dashboard provider editor draft survives Dashboard -> Extensions -> Dashboard.
    root.querySelector('[data-tab="dashboard"]').click();
    root.querySelector('[data-edit-provider="openai"]').click();
    await vi.waitFor(() => expect(root.querySelector(".provider-editor")).not.toBeNull());
    const prio = root.querySelector('.provider-editor [name="priority"]');
    prio.value = "17";
    prio.dispatchEvent(new Event("input", { bubbles: true }));
    root.querySelector('[data-tab="plugins"]').click();
    expect(root.querySelector('[data-testid="extensions"]')).not.toBeNull();
    root.querySelector('[data-tab="dashboard"]').click();
    expect(root.querySelector('.provider-editor [name="priority"]').value).toBe("17");
    app.stop();
  });

  it("degrades gracefully on older CLIs without MCP, probe, mcp-client, or plugin host", async () => {
    const oldMock = structuredClone(runningMock);
    oldMock.extensions = {
      clients: ["openwork", "opencode", "claude", "codex", "gemini", "cursor"],
      mcp: { supported: false, probe_supported: false, mcp_client_supported: false, offline_ok: null, error: null, servers: [] },
      plugin_host: { supported: false, error: null, plugins: [] },
      plugin_routes: { supported: false, error: null, routes: [] },
    };
    const { app, root } = await mount(oldMock, ["en"]);
    root.querySelector('[data-tab="plugins"]').click();
    await vi.waitFor(() => expect(root.querySelector('[data-testid="ext-mcp-unsupported"]')).not.toBeNull());
    expect(root.querySelector('[data-testid="ext-plugin-unsupported"]')).not.toBeNull();
    expect(root.querySelector("[data-ext-probe-all]")).toBeNull();
    expect(root.querySelector('[data-testid="ext-mcp-client-prereq"]')).not.toBeNull();
    // Codex manual fallback uses TOML, never generic JSON.
    expect(root.querySelector('[data-code="ext-manual"]').textContent).toContain("[mcp_servers.magpie-rust]");
    // OpenWork manual fallback uses flat mcp map and requires --project workspace.
    root.querySelector('[data-ext-guide-client="openwork"]').click();
    expect(root.querySelector('[data-code="ext-connect"]').textContent).toContain("mcp-client preview openwork --project /abs/path/to/workspace");
    expect(root.querySelector('[data-testid="ext-guide-scope"]').textContent).toContain("--home and --global are unsupported");
    expect(root.querySelector('[data-code="ext-manual"]').textContent).toContain('"mcp"');
    expect(root.querySelector('[data-code="ext-manual"]').textContent).not.toContain('"servers"');
    // Claude scope mentions .mcp.json Pending approval and --global ~/.claude.json.
    root.querySelector('[data-ext-guide-client="claude"]').click();
    expect(root.querySelector('[data-testid="ext-guide-scope"]').textContent).toContain(".mcp.json");
    expect(root.querySelector('[data-testid="ext-guide-scope"]').textContent).toContain("Pending approval");
    app.stop();
  });

  it("deduplicates header refresh, uses clear Chinese connection copy, and connects full plugin flow", async () => {
    const { app, root } = await mount(runningMock, ["zh-CN"]);
    expect(root.querySelector('[data-action="refresh"]')).not.toBeNull();

    root.querySelector('[data-tab="plugins"]').click();
    await vi.waitFor(() => expect(root.querySelectorAll('[data-testid="mcp-server"]')).toHaveLength(3));

    // Top-bar gateway refresh is hidden on Extensions tab to avoid duplicate refresh controls.
    expect(root.querySelector('[data-action="refresh"]')).toBeNull();
    expect(root.querySelector('[data-ext-action="refresh"]').textContent).toBe("刷新扩展状态");
    expect(root.textContent).toContain("检查连接");
    expect(root.textContent).toContain("仅启动已批准服务并读取工具列表，不调用工具、不自动授权");
    expect(root.textContent).not.toContain("发现诊断");

    // Step 2 prioritizes mcp-client preview/connect and Step 3 connects full plugin flow.
    expect(root.querySelector('[data-code="ext-connect"]').textContent).toContain("magpie-rust mcp-client preview codex --project /abs/path/to/project");
    expect(root.querySelector('[data-code="ext-connect"]').textContent).toContain("magpie-rust mcp-client connect codex --project /abs/path/to/project");
    const pluginFlow = root.querySelector('[data-code="ext-plugin"]').textContent;
    expect(pluginFlow).toContain("magpie-rust plugin host inspect /abs/path/to/plugin --json");
    expect(pluginFlow).toContain("magpie-rust plugin host trust --name calc /abs/path/to/plugin --sha256 REVIEWED_DIGEST");
    expect(pluginFlow).toContain("magpie-rust plugin host enable --name calc");
    expect(pluginFlow).toContain("magpie-rust mcp add calc --client codex -- /abs/path/to/magpie-rust plugin host mcp --name calc");
    app.stop();
  });

  it("preserves extension filter draft, pending confirmation, and settings draft across background update checks", async () => {
    const updateMock = structuredClone(runningMock);
    updateMock.update = {
      current_version: "0.13.5",
      latest_version: "0.13.6",
      update_available: true,
      status: "update_available",
      cached: true,
      auto_check: true,
      skipped_version: null,
      dismissed_version: null,
      release_url: "https://github.com/wnzai/magpie-rust/releases/tag/v0.13.6",
      install_method: "desktop-macos",
      upgrade_command: "magpie-rust update",
    };
    const { app, root } = await mount(updateMock, ["en"]);

    // 1. Extensions tab draft & pending confirmation preserved across background update check.
    root.querySelector('[data-tab="plugins"]').click();
    await vi.waitFor(() => expect(root.querySelectorAll('[data-testid="mcp-server"]')).toHaveLength(3));
    const filter = root.querySelector("[data-ext-filter]");
    filter.value = "docs";
    filter.dispatchEvent(new Event("input", { bubbles: true }));
    expect(root.querySelectorAll('[data-testid="mcp-server"]')).toHaveLength(1);
    root.querySelector('[data-server="docs-local"] [data-ext-toggle-kind="mcp"]').click();
    expect(root.querySelector('[data-testid="ext-confirm"]')).not.toBeNull();

    await app.checkUpdate(false);
    expect(root.querySelector('[data-testid="update-banner"]')).not.toBeNull();
    expect(root.querySelector("[data-ext-filter]").value).toBe("docs");
    expect(root.querySelector('[data-testid="ext-confirm"]')).not.toBeNull();

    // 2. Settings form unsaved draft preserved across background update check.
    root.querySelector('[data-tab="settings"]').click();
    root.querySelector('[name="fallback"]').value = "http://127.0.0.1:9123";
    await app.checkUpdate(false);
    expect(root.querySelector('[name="fallback"]').value).toBe("http://127.0.0.1:9123");
    app.stop();
  });

  it("never renders poisoned secrets, full argv, host paths, or HTML payloads in Extensions", async () => {
    const secrets = [
      "sk-poisoned-mcp-secret",
      "/Users/private-owner/secret-plugin",
      "--token=SUPER_SECRET_ARG",
      "PRIVATE_TOOL_DESCRIPTION",
      "/tmp/FAKE_PRIVATE_PATH",
      "../../etc/passwd",
    ];
    const poisoned = structuredClone(runningMock);
    poisoned.extensions.mcp.servers[0].argv = ["/bin/tool", secrets[2]];
    poisoned.extensions.mcp.servers[0].bearer_env = secrets[0];
    poisoned.extensions.plugin_host.plugins[0].path = secrets[1];
    poisoned.extensions.plugin_host.plugins[0].package = secrets[4];
    poisoned.extensions.plugin_host.plugins[0].entry = secrets[5];
    poisoned.extensions.plugin_host.plugins[0].version = "../1.0.0";
    poisoned.extensions.plugin_host.plugins[0].name = `calc"><img src=x onerror=1>`;
    poisoned.extensions.probes["docs-local"].description = secrets[3];

    const { app, root } = await mount(poisoned, ["en"]);
    root.querySelector('[data-tab="plugins"]').click();
    await vi.waitFor(() => expect(root.querySelectorAll('[data-testid="mcp-server"]')).toHaveLength(3));
    root.querySelector('[data-ext-probe-server="docs-local"]').click();
    await vi.waitFor(() => expect(root.querySelector('[data-testid="ext-probe-result"]')).not.toBeNull());

    expect(root.querySelector("img[src='x']")).toBeNull();
    for (const s of secrets) {
      expect(root.innerHTML).not.toContain(s);
      expect(root.textContent).not.toContain(s);
    }

    // Quick-start client selector updates copyable mcp-client & plugin registration snippets cleanly.
    root.querySelector('[data-ext-guide-client="claude"]').click();
    expect(root.querySelector('[data-code="ext-connect"]').textContent).toContain("mcp-client connect claude --project");
    expect(root.querySelector('[data-code="ext-plugin"]').textContent).toContain("mcp add calc --client claude -- /abs/path/to/magpie-rust plugin host mcp --name calc");
    app.stop();
  });

  it("renders actionable 8-language prompts only for known plugin probe details and ignores arbitrary hints/details", async () => {
    const cases = [
      ["plugin_disabled", "extProbeDetailPluginDisabled"],
      ["plugin_unregistered", "extProbeDetailPluginUnregistered"],
      ["plugin_changed", "extProbeDetailPluginChanged"],
      ["bun_unavailable", "extProbeDetailBunUnavailable"],
      ["plugin_host_missing", "extHostMissing"],
      ["plugin_host_mismatch", "extHostMismatch"],
    ];
    for (const locale of Object.keys(messages)) {
      const mock = structuredClone(runningMock);
      mock.extensions.mcp.servers = cases.map(([detail], idx) => ({
        name: `plug${idx}`,
        transport: "stdio",
        enabled: true,
        all_clients: false,
        clients: ["codex"],
        visible_clients: ["codex"],
      }));
      mock.extensions.mcp.servers.push({
        name: "badraw",
        transport: "stdio",
        enabled: true,
        all_clients: false,
        clients: ["codex"],
        visible_clients: ["codex"],
      });
      mock.extensions.probes = Object.fromEntries([
        ...cases.map(([detail], idx) => [
          `plug${idx}`,
          {
            name: `plug${idx}`,
            state: "error",
            why: "exited",
            detail,
            hint: "RAW_CLI_HINT_SECRET_/Users/owner/calc",
            protocol: null,
            list_ms: 12,
            tools: 0,
            clients: {},
          },
        ]),
        [
          "badraw",
          {
            name: "badraw",
            state: "error",
            why: "exited",
            detail: "/Users/owner/untrusted_detail_error",
            hint: "SECRET_HINT_NEVER_SHOW",
            protocol: null,
            list_ms: 8,
            tools: 0,
            clients: {},
          },
        ],
      ]);
      const { app, root } = await mount(mock, [locale]);
      root.querySelector('[data-tab="plugins"]').click();
      await vi.waitFor(() => expect(root.querySelectorAll('[data-testid="mcp-server"]')).toHaveLength(cases.length + 1));
      root.querySelector("[data-ext-probe-all]").click();
      await vi.waitFor(() => expect(root.querySelectorAll('[data-testid="ext-probe-result"]')).toHaveLength(cases.length + 1));

      for (const [idx, [detail, key]] of cases.entries()) {
        const el = root.querySelector(`[data-server="plug${idx}"] [data-testid="ext-probe-detail"]`);
        expect(el).not.toBeNull();
        expect(el.dataset.probeDetail).toBe(detail);
        expect(el.textContent).toBe(messages[locale][key]);
      }
      expect(root.querySelector('[data-server="badraw"] [data-testid="ext-probe-detail"]')).toBeNull();
      expect(root.innerHTML).not.toContain("RAW_CLI_HINT_SECRET");
      expect(root.innerHTML).not.toContain("SECRET_HINT_NEVER_SHOW");
      expect(root.innerHTML).not.toContain("untrusted_detail_error");
      app.stop();
    }
  });

  it("shows mcp add --plugin shorthand when supported and preserves absolute-path step on older CLIs", async () => {
    const newMock = structuredClone(runningMock);
    newMock.extensions.mcp.mcp_add_plugin_supported = true;
    const { app: newApp, root: newRoot } = await mount(newMock, ["en"]);
    newRoot.querySelector('[data-tab="plugins"]').click();
    await vi.waitFor(() => expect(newRoot.querySelector('[data-code="ext-plugin"]')).not.toBeNull());
    const shortSnippet = newRoot.querySelector('[data-code="ext-plugin"]').textContent;
    expect(shortSnippet).toContain("magpie-rust mcp add math --plugin calc --client codex");
    expect(shortSnippet).not.toContain("/abs/path/to/magpie-rust");
    newRoot.querySelector('[data-ext-guide-client="openwork"]').click();
    expect(newRoot.querySelector('[data-code="ext-plugin"]').textContent).toContain(
      "magpie-rust mcp add math --plugin calc --client openwork",
    );
    newApp.stop();

    const oldMock = structuredClone(runningMock);
    oldMock.extensions.mcp.mcp_add_plugin_supported = false;
    const { app: oldApp, root: oldRoot } = await mount(oldMock, ["en"]);
    oldRoot.querySelector('[data-tab="plugins"]').click();
    await vi.waitFor(() => expect(oldRoot.querySelector('[data-code="ext-plugin"]')).not.toBeNull());
    expect(oldRoot.querySelector('[data-code="ext-plugin"]').textContent).toContain(
      "magpie-rust mcp add calc --client codex -- /abs/path/to/magpie-rust plugin host mcp --name calc",
    );
    oldApp.stop();
  });

  it("distinguishes emergency-stop gate=open from unpaired, surfaces OAuth degraded/relogin tags, and renders by_auth", async () => {
    const mock = structuredClone(runningMock);
    mock.status.gate = "open";
    mock.status.providers[0] = {
      ...mock.status.providers[0],
      name: "gemini-sub",
      auth: "oauth",
      oauth: {
        provider: "gemini",
        configured: true,
        status: "valid",
        has_refresh_token: true,
        refresh_health: { state: "relogin_required", last_error_code: "invalid_grant", failure_count: 1 },
      },
    };
    mock.status.providers[1] = {
      ...mock.status.providers[1],
      name: "claude-sub",
      auth: "oauth",
      oauth: {
        provider: "claude",
        configured: true,
        status: "expiring_soon",
        has_refresh_token: true,
        refresh_health: { state: "degraded", last_error_code: "temporarily_unavailable", failure_count: 1 },
      },
    };
    mock.status.usage_ledger.by_auth = {
      subscription: { requests: 12, input_tokens: 48000, output_tokens: 2000, cost_usd: 0, unpriced_requests: 12 },
      api_key: { requests: 4, input_tokens: 18000, output_tokens: 1200, cost_usd: 0.42 },
    };
    const { app, root } = await mount(mock, ["en"]);
    expect(root.querySelector('[data-testid="gate"] strong').textContent).toBe("Emergency stop · HTTP 503");
    expect(root.querySelector('[data-testid="gate"] strong').classList.contains("bad")).toBe(true);
    expect(root.querySelector('[data-testid="gate-banner"]').textContent).toContain("Emergency stop active");
    const healthBadges = [...root.querySelectorAll('[data-testid="oauth-health"]')].map((el) => el.textContent);
    expect(healthBadges).toContain("Relogin required");
    expect(healthBadges.some((b) => b.includes("temporarily_unavailable"))).toBe(true);
    expect(root.textContent).toContain("magpie-rust auth import gemini");
    expect(root.textContent).toContain("magpie-rust auth refresh claude-sub");
    const authTab = root.querySelector('[data-quota-dim="auth"]');
    expect(authTab).not.toBeNull();
    authTab.click();
    const breakdown = root.querySelector('[data-testid="usage-breakdown"]').textContent;
    expect(breakdown).toContain("Subscription (OAuth)");
    expect(breakdown).toContain("API Key");
    app.stop();

    const unpaired = structuredClone(runningMock);
    unpaired.status.gate = null;
    const { app: uApp, root: uRoot } = await mount(unpaired, ["en"]);
    expect(uRoot.querySelector('[data-testid="gate"] strong').textContent).toBe("Not paired");
    expect(uRoot.querySelector('[data-testid="gate-banner"]')).toBeNull();
    uApp.stop();
  });
});

describe("PR-1 v2 visual architecture, live pulse, direct/group routing, and bug fixes", () => {
  it("renders compact 3-step bar when configured, live streaming pulse rows, and memory footer", async () => {
    const { app, root } = await mount(runningMock, ["en"]);
    const stepBar = root.querySelector('[data-testid="step-bar"]');
    expect(stepBar).not.toBeNull();
    expect(stepBar.classList.contains("compact")).toBe(true);

    const liveRows = root.querySelectorAll('[data-testid="live-row"]');
    expect(liveRows).toHaveLength(2);
    expect(liveRows[0].querySelector('[data-testid="live-bytes"]').textContent).toContain("18.4 KB");
    expect(liveRows[0].textContent).toContain("group/opus-pool");
    expect(liveRows[1].textContent).toContain("Direct");

    const footer = root.querySelector('[data-testid="mem-footer"]');
    expect(footer).not.toBeNull();
    expect(footer.textContent).toContain("Gateway memory 31 MB");
    expect(footer.textContent).toContain("Zero ads");
    app.stop();
  });

  it.each([undefined, { count: 0, last: { reason: "timeout" } }])("hides absent or zero classifier failures (%j)", async (failures) => {
    const mock = structuredClone(runningMock);
    mock.status.classifier_failures = failures;
    const { app, root } = await mount(mock, ["en"]);
    expect(root.querySelector('[data-testid="classifier-failures"]')).toBeNull();
    app.stop();
  });

  it("shows the classifier fallback count and escapes the latest reason and target", async () => {
    const mock = structuredClone(runningMock);
    const last = { reason: "http_503<img src=x>", fallback: "safe/<script>alert(1)</script>" };
    mock.status.classifier_failures = { count: 7, last };
    const { app, root } = await mount(mock, ["en"]);
    const notice = root.querySelector('[data-testid="classifier-failures"]');
    expect(notice.textContent).toContain("Intent routing fallbacks · 7");
    expect(notice.textContent).toContain(`${last.reason} → ${last.fallback}`);
    expect(notice.querySelector("img,script")).toBeNull();
    app.stop();
  });

  it("identifies Codex to Chat as a bridge without native cache hints", async () => {
    const mock = structuredClone(runningMock);
    mock.status.agent_routes.codex = "deepseek/deepseek-v4";
    const { app, root } = await mount(mock, ["en"]);
    const row = root.querySelector('[data-agent="codex"]');
    expect(row.textContent).toContain("Responses → Chat Completions");
    expect(row.textContent).not.toMatch(/Cache-safe|Cache-friendly|zero rewrite/);
    app.stop();
  });

  it("switches an agent from direct to routing group via bind_agent and shows direct cache-friendly hints", async () => {
    const bridge = createBridge(runningMock);
    const invoke = vi.spyOn(bridge, "invoke");
    const { app, root } = await mount(runningMock, ["en"], bridge);

    const codexRow = root.querySelector('[data-agent="codex"]');
    expect(codexRow.querySelector('[data-agent-mode="direct"]').classList.contains("on")).toBe(true);
    expect(codexRow.textContent).toContain("Cache-safe");
    expect(codexRow.textContent).toContain("Cache-friendly");

    const claudeRow = root.querySelector('[data-agent="claude"]');
    expect(claudeRow.querySelector('[data-agent-mode="group"]').classList.contains("on")).toBe(true);
    expect(claudeRow.querySelector('[data-hop-provider="anthropic"] .dot').classList.contains("warn")).toBe(true);
    expect(claudeRow.textContent).toContain("5×429");

    // Switch OpenCode from direct to group mode, then choose group/cheap.
    const openCodeRow = root.querySelector('[data-agent="opencode"]');
    openCodeRow.querySelector('[data-agent-mode="group"]').click();
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith("bind_agent", { agent: "opencode", target: "group/opus-pool" }));

    const select = root.querySelector('[data-agent-target="opencode"]');
    select.value = "group/cheap";
    select.dispatchEvent(new Event("change", { bubbles: true }));
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith("bind_agent", { agent: "opencode", target: "group/cheap" }));
    expect(bridge.state.status.agent_routes.opencode).toBe("group/cheap");
    app.stop();
  });

  it("merges duplicate task IDs and attributes bare provider keys in by_account without repeating Unslotted account", async () => {
    const mock = structuredClone(runningMock);
    mock.status.tasks.push({
      id: "refactor-42",
      number: 4,
      requests: { used: 3, limit: 32, remaining: 29 },
      input_bytes: { used: 100000, limit: 8388608, remaining: 8288608 },
      output_bytes: 5000,
      model_tokens: { input: 10000, output: 1000, total: null },
    });
    const { app, root } = await mount(mock, ["en"]);

    const tasks = [...root.querySelectorAll('[data-testid="task"]')];
    const refactorTasks = tasks.filter((t) => t.textContent.includes("refactor-42"));
    expect(refactorTasks).toHaveLength(1);
    expect(refactorTasks[0].textContent).toContain("×2");

    root.querySelector('[data-quota-dim="account"]').click();
    const breakdown = root.querySelector('[data-testid="usage-breakdown"]').textContent;
    expect(breakdown).toContain("anthropic · Default");
    expect(breakdown).toContain("openai · Default");
    expect(breakdown).toContain("deepseek · Default");
    expect(breakdown).not.toContain("Unslotted account");
    app.stop();
  });

  it("adds anti-password-manager attributes to non-password inputs and paginates long request lists", async () => {
    const mock = structuredClone(runningMock);
    const baseReq = mock.status.recent_requests[0];
    mock.status.recent_requests = Array.from({ length: 15 }, (_, i) => ({ ...baseReq, seq: i + 1 }));
    const { app, root } = await mount(mock, ["en"]);

    expect(root.querySelectorAll('[data-testid="request-row"]')).toHaveLength(10);
    const search = root.querySelector("[data-trace-search]");
    expect(search.getAttribute("autocomplete")).toBe("off");
    expect(search.getAttribute("data-1p-ignore")).toBe("true");
    expect(search.getAttribute("data-lpignore")).toBe("true");

    root.querySelector('[data-action="toggle-traces-more"]').click();
    expect(root.querySelectorAll('[data-testid="request-row"]')).toHaveLength(15);
    app.stop();
  });

  it("renders a single primary CTA button in empty zero-provider state", async () => {
    const emptyMock = structuredClone(runningMock);
    emptyMock.status.providers = [];
    const { app, root } = await mount(emptyMock, ["en"]);
    expect(root.querySelector('[data-testid="empty-onboarding"]')).not.toBeNull();
    expect(root.querySelectorAll("button.primary")).toHaveLength(1);
    app.stop();
  });

  it("shows waiting-for-first-token instead of fake TTFT/TPS on metadata-only live streams", async () => {
    const metaMock = structuredClone(runningMock);
    metaMock.status.in_flight_requests = [
      {
        id: 201,
        started_unix_ms: Date.now() - 800,
        client: "Codex",
        agent: "codex",
        provider: "openai",
        request_model: "gpt-5.5",
        routed_model: "gpt-5.5",
        group: null,
        stream: true,
        ttfb_ms: null,
        bytes_out: 113,
        output_tokens: 0,
        est_output_tokens: 0,
      },
    ];
    const { app, root } = await mount(metaMock, ["en"]);
    const liveRow = root.querySelector('[data-testid="live-row"]');
    expect(liveRow).not.toBeNull();
    expect(liveRow.querySelector('[data-testid="live-waiting"]').textContent).toContain("Waiting for first token");
    expect(liveRow.querySelector('[data-testid="live-ttft"]')).toBeNull();
    expect(liveRow.textContent).not.toContain("tok/s");
    app.stop();
  });

  it("enforces anti-password-manager attributes on every input including api_key and checkboxes", async () => {
    const bridge = createBridge(runningMock);
    const { app, root } = await mount(runningMock, ["en"], bridge);
    const assertAllInputsGuarded = (screen) => {
      const inputs = [...root.querySelectorAll("input")];
      expect(inputs.length, `expected inputs on ${screen}`).toBeGreaterThan(0);
      for (const inp of inputs) {
        expect(inp.getAttribute("autocomplete"), `${screen} input[name=${inp.name}] autocomplete`).toBe("off");
        expect(inp.getAttribute("data-1p-ignore"), `${screen} input[name=${inp.name}] data-1p-ignore`).toBe("true");
        expect(inp.getAttribute("data-lpignore"), `${screen} input[name=${inp.name}] data-lpignore`).toBe("true");
      }
    };
    assertAllInputsGuarded("dashboard");

    // Open provider editor for ollama (which has password input[name=api_key] and checkbox input[name=enabled])
    root.querySelector('[data-edit-provider="ollama"]').click();
    await vi.waitFor(() => expect(root.querySelector('input[name="api_key"]')).not.toBeNull());
    assertAllInputsGuarded("provider-editor");
    root.querySelector('[data-action="cancel-provider"]').click();
    await vi.waitFor(() => expect(root.querySelector(".provider-editor")).toBeNull());

    // Settings tab (including toggle-auto-update checkbox)
    root.querySelector('[data-tab="settings"]').click();
    assertAllInputsGuarded("settings");
    expect(root.querySelector('[data-testid="settings-diagnostics"]')).not.toBeNull();
    app.stop();
  });

  it("never falls back to direct cache-safe hints when a bound routing group is missing", async () => {
    const missingGroupMock = structuredClone(runningMock);
    missingGroupMock.status.groups = [];
    missingGroupMock.status.agent_routes = { claude: "group/opus-pool" };
    const { app, root } = await mount(missingGroupMock, ["zh-TW"]);
    const claudeRow = root.querySelector('[data-agent="claude"]');
    expect(claudeRow.querySelector('[data-agent-mode="group"]').classList.contains("on")).toBe(true);
    expect(claudeRow.querySelector('[data-agent-mode="direct"]').classList.contains("on")).toBe(false);
    expect(claudeRow.querySelector('[data-testid="group-unresolved"]').textContent).toContain("找不到路由組");
    expect(claudeRow.textContent).not.toContain("護快取");
    expect(claudeRow.textContent).not.toContain("單供應商直達");
    app.stop();
  });

  it("collapses advanced URL & port in first-run wizard and shows Today KPIs on desktop dashboard", async () => {
    const { app: wizApp, root: wizRoot } = await mount(firstRunMock, ["zh-CN"]);
    const adv = wizRoot.querySelector("details.wizard-advanced");
    expect(adv).not.toBeNull();
    expect(adv.hasAttribute("open")).toBe(false);
    wizApp.stop();

    const { app, root } = await mount(runningMock, ["zh-CN"]);
    expect(root.querySelector('[data-testid="today-kpis"]')).not.toBeNull();
    app.stop();
  });

  it("preserves open state of diagnostics drawer and wizard advanced drawer across live partial refreshes", async () => {
    const { app, root } = await mount(runningMock, ["en"]);
    const drawer = root.querySelector("details.guard-drawer");
    expect(drawer).not.toBeNull();
    expect(drawer.open).toBe(false);

    drawer.open = true;
    drawer.dispatchEvent(new Event("toggle"));
    expect(app.diagOpen).toBe(true);
    expect(app.manual).toBe(false);

    // Simulate multiple live 1s partial refreshes and full refreshes
    app.render(true);
    app.render(true);
    await app.refresh();
    app.render(true);

    const after = root.querySelector("details.guard-drawer");
    expect(after).not.toBeNull();
    expect(after.open).toBe(true);
    expect(after.querySelectorAll(".diag-cell")).toHaveLength(3);
    app.stop();

    // Wizard advanced drawer also preserves open state across preset re-renders
    const { app: wizApp, root: wizRoot } = await mount(firstRunMock, ["en"]);
    const adv = wizRoot.querySelector("details.wizard-advanced");
    adv.open = true;
    adv.dispatchEvent(new Event("toggle"));
    wizRoot.querySelector('[data-wizard-preset="openai"]').click();
    expect(wizRoot.querySelector("details.wizard-advanced").open).toBe(true);
    wizApp.stop();
  });

  it("preserves exact forward <main> card order across live partial refreshes and locale switches", async () => {
    const { app, root } = await mount(runningMock, ["en"]);
    const getMainOrder = () =>
      [...root.querySelectorAll("main > *")].map((el) => el.dataset.testid || el.className);
    const getRootOrder = () => [...root.children].map((el) => el.tagName.toLowerCase());

    const initial = getMainOrder();
    const expectedSubseq = ["step-bar", "live-pulse", "agents", "today-kpis", "protection"];
    const indices = expectedSubseq.map((id) => initial.indexOf(id));
    for (let i = 0; i < indices.length; i++) {
      expect(indices[i], `missing ${expectedSubseq[i]} in ${JSON.stringify(initial)}`).toBeGreaterThanOrEqual(0);
      if (i > 0) expect(indices[i]).toBeGreaterThan(indices[i - 1]);
    }
    expect(getRootOrder()).toEqual(["header", "main", "footer", "nav"]);

    // Repeated live partial refreshes must never reverse sibling order
    for (let i = 0; i < 3; i++) {
      app.render(true);
      expect(getMainOrder()).toEqual(initial);
      expect(getRootOrder()).toEqual(["header", "main", "footer", "nav"]);
    }

    // Locale switches followed by live partial refreshes must preserve exact order
    for (const loc of ["zh-CN", "ja", "zh-TW", "en"]) {
      const sel = root.querySelector('select[data-action="locale"]');
      sel.value = loc;
      sel.dispatchEvent(new Event("change", { bubbles: true }));
      expect(getMainOrder()).toEqual(initial);
      app.render(true);
      expect(getMainOrder()).toEqual(initial);
      expect(getRootOrder()).toEqual(["header", "main", "footer", "nav"]);
    }
    app.stop();
  });

  it("keeps live silent status in a dedicated fixed-height slot outside .live-row-head", async () => {
    const activeMock = structuredClone(runningMock);
    const now = Date.now();
    activeMock.status.in_flight_requests[0].started_unix_ms = now - 500;
    const { app, root } = await mount(activeMock, ["ja"]);
    const firstRow = root.querySelector('[data-testid="live-row"]');
    expect(firstRow.querySelector(".live-row-head [data-testid='live-silent']")).toBeNull();
    expect(firstRow.querySelector(".live-pulse-bar [data-testid='live-active']").textContent).toContain("出力中");
    app.stop();

    // After >3s silence, status updates in-place inside .live-pulse-bar without adding nodes to .live-row-head
    const silentMock = structuredClone(runningMock);
    silentMock.status.in_flight_requests = [{
      ...silentMock.status.in_flight_requests[0],
      started_unix_ms: now - 5000,
      bytes_out: 0,
    }];
    const { app: sApp, root: sRoot } = await mount(silentMock, ["ja"]);
    const sRow = sRoot.querySelector('[data-testid="live-row"]');
    expect(sRow.querySelector(".live-row-head [data-testid='live-silent']")).toBeNull();
    expect(sRow.querySelector(".live-pulse-bar [data-testid='live-silent']").textContent).toContain("無応答");
    sApp.stop();
  });
});

describe("PR-2 Plugin Center, Providers presets, partial save UX, and 390px mobile structure", () => {
  it("renders plugin runtime badges (0 MB idle vs NN MB running) and auth login action", async () => {
    const bridge = createBridge(runningMock);
    const invoke = vi.spyOn(bridge, "invoke");
    const { app, root } = await mount(runningMock, ["zh-CN"], bridge);
    root.querySelector('[data-tab="plugins"]').click();
    await vi.waitFor(() => expect(root.querySelectorAll('[data-testid="local-plugin"]')).toHaveLength(3));

    const calc = root.querySelector('[data-plugin="calc"]');
    expect(calc.querySelector('[data-testid="plugin-runtime"]').textContent).toContain("运行中 24 MB");
    expect(calc.querySelector('[data-plugin-login="calc"]')).not.toBeNull();

    const notes = root.querySelector('[data-plugin="notes"]');
    expect(notes.querySelector('[data-testid="plugin-runtime"]').textContent).toContain("休眠 0 MB");

    const formatter = root.querySelector('[data-plugin="formatter"]');
    expect(formatter.querySelector('[data-testid="plugin-runtime"]').textContent).toContain("信任已变动");
    expect(formatter.querySelector('[data-plugin-login="formatter"]')).toBeNull();

    calc.querySelector('[data-plugin-login="calc"]').click();
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith("extensions", { request: { action: "plugin_auth_methods", name: "calc" } }));
    const dialog = document.querySelector("dialog.plugin-auth");
    expect(dialog.textContent).toContain("OAuth");
    dialog.querySelector('[type="submit"]').click();
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith("extensions", { request: { action: "plugin_login", name: "calc", provider: "calc", method: 0, inputs: {} } }));
    expect(root.querySelector('[data-plugin="calc"] [data-testid="plugin-login-status"]').textContent).toContain("已登录");
    app.stop();
  });

  it("accepts community aliases and GitHub refs without relaxing source checks", () => {
    for (const source of ["workbuddy", "trae", "zen-free", "doubao-work", "github:a/b", "github:a/b#feature/ref", "npm:demo"]) {
      expect(validatePluginSource(source).ok).toBe(true);
    }
    for (const source of ["github:a/b#../ref", "github:a/b#x#y", "github:a/b#", "github:user@a/b"]) {
      expect(validatePluginSource(source).ok).toBe(false);
    }
  });

  it("uses declared provider and index, escapes labels, and keeps secrets out of drafts", async () => {
    const mock = structuredClone(runningMock);
    const plugin = mock.extensions.plugin_host.plugins[0];
    delete plugin.auth_methods;
    plugin.providers = [{ provider: "zen", importable: true, importFrom: "Cookie <img>", methods: [
      { index: 0, type: "oauth", label: "Login <script>", prompts: [] },
      { index: 2, type: "api", label: "Zen 免费访问", prompts: [
        { key: "key", type: "password", message: "Key" },
        { key: "region", type: "select", message: "Region", options: [{ value: "sh", label: "Shanghai" }] },
      ] },
    ] }];
    const bridge = createBridge(mock);
    const invoke = vi.spyOn(bridge, "invoke");
    const { app, root } = await mount(mock, ["en"], bridge);
    root.querySelector('[data-tab="plugins"]').click();
    await vi.waitFor(() => expect(root.querySelector('[data-plugin-login="calc"]')).not.toBeNull());
    for (const [i, payload] of [[1, { method: 2, inputs: { key: "private-key", region: "sh" } }], [2, { method: 0, import: "private-cookie" }]]) {
      root.querySelector('[data-plugin-login="calc"]').click();
      await vi.waitFor(() => expect(document.querySelector(".plugin-auth")).not.toBeNull());
      const dialog = document.querySelector(".plugin-auth");
      expect(dialog.textContent).toContain("Zen 免费访问");
      dialog.querySelectorAll('[name="method"]')[i].click();
      expect(dialog.querySelector("img, script")).toBeNull();
      dialog.querySelector('[type="password"]').value = payload.import || payload.inputs.key;
      dialog.querySelector('[type="submit"]').click();
      await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith("extensions", { request: { action: "plugin_login", name: "calc", provider: "zen", ...payload } }));
      expect(document.body.innerHTML + JSON.stringify(app.ext)).not.toMatch(/private-key|private-cookie/);
    }
    app.stop();
  });

  it("saves multiple provider keys, unsets them and clears MCP independently", async () => {
    const bridge = createBridge(runningMock);
    const invoke = vi.spyOn(bridge, "invoke");
    const { app, root } = await mount(runningMock, ["en"], bridge);
    root.querySelector('[data-tab="plugins"]').click();
    await vi.waitFor(() => expect(root.querySelector('[data-plugin-config-toggle="calc"]')).not.toBeNull());
    root.querySelector('[data-plugin-config-toggle="calc"]').click();
    const form = () => root.querySelector('[data-plugin-config-name="calc"]');
    form().elements.provider.value = "zen";
    form().elements.opt_key.value = "freeOnly";
    form().elements.opt_value.value = "true";
    form().querySelector("[data-plugin-more]").click();
    form().elements.opt_key1.value = "limit";
    form().elements.opt_value1.value = "5";
    const save = async (selector, payload) => {
      form().querySelector(selector).click();
      await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith("extensions", { request: { action: "plugin_configure", name: "calc", ...payload } }));
    };
    await save('[type="submit"]', { provider: "zen", options: { freeOnly: true, limit: 5 } });
    await save('[value="clear"]', { provider: "zen", options: {}, unset: ["freeOnly", "limit"] });
    form().elements.scope.value = "mcp";
    form().elements.scope.dispatchEvent(new Event("change", { bubbles: true }));
    expect(form().elements.provider).toBeUndefined();
    await save('[value="clear"]', { options: {} });
    app.stop();
  });

  it("rejects malicious plugin install URLs on frontend without calling plugin_check", async () => {
    const bridge = createBridge(runningMock);
    const invoke = vi.spyOn(bridge, "invoke");
    const { app, root } = await mount(runningMock, ["en"], bridge);
    root.querySelector('[data-tab="plugins"]').click();
    await vi.waitFor(() => expect(root.querySelector('[data-action="toggle-plugin-install"]')).not.toBeNull());
    root.querySelector('[data-action="toggle-plugin-install"]').click();

    for (const bad of ["https://github.com/evil/../x", "file:///etc/passwd", "javascript:alert(1)", "http://github.com/a/b"]) {
      const form = root.querySelector('[data-form="plugin-check"]');
      const input = form.querySelector("[data-plugin-source]");
      input.value = bad;
      input.dispatchEvent(new Event("input", { bubbles: true }));
      form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
      await new Promise((r) => setTimeout(r, 0));
      expect(root.querySelector('[data-testid="plugin-install-error"]')).not.toBeNull();
    }
    expect(invoke).not.toHaveBeenCalledWith("extensions", expect.objectContaining({
      request: expect.objectContaining({ action: "plugin_check" }),
    }));
    app.stop();
  });

  it("inspects a local plugin fixture and trusts it in disabled state with 0 MB runtime", async () => {
    const bridge = createBridge(runningMock);
    const invoke = vi.spyOn(bridge, "invoke");
    const { app, root } = await mount(runningMock, ["zh-CN"], bridge);
    root.querySelector('[data-tab="plugins"]').click();
    await vi.waitFor(() => expect(root.querySelector('[data-action="toggle-plugin-install"]')).not.toBeNull());
    root.querySelector('[data-action="toggle-plugin-install"]').click();

    const checkForm = root.querySelector('[data-form="plugin-check"]');
    checkForm.querySelector("[data-plugin-source]").value = "./fixture-quota";
    checkForm.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    await vi.waitFor(() => expect(root.querySelector('[data-testid="plugin-preview"]')).not.toBeNull());

    expect(root.querySelector('[data-testid="plugin-preview-digest"]').textContent).toContain("0123456789ab");
    expect(root.querySelector('[data-testid="plugin-limitations"]').textContent).toContain("Static inspection only");

    const trustForm = root.querySelector('[data-form="plugin-trust"]');
    trustForm.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    await vi.waitFor(() => expect(root.querySelector('[data-plugin="fixture-quota"]')).not.toBeNull());

    expect(invoke).toHaveBeenCalledWith("extensions", expect.objectContaining({
      request: expect.objectContaining({ action: "plugin_trust", name: "fixture-quota" }),
    }));
    const newCard = root.querySelector('[data-plugin="fixture-quota"]');
    expect(newCard.textContent).toContain("已禁用");
    expect(newCard.querySelector('[data-testid="plugin-runtime"]').textContent).toContain("休眠 0 MB");
    app.stop();
  });

  it("submits per-card plugin_configure for plugin A only while preserving plugin B form draft", async () => {
    const bridge = createBridge(runningMock);
    const invoke = vi.spyOn(bridge, "invoke");
    const { app, root } = await mount(runningMock, ["en"], bridge);
    root.querySelector('[data-tab="plugins"]').click();
    await vi.waitFor(() => expect(root.querySelectorAll('[data-testid="local-plugin"]')).toHaveLength(3));

    root.querySelector('[data-plugin-config-toggle="calc"]').click();
    root.querySelector('[data-plugin-config-toggle="notes"]').click();

    const calcForm = root.querySelector('[data-plugin-config-name="calc"]');
    const notesForm = root.querySelector('[data-plugin-config-name="notes"]');
    calcForm.elements.opt_key.value = "precision";
    calcForm.elements.opt_value.value = "4";
    notesForm.elements.opt_key.value = "folder";
    notesForm.elements.opt_value.value = "draft-notes";
    notesForm.elements.opt_value.dispatchEvent(new Event("input", { bubbles: true }));

    calcForm.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    await vi.waitFor(() => expect(root.querySelector('[data-plugin="calc"] [data-testid="plugin-config-status"]')).not.toBeNull());

    const cfgCalls = invoke.mock.calls.filter(([, args]) => args?.request?.action === "plugin_configure");
    expect(cfgCalls).toHaveLength(1);
    expect(cfgCalls[0][1]).toEqual({ request: { action: "plugin_configure", name: "calc", provider: "calc", options: { precision: 4 } } });
    // Plugin B draft values must remain untouched
    expect(root.querySelector('[data-plugin-config-name="notes"] [name="opt_key"]').value).toBe("folder");
    expect(root.querySelector('[data-plugin-config-name="notes"] [name="opt_value"]').value).toBe("draft-notes");
    app.stop();
  });

  it("shows partial-save field count toast, disabled-edit lock titles, and conditional fixed_origin hint", async () => {
    const bridge = createBridge(runningMock);
    const invoke = vi.spyOn(bridge, "invoke");
    const { app, root } = await mount(runningMock, ["zh-CN"], bridge);
    root.querySelector('[data-tab="providers"]').click();

    root.querySelector('[data-edit-provider="anthropic"]').click();
    await vi.waitFor(() => expect(root.querySelector(".provider-editor")).not.toBeNull());

    // Other providers' disabled edit buttons explain why they are locked
    const openaiBtn = root.querySelector('[data-edit-provider="openai"]');
    expect(openaiBtn.disabled).toBe(true);
    expect(openaiBtn.getAttribute("title")).toContain("anthropic");

    // fixed_origin hint is hidden until user edits base_url
    expect(root.querySelector('[data-testid="origin-hint"]')).toBeNull();
    const urlInput = root.querySelector('.provider-editor [name="base_url"]');
    urlInput.value = "https://other.example.com";
    urlInput.dispatchEvent(new Event("input", { bubbles: true }));
    expect(root.querySelector('[data-testid="origin-hint"]').textContent).toContain("请新建供应商");

    // Restore URL and change ONLY priority -> toast reports exact 1 field updated
    const urlInput2 = root.querySelector('.provider-editor [name="base_url"]');
    urlInput2.value = "https://api.anthropic.com";
    urlInput2.dispatchEvent(new Event("input", { bubbles: true }));
    const form = root.querySelector(".provider-editor");
    form.elements.priority.value = "5";
    form.requestSubmit();

    await vi.waitFor(() => expect(root.querySelector('[data-testid="provider-save-toast"]')).not.toBeNull());
    expect(invoke).toHaveBeenCalledWith("provider_editor", {
      request: { action: "update", name: "anthropic", revision: "0", patch: { priority: 5 } },
    });
    expect(root.querySelector('[data-testid="provider-save-toast"]').textContent).toContain("只更新了 anthropic 的 1 个字段");
    app.stop();
  });

  it("creates a provider from DeepSeek preset and turns Step 1 green, and supports import-magpie dry-run preview", async () => {
    const emptyMock = structuredClone(runningMock);
    emptyMock.status.providers = [];
    const bridge = createBridge(emptyMock);
    const invoke = vi.spyOn(bridge, "invoke");
    const { app, root } = await mount(emptyMock, ["zh-CN"], bridge);

    expect(root.querySelector('[data-step="1"]').dataset.done).toBe("false");
    root.querySelector('[data-tab="providers"]').click();
    root.querySelector('[data-action="toggle-add-provider"]').click();
    root.querySelector('[data-add-preset="deepseek"]').click();

    expect(root.querySelector('[data-testid="preset-autofill"]').textContent).toContain("https://api.deepseek.com");
    const createForm = root.querySelector('[data-form="provider-create"]');
    // Every input (including hidden preset fields) carries anti-password-manager attributes
    for (const inp of createForm.querySelectorAll("input")) {
      expect(inp.getAttribute("autocomplete")).toBe("off");
      expect(inp.getAttribute("data-1p-ignore")).toBe("true");
      expect(inp.getAttribute("data-lpignore")).toBe("true");
      expect(inp.getAttribute("data-bwignore")).toBe("true");
    }
    createForm.elements.api_key.value = "sk-deepseek-demo";
    createForm.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    await vi.waitFor(() => expect(root.querySelector('[data-provider-name="deepseek"]')).not.toBeNull());

    expect(invoke).toHaveBeenCalledWith("provider_editor", {
      request: expect.objectContaining({ action: "create", preset: "deepseek", name: "deepseek" }),
    });

    // Switch back to Dashboard and verify Step 1 is now checked
    root.querySelector('[data-tab="dashboard"]').click();
    expect(root.querySelector('[data-step="1"]').dataset.done).toBe("true");

    // Import from original Magpie: dry-run preview first, then confirm
    root.querySelector('[data-tab="providers"]').click();
    root.querySelector('[data-action="import-magpie-preview"]').click();
    await vi.waitFor(() => expect(root.querySelector('[data-testid="import-magpie-card"]')).not.toBeNull());
    expect(invoke).toHaveBeenCalledWith("provider_editor", { request: { action: "import_magpie", dry_run: true } });
    expect(root.querySelector('[data-testid="import-magpie-card"]').textContent).toContain("anthropic-legacy");

    root.querySelector('[data-action="import-magpie-apply"]').click();
    await vi.waitFor(() => expect(root.querySelector('[data-provider-name="anthropic-legacy"]')).not.toBeNull());
    expect(invoke).toHaveBeenCalledWith("provider_editor", { request: { action: "import_magpie", dry_run: false } });
    app.stop();
  });

  it("renders bottom 4-tab bar, mobile menu toggle, 2-row request cards, and preserves .seg-scroll position", async () => {
    const { app, root } = await mount(runningMock, ["zh-CN"]);
    const bottomNav = root.querySelector('[data-testid="bottom-tab-bar"]');
    expect(bottomNav).not.toBeNull();
    expect([...bottomNav.querySelectorAll("button")].map((b) => b.dataset.tab)).toEqual([
      "dashboard",
      "providers",
      "plugins",
      "settings",
    ]);
    const moreBtn = root.querySelector('[data-action="toggle-mobile-menu"]');
    expect(moreBtn).not.toBeNull();
    moreBtn.click();
    expect(root.querySelector('[data-testid="header-controls"]').classList.contains("is-open")).toBe(true);

    // Recent request cards provide dedicated 2-row mobile structure without breaking lastElementChild desktop column
    const firstRow = root.querySelector('[data-testid="request-row"]');
    const mobileCard = firstRow.querySelector("td.req-mobile-card");
    expect(mobileCard).not.toBeNull();
    expect(mobileCard.children).toHaveLength(2);
    expect(mobileCard.querySelector(".req-card-row1")).not.toBeNull();
    expect(mobileCard.querySelector(".req-card-row2 .req-m-route")).not.toBeNull();
    expect(mobileCard.querySelector(".req-card-row2 .req-m-metrics").textContent).toContain("·");

    // Clicking OpenWork in .seg-scroll preserves scrollLeft across re-render
    root.querySelector('[data-tab="plugins"]').click();
    await vi.waitFor(() => expect(root.querySelector('[data-scroll-id="mcp-clients"]')).not.toBeNull());
    const rail = root.querySelector('[data-scroll-id="mcp-clients"]');
    rail.scrollLeft = 180;
    rail.querySelector('[data-ext-client="openwork"]').click();
    const railAfter = root.querySelector('[data-scroll-id="mcp-clients"]');
    expect(railAfter.scrollLeft).toBe(180);
    expect(railAfter.querySelector('[data-ext-client="openwork"].on')).not.toBeNull();

    // Same for install drawer CLI guide .seg-scroll
    root.querySelector('[data-action="toggle-plugin-install"]').click();
    const cliRail = root.querySelector('[data-scroll-id="ext-guide-clients"]');
    cliRail.scrollLeft = 160;
    cliRail.querySelector('[data-ext-guide-client="openwork"]').click();
    const cliRailAfter = root.querySelector('[data-scroll-id="ext-guide-clients"]');
    expect(cliRailAfter.scrollLeft).toBe(160);
    expect(cliRailAfter.querySelector('[data-ext-guide-client="openwork"].on')).not.toBeNull();
    app.stop();
  });

  it("enforces <= 12 presets with 100% CLI URL parity and safe trailing /v1 stripping", () => {
    expect(PROVIDER_PRESETS.length).toBeLessThanOrEqual(12);
    expect(PROVIDER_PRESETS.length).toBe(12);
    const byId = Object.fromEntries(PROVIDER_PRESETS.map((p) => [p.id, p]));
    expect(byId.gemini.url).toBe("https://generativelanguage.googleapis.com/v1beta/openai");
    expect(byId.glm.url).toBe("https://open.bigmodel.cn/api/paas/v4");
    expect(byId.deepseek.model).toBe("deepseek-chat");
    expect(byId.minimax.url).toBe("https://api.minimaxi.com");
    expect(byId.qwen.url).toBe("https://dashscope.aliyuncs.com/compatible-mode");
    expect(byId.siliconflow.url).toBe("https://api.siliconflow.cn");
    expect(byId.volcengine.url).toBe("https://ark.cn-beijing.volces.com/api/v3");

    expect(normalizeBaseUrl("https://relay.example.com/v1")).toBe("https://relay.example.com");
    expect(normalizeBaseUrl("https://relay.example.com/v1/")).toBe("https://relay.example.com");
    expect(normalizeBaseUrl("https://relay.example.com/openai/v1/")).toBe("https://relay.example.com/openai");
    expect(normalizeBaseUrl("https://generativelanguage.googleapis.com/v1beta/openai")).toBe("https://generativelanguage.googleapis.com/v1beta/openai");
    expect(normalizeBaseUrl("https://open.bigmodel.cn/api/paas/v4")).toBe("https://open.bigmodel.cn/api/paas/v4");
    expect(normalizeBaseUrl("https://ark.cn-beijing.volces.com/api/v3")).toBe("https://ark.cn-beijing.volces.com/api/v3");
  });

  it("completes 1-step API key onboarding in wizard: editable URL, eye toggle, auto-strip /v1, test, bind, and start", async () => {
    const bridge = createBridge(firstRunMock);
    const invoke = vi.spyOn(bridge, "invoke");
    const { app, root } = await mount(firstRunMock, ["zh-CN"], bridge);

    // Base URL is visible & editable right in the wizard card (not hidden)
    const urlInput = root.querySelector('[data-form="setup"] input[name="upstream"]');
    expect(urlInput).not.toBeNull();
    expect(urlInput.type).toBe("url");

    // Pick DeepSeek preset, then edit URL to a relay with trailing /v1
    root.querySelector('[data-wizard-preset="deepseek"]').click();
    expect(root.querySelector('[data-form="setup"] input[name="upstream"]').value).toBe("https://api.deepseek.com");
    root.querySelector('[data-form="setup"] input[name="upstream"]').value = "https://relay.example.com/v1/";

    // API key field has anti-autofill attributes and working show/hide eye toggle
    const keyInput = root.querySelector('[data-form="setup"] input[name="api_key"]');
    expect(keyInput.type).toBe("password");
    expect(keyInput.getAttribute("autocomplete")).toBe("off");
    expect(keyInput.getAttribute("data-lpignore")).toBe("true");
    expect(keyInput.getAttribute("data-1p-ignore")).toBe("true");
    keyInput.value = "sk-one-step-wizard-key";
    keyInput.dispatchEvent(new Event("input", { bubbles: true }));

    root.querySelector('[data-action="toggle-wizard-key"]').click();
    const revealed = root.querySelector('[data-form="setup"] input[name="api_key"]');
    expect(revealed.type).toBe("text");
    expect(revealed.value).toBe("sk-one-step-wizard-key");

    // Claude Code and Codex checkboxes are checked by default
    expect(root.querySelector('[data-wizard-agent="claude"]').checked).toBe(true);
    expect(root.querySelector('[data-wizard-agent="codex"]').checked).toBe(true);

    // Submit "测试并启用" -> create (normalized URL), test, bind claude + codex, start gateway
    const form = root.querySelector('[data-form="setup"]');
    form.dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    await vi.waitFor(() => expect(root.querySelector('[data-testid="wizard"]')).toBeNull());

    expect(invoke).toHaveBeenCalledWith("provider_editor", {
      request: expect.objectContaining({
        action: "create",
        preset: "deepseek",
        name: "deepseek",
        base_url: "https://relay.example.com",
        api_key: "sk-one-step-wizard-key",
        models: ["deepseek-chat"],
      }),
    });
    expect(invoke).toHaveBeenCalledWith("provider_test", {
      request: { name: "deepseek", model: "deepseek-chat" },
    });
    expect(invoke).toHaveBeenCalledWith("bind_agent", { agent: "claude", target: "deepseek/deepseek-chat" });
    expect(invoke).toHaveBeenCalledWith("bind_agent", { agent: "codex", target: "deepseek/deepseek-chat" });
    expect(invoke).toHaveBeenCalledWith("start_gateway");
    expect(root.querySelector(".notice.ok").textContent).toContain("218 ms");
    app.stop();
  });

  it("keeps Base URL editable in Add Provider form, binds checked tools, and tests provider connections with redacted pills", async () => {
    const mock = structuredClone(runningMock);
    mock.providerTests = {
      anthropic: { ok: true, status: 200, latency_ms: 310, provider: "anthropic", model: "claude-opus-5-5", verified_model: "claude-opus-5-5", error: null },
      deepseek: { ok: false, status: 401, latency_ms: 95, provider: "deepseek", model: "deepseek-v4", verified_model: null, error: "providerTestAuthError" },
    };
    const bridge = createBridge(mock);
    const invoke = vi.spyOn(bridge, "invoke");
    const { app, root } = await mount(mock, ["zh-CN"], bridge);

    root.querySelector('[data-tab="providers"]').click();
    root.querySelector('[data-action="toggle-add-provider"]').click();
    root.querySelector('[data-add-preset="qwen"]').click();

    const addForm = root.querySelector('[data-form="provider-create"]');
    const baseUrlInput = addForm.querySelector('input[name="base_url"]');
    expect(baseUrlInput.type).toBe("url");
    expect(baseUrlInput.value).toBe("https://dashscope.aliyuncs.com/compatible-mode");

    // Edit preset URL to a relay ending in /v1 and check "Apply to Claude Code"
    baseUrlInput.value = "https://qwen-relay.example.com/v1";
    addForm.querySelector('input[name="api_key"]').value = "sk-qwen-relay-secret";
    const claudeChk = addForm.querySelector('[data-add-agent="claude"]');
    claudeChk.checked = true;
    claudeChk.dispatchEvent(new Event("change", { bubbles: true }));

    root.querySelector('[data-form="provider-create"]').dispatchEvent(new Event("submit", { bubbles: true, cancelable: true }));
    await vi.waitFor(() => expect(root.querySelector('[data-provider-name="qwen"]')).not.toBeNull());
    expect(invoke).toHaveBeenCalledWith("provider_editor", {
      request: expect.objectContaining({
        action: "create",
        name: "qwen",
        base_url: "https://qwen-relay.example.com",
      }),
    });
    expect(invoke).toHaveBeenCalledWith("bind_agent", { agent: "claude", target: "qwen/qwen-plus" });

    // Click "测试连接" on anthropic (success) and deepseek (401 auth error)
    root.querySelector('[data-test-provider="anthropic"]').click();
    await vi.waitFor(() =>
      expect(root.querySelector('[data-provider-name="anthropic"] [data-testid="provider-test-result"]').textContent).toContain("通 · 310 ms")
    );
    root.querySelector('[data-test-provider="deepseek"]').click();
    await vi.waitFor(() =>
      expect(root.querySelector('[data-provider-name="deepseek"] [data-testid="provider-test-result"]').textContent).toContain("密钥无效 · HTTP 401")
    );
    expect(root.textContent).not.toContain("sk-qwen-relay-secret");
    app.stop();
  });

  it("maintains 100% i18n key parity across all 8 languages", () => {
    const enKeys = Object.keys(messages.en);
    expect(LOCALES).toHaveLength(8);
    for (const loc of LOCALES) {
      for (const key of enKeys) {
        expect(messages[loc][key], `missing i18n key '${key}' in locale '${loc}'`).toBeTruthy();
      }
    }
  });
});
