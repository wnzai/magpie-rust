// Talks to the Tauri backend. Outside Tauri (tests, screenshots, `npm run
// dev`), a mock backend fed by `window.__MAGPIE_RUST_MOCK__` stands in.

function tauriInvoke() {
  return globalThis.__TAURI__?.core?.invoke;
}

function stripTrailingV1(raw) {
  const trimmed = String(raw ?? "").trim();
  const schemeIdx = trimmed.indexOf("://");
  if (schemeIdx === -1) return trimmed;
  const pathIdx = trimmed.indexOf("/", schemeIdx + 3);
  if (pathIdx === -1) return trimmed;
  const origin = trimmed.slice(0, pathIdx);
  let path = trimmed.slice(pathIdx).replace(/\/+$/, "");
  while (/\/v1$/i.test(path)) {
    path = path.slice(0, -3).replace(/\/+$/, "");
  }
  return `${origin}${path}`;
}

export function createBridge(mock = globalThis.__MAGPIE_RUST_MOCK__) {
  const invoke = tauriInvoke();
  if (invoke) return { invoke: (cmd, args) => invoke(cmd, args), mock: false };
  const state = structuredClone(mock ?? { setup: null, running: false, status: null });
  const handlers = {
    load_setup: () => state.setup,
    save_setup: ({ setup }) => {
      state.setup = { ...setup, configDir: "~/.config/magpie-rust", configured: true };
      return { path: "~/.config/magpie-rust/magpie-rust.env" };
    },
    wiring: ({ action, client }) => {
      state.clients ??= {};
      if (action === "connect" || action === "disconnect") state.clients[client] = action === "connect";
      const doc = state.doctor ?? {};
      return {
        clients: state.clients,
        port_available: doc.port_available ?? !state.running,
        gateway_running: doc.gateway_running ?? Boolean(state.running),
        registry_error: doc.registry_error ?? null,
        upstreams: doc.upstreams ?? state.status?.upstreams ?? [],
      };
    },
    bind_agent: ({ agent, target }) => {
      if (!["claude", "codex", "opencode", "gemini"].includes(agent)) throw new Error("invalid agent name");
      if (typeof target !== "string" || !target.trim()) throw new Error("invalid agent target");
      if (state.status) {
        state.status.agent_routes ??= {};
        state.status.agent_routes[agent] = target;
      }
      return { ok: true, agent, target };
    },
    save_settings: ({ settings, routes }) => {
      state.setup.routes = routes;
      state.setup.upstream = routes.upstream;
      state.setup = { ...state.setup, settings };
      return null;
    },
    gateway_state: () => ({ running: state.running, address: state.running ? state.setup?.listen : null, error: null }),
    start_gateway: () => {
      state.running = true;
      return { running: true, address: state.setup?.listen, error: null };
    },
    stop_gateway: () => {
      state.running = false;
      return { running: false, address: null, error: null };
    },
    gateway_status: () => (state.running ? state.status : null),
    provider_editor: ({ request }) => {
      if (request.action === "create") {
        const name = String(request.name ?? "").trim();
        if (!name || name.startsWith("-") || name.includes("..")) throw "providerInvalid";
        state.status ??= { providers: [], groups: [], agent_routes: {}, recent_requests: [], tasks: [] };
        state.status.providers ??= [];
        const existingIdx = state.status.providers.findIndex((p) => p.name === name);
        const created = {
          name,
          protocol: request.protocol || "openai",
          base_url: stripTrailingV1(request.base_url || "https://api.openai.com"),
          models: Array.isArray(request.models) ? request.models : [],
          priority: 100,
          weight: 1,
          enabled: true,
          auth: "api-key",
          api_key_configured: Boolean(request.api_key || request.api_key_env || request.preset === "ollama"),
          api_key_env: request.api_key_env || null,
          api_key_source: request.api_key_env ? `env:${request.api_key_env}` : request.api_key ? "inline" : "none",
          revision: 0,
        };
        if (existingIdx >= 0) state.status.providers[existingIdx] = created;
        else state.status.providers.push(created);
        return { ok: true, name, created: true };
      }
      if (request.action === "import_magpie") {
        const dryRun = Boolean(request.dry_run);
        const fixture = state.magpieImport ?? {
          imported: ["anthropic-legacy"],
          overwritten: [],
          skipped: [],
          warnings: [],
          oauth_logins_found: 0,
          oauth_logins_imported: [],
          providers: [
            {
              name: "anthropic-legacy",
              action: "imported",
              protocol: "anthropic",
              base_url: "https://api.anthropic.com",
              auth: "api-key",
              models: ["claude-sonnet-4-6"],
            },
          ],
        };
        if (!dryRun && state.status) {
          state.status.providers ??= [];
          for (const item of fixture.providers ?? []) {
            if (!state.status.providers.some((p) => p.name === item.name)) {
              state.status.providers.push({
                name: item.name,
                protocol: item.protocol,
                base_url: item.base_url,
                models: item.models ?? [],
                priority: 100,
                weight: 1,
                enabled: true,
                auth: item.auth ?? "api-key",
                api_key_configured: true,
                revision: 0,
              });
            }
          }
        }
        return structuredClone({ ok: true, dry_run: dryRun, ...fixture });
      }
      const providers = state.status?.providers ?? [];
      if (request.action === "list") return providers.map(p => p.name);
      const p = providers.find(p => p.name === request.name);
      if (!p) throw "providerMissing";
      if (request.action === "read") {
        const { name, protocol, base_url, models, priority, weight, enabled } = p;
        return { name, protocol, base_url, models, priority, weight, enabled,
          auth: p.auth ?? "api-key", uses_env: Boolean(p.api_key_env),
          fixed_origin: Boolean(p.api_key_env) || p.api_key_count > 1, revision: String(p.revision ?? 0) };
      }
      if (request.revision !== String(p.revision ?? 0)) throw "providerStale";
      const { api_key, api_key_env, ...patch } = request.patch;
      if (patch.base_url) patch.base_url = stripTrailingV1(patch.base_url);
      Object.assign(p, patch);
      if (api_key || api_key_env) p.api_key_configured = true;
      p.revision = (p.revision ?? 0) + 1;
      return { restart: Boolean(patch.base_url) };
    },
    provider_test: ({ request = {} } = {}) => {
      const name = String(request.name ?? "").trim();
      if (!name || name.startsWith("-") || name.includes("..") || "api_key" in request) {
        throw "providerInvalid";
      }
      const override = state.providerTests?.[name];
      if (override) return structuredClone(override);
      const p = (state.status?.providers ?? []).find((item) => item.name === name);
      if (!p || !p.enabled) {
        return { ok: false, status: 0, latency_ms: 0, provider: name, model: request.model || "", verified_model: null, error: "providerTestDisabled" };
      }
      const hasKey = Boolean(p.api_key_configured || p.name === "ollama");
      if (!hasKey) {
        return { ok: false, status: 0, latency_ms: 0, provider: name, model: request.model || p.models?.[0] || "", verified_model: null, error: "providerTestMissingKey" };
      }
      const model = request.model || p.models?.[0] || "default";
      return { ok: true, status: 200, latency_ms: 218, provider: name, model, verified_model: model, error: null };
    },
    gateway_quota: ({ window = "all", format = "json" } = {}) => {
      if (!state.running || !state.status) return null;
      if (format === "csv") return state.quotaCsv ?? null;
      return JSON.stringify({ window, ...(state.status.usage_ledger ?? {}) });
    },
    check_update: ({ manual = false } = {}) => {
      if (state.update) {
        const u = structuredClone(state.update);
        if (!manual && !u.auto_check) return { ...u, status: "disabled", cached: true };
        return { ...u, cached: !manual };
      }
      return {
        current_version: state.setup?.appVersion || state.status?.version || "0.13.3",
        latest_version: state.setup?.appVersion || state.status?.version || "0.13.3",
        update_available: false,
        status: "up_to_date",
        cached: !manual,
        auto_check: true,
        skipped_version: null,
        dismissed_version: null,
        release_url: "https://github.com/wnzai/magpie-rust/releases/latest",
        install_method: "desktop-macos",
        upgrade_command: "curl -fsSL https://raw.githubusercontent.com/wnzai/magpie-rust/main/scripts/install.sh | sh -s -- --desktop",
        checked_at_unix_s: 0,
        retry_after_unix_s: null,
      };
    },
    set_update_pref: ({ action, version = null, enabled = null } = {}) => {
      state.update ??= handlers.check_update({ manual: false });
      if (action === "skip") state.update.skipped_version = version;
      if (action === "dismiss") state.update.dismissed_version = version;
      if (action === "clear_skip") {
        state.update.skipped_version = null;
        state.update.dismissed_version = null;
      }
      if (action === "set_auto") state.update.auto_check = Boolean(enabled);
      return structuredClone(state.update);
    },
    open_release_url: ({ url }) => {
      state.openedUrls ??= [];
      state.openedUrls.push(url);
      return null;
    },
    extensions: ({ request = {} } = {}) => {
      const clients = ["openwork", "opencode", "claude", "codex", "gemini", "cursor"];
      state.extensions ??= {
        clients,
        mcp: { supported: true, probe_supported: false, mcp_client_supported: false, mcp_add_plugin_supported: false, offline_ok: true, error: null, servers: [] },
        plugin_host: { supported: false, error: null, plugins: [] },
        plugin_routes: { supported: true, error: null, routes: [] },
        probes: {},
      };
      const ext = state.extensions;
      const action = request.action;
      if (action === "snapshot") {
        return structuredClone({
          clients: ext.clients ?? clients,
          mcp: ext.mcp,
          plugin_host: ext.plugin_host,
          plugin_routes: ext.plugin_routes,
        });
      }
      if (action === "mcp_enable" || action === "mcp_disable") {
        if (!ext.mcp?.supported) throw "extUnsupported";
        const server = (ext.mcp.servers ?? []).find((s) => s.name === request.name);
        if (!server) throw "extMcpUnknown";
        const enabled = action === "mcp_enable";
        server.enabled = enabled;
        server.visible_clients = !enabled
          ? []
          : server.all_clients
            ? [...(ext.clients ?? clients)]
            : (ext.clients ?? clients).filter((c) => (server.clients ?? []).includes(c));
        return { ok: true, name: server.name, enabled };
      }
      if (action === "mcp_probe" || action === "mcp_probe_all" || action === "mcp_probe_server") {
        if (!ext.mcp?.supported || !ext.mcp?.probe_supported) {
          return { supported: false, results: [] };
        }
        const servers = ext.mcp.servers ?? [];
        let target = null;
        if (action === "mcp_probe_server") {
          if (typeof request.name !== "string" || !request.name) throw "extInvalidName";
          target = request.name;
        } else if (action === "mcp_probe" && typeof request.name === "string" && request.name) {
          target = request.name;
        }
        if (target !== null) {
          const found = servers.find((s) => s.name === target && s.enabled);
          if (!found) throw "extMcpUnknown";
        }
        const enabledServers = servers.filter((s) => s.enabled && (target === null || s.name === target));
        const probeMap = ext.probes ?? {};
        const results = enabledServers.map((s) => {
          if (probeMap[s.name]) return structuredClone(probeMap[s.name]);
          const counts = {};
          for (const c of s.visible_clients ?? []) counts[c] = 1;
          return {
            name: s.name,
            state: "ok",
            why: null,
            detail: null,
            protocol: "2025-06-18",
            list_ms: 18,
            tools: 1,
            clients: counts,
            drift: null,
          };
        });
        return { supported: true, results };
      }
      if (action === "plugin_enable" || action === "plugin_disable") {
        if (!ext.plugin_host?.supported) throw "extUnsupported";
        const plugin = (ext.plugin_host.plugins ?? []).find((p) => p.name === request.name);
        if (!plugin) throw "extPluginUnknown";
        const enabled = action === "plugin_enable";
        if (enabled && (plugin.status === "changed" || plugin.status === "unavailable")) {
          throw "extPluginChanged";
        }
        plugin.status = enabled ? "enabled" : "disabled";
        return { ok: true, name: plugin.name, enabled };
      }
      if (action === "plugin_check") {
        if (!ext.plugin_host?.supported) throw "extUnsupported";
        const src = String(request.source ?? "").trim();
        if (!src || src.includes("..") || /^(file|javascript|data|http):/i.test(src)) {
          throw "extInvalidSource";
        }
        const custom = ext.checkFixtures?.[src];
        if (custom) return structuredClone(custom);
        const tail = src.replace(/\/+$/, "").split("/").pop()?.replace(/\.(zip|tgz|tar\.gz|git)$/i, "") || "demo-plugin";
        const cleanName = tail.toLowerCase().replace(/[^a-z0-9_-]/g, "-").replace(/^-+|-+$/g, "").slice(0, 24) || "demo-plugin";
        const sha256 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        return {
          ok: true,
          executed: false,
          source_kind: (src.startsWith("github:") || src.startsWith("https://github.com/")) ? "github" : src.startsWith("/") || src.startsWith("./") ? "local" : "package",
          package: cleanName,
          version: "1.0.0",
          entry: "index.ts",
          sha256,
          digest_prefix: sha256.slice(0, 12),
          status: "bun_entry",
          limitations: ["Static inspection only; runs with OS user privileges once enabled."],
          suggested_name: cleanName,
        };
      }
      if (action === "plugin_trust") {
        if (!ext.plugin_host?.supported) throw "extUnsupported";
        const name = String(request.name ?? "").trim();
        const sha256 = String(request.sha256 ?? "").trim().toLowerCase();
        if (!/^[A-Za-z0-9][A-Za-z0-9_-]{0,23}$/.test(name)) throw "extInvalidName";
        if (!/^[0-9a-f]{64}$/.test(sha256)) throw "extInvalidDigest";
        ext.plugin_host.plugins ??= [];
        const existingIdx = ext.plugin_host.plugins.findIndex((p) => p.name === name);
        const entry = {
          name,
          status: "disabled",
          package: name,
          version: "1.0.0",
          entry: "index.ts",
          digest_prefix: sha256.slice(0, 12),
          runtime: { state: "idle", rss_bytes: 0 },
          auth_methods: [],
          configured: false,
        };
        if (existingIdx >= 0) ext.plugin_host.plugins[existingIdx] = entry;
        else ext.plugin_host.plugins.push(entry);
        return { ok: true, name, action: "trusted_disabled", status: "disabled" };
      }
      if (action === "plugin_auth_methods") {
        const plugin = ext.plugin_host.plugins.find(p => p.name === request.name);
        if (!plugin || plugin.status !== "enabled") throw "extPluginUnknown";
        return { providers: plugin.providers ?? [{ provider: plugin.name, methods: [
          { index: 0, type: "oauth", label: "OAuth", prompts: [] },
        ] }] };
      }
      if (action === "plugin_login") {
        if (!ext.plugin_host?.supported) throw "extUnsupported";
        const plugin = (ext.plugin_host.plugins ?? []).find((p) => p.name === request.name);
        if (!plugin) throw "extPluginUnknown";
        ext.loginStates ??= {};
        const expires = Math.floor(Date.now() / 1000) + 7200;
        ext.loginStates[plugin.name] = { logged_in: true, expires };
        return { ok: true, name: plugin.name, logged_in: true, expires };
      }
      if (action === "plugin_status") {
        if (!ext.plugin_host?.supported) throw "extUnsupported";
        const plugin = (ext.plugin_host.plugins ?? []).find((p) => p.name === request.name);
        if (!plugin) throw "extPluginUnknown";
        const st = ext.loginStates?.[plugin.name] ?? { logged_in: false, expires: null };
        return { ok: true, name: plugin.name, ...st };
      }
      if (action === "plugin_configure") {
        if (!ext.plugin_host?.supported) throw "extUnsupported";
        const plugin = (ext.plugin_host.plugins ?? []).find((p) => p.name === request.name);
        if (!plugin) throw "extPluginUnknown";
        if (!request.options || typeof request.options !== "object" || Array.isArray(request.options)) {
          throw "extInvalidRequest";
        }
        ext.pluginConfigs ??= {};
        ext.pluginConfigs[plugin.name] = structuredClone(request.options);
        plugin.configured = Object.keys(request.options).length > 0;
        return { ok: true, name: plugin.name, configured: plugin.configured, restart_required: plugin.status === "enabled" };
      }
      throw "extInvalidRequest";
    },
  };
  return {
    mock: true,
    state,
    invoke: async (cmd, args = {}) => {
      if (!(cmd in handlers)) throw new Error(`unknown command ${cmd}`);
      return handlers[cmd](args);
    },
  };
}
