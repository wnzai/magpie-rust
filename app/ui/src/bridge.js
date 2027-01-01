// Talks to the Tauri backend. Outside Tauri (tests, screenshots, `npm run
// dev`), a mock backend fed by `window.__MAGPIE_RUST_MOCK__` stands in.

function tauriInvoke() {
  return globalThis.__TAURI__?.core?.invoke;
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
      Object.assign(p, patch);
      if (api_key || api_key_env) p.api_key_configured = true;
      p.revision = (p.revision ?? 0) + 1;
      return { restart: Boolean(patch.base_url) };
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
