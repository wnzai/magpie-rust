// Plugin Center & MCP Services view for Magpie-Rust Desktop.
// Security invariants:
// - Strictly validates plugin sources on the frontend BEFORE invoking Tauri IPC.
// - Pre-check (`plugin_check`) never executes any plugin code.
// - Trust (`plugin_trust`) always registers the plugin in disabled state (0 MB / idle).
// - Per-card `plugin_configure` submits only that card's options without touching other cards.

const SAFE_PROTOCOL_RE = /^[0-9A-Za-z._-]{1,32}$/;
const SAFE_DIGEST_PREFIX_RE = /^[0-9a-f]{6,16}$/i;
const SAFE_LOOPBACK_RE = /^http:\/\/(127\.0\.0\.1|\[::1\]):[1-9]\d{0,4}$/;
const SAFE_PACKAGE_RE = /^(?:@[A-Za-z0-9][A-Za-z0-9._-]{0,31}\/)?[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/;
const SAFE_VERSION_RE = /^[A-Za-z0-9][A-Za-z0-9._+-]{0,31}$/;
const SAFE_ENTRY_RE = /^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/;
const SAFE_PLUGIN_NAME_RE = /^[A-Za-z0-9][A-Za-z0-9_-]{0,23}$/;
const SAFE_GITHUB_IDENT_RE = /^[A-Za-z0-9][A-Za-z0-9._-]{0,99}$/;
const SAFE_NPM_SPEC_RE = /^(?:@[a-z0-9][a-z0-9._-]{0,31}\/)?[a-z0-9][a-z0-9._-]{0,63}(?:@(?:latest|\d+\.\d+\.\d+(?:[+-][A-Za-z0-9._-]+)?))?$/;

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

export function isValidPluginAlias(name) {
  return typeof name === "string" && SAFE_PLUGIN_NAME_RE.test(name.trim());
}

/**
 * Strict client-side plugin source validator (mirrors Rust `parse_plugin_source`).
 * Rejects `file://`, `javascript:`, `data:`, non-GitHub URLs, `..` traversal,
 * leading `-`, control chars, whitespace, and malformed package specs.
 */
export function validatePluginSource(raw) {
  if (typeof raw !== "string") return { ok: false, errorKey: "extInvalidSource" };
  const s = raw.trim();
  if (!s || s.length > 512 || s.startsWith("-") || /[\s\u0000-\u001f\u007f]/.test(s)) {
    return { ok: false, errorKey: "extInvalidSource" };
  }
  const lower = s.toLowerCase();
  for (const bad of ["file:", "javascript:", "data:", "vbscript:", "http:", "ftp:", "ssh:", "git:"]) {
    if (lower.startsWith(bad)) return { ok: false, errorKey: "extInvalidSource" };
  }
  if (s.includes("..")) return { ok: false, errorKey: "extInvalidSource" };

  if (s.startsWith("github:")) {
    const [repo, ref, ...extra] = s.slice(7).split("#");
    if (extra.length || ref === "" || s.endsWith("/") || repo.split("/").length !== 2) return { ok: false, errorKey: "extInvalidSource" };
    return validatePluginSource(`https://github.com/${repo}${ref ? "/tree/" + ref : ""}`);
  }
  if (lower.startsWith("https://")) {
    if (!s.startsWith("https://github.com/")) return { ok: false, errorKey: "extInvalidSource" };
    const rest = s.slice("https://github.com/".length).replace(/\/+$/, "");
    if (/[?#@\\% ]/.test(rest)) return { ok: false, errorKey: "extInvalidSource" };
    const parts = rest.split("/");
    if (parts.length === 2) {
      const owner = parts[0];
      const repo = parts[1].endsWith(".git") ? parts[1].slice(0, -4) : parts[1];
      if (SAFE_GITHUB_IDENT_RE.test(owner) && SAFE_GITHUB_IDENT_RE.test(repo)) {
        return { ok: true, kind: "github" };
      }
      return { ok: false, errorKey: "extInvalidSource" };
    }
    if (parts.length >= 4 && parts.length <= 6 && parts[2] === "tree") {
      const [owner, repo, , ...refParts] = parts;
      const refOk = refParts.length > 0 && refParts.every((seg) => SAFE_GITHUB_IDENT_RE.test(seg));
      if (SAFE_GITHUB_IDENT_RE.test(owner) && SAFE_GITHUB_IDENT_RE.test(repo) && refOk) {
        return { ok: true, kind: "github" };
      }
    }
    return { ok: false, errorKey: "extInvalidSource" };
  }

  if (s.includes("://")) return { ok: false, errorKey: "extInvalidSource" };

  const isWinAbs = /^[A-Za-z]:[/\\]/.test(s);
  if (s.startsWith("/") || s.startsWith("./") || isWinAbs) {
    if (lower.endsWith(".zip") || lower.endsWith(".tgz") || lower.endsWith(".tar.gz")) {
      return { ok: true, kind: "archive" };
    }
    return { ok: true, kind: "local" };
  }

  if (SAFE_NPM_SPEC_RE.test(s.replace(/^npm:/, ""))) {
    return { ok: true, kind: "package" };
  }
  return { ok: false, errorKey: "extInvalidSource" };
}

export function formatPluginRuntime(plugin, t) {
  const status = ["enabled", "disabled", "changed", "unavailable"].includes(plugin?.status)
    ? plugin.status
    : "unavailable";
  if (status === "changed") {
    return { cls: "amber", text: `⚠ ${t("extPluginStatusChanged")}`, state: "changed" };
  }
  if (status === "unavailable") {
    return { cls: "warn", text: `⚠ ${t("extPluginStatusUnavailable")}`, state: "unavailable" };
  }
  const rt = plugin?.runtime && typeof plugin.runtime === "object" ? plugin.runtime : null;
  const isRunning = rt?.state === "running";
  const rssBytes = Number(rt?.rss_bytes ?? 0) || 0;
  if (isRunning) {
    const mb = Math.max(1, Math.round(rssBytes / 1048576));
    return { cls: "ok", text: `● ${t("pluginRuntimeRunning", { mb })}`, state: "running" };
  }
  return { cls: "", text: `○ ${t("pluginRuntimeIdle")}`, state: "idle" };
}

export function renderPluginsView(app, { t, escape, clientLabel, extErrorText, NO_AUTOFILL_ATTRS, MCP_CLIENTS }) {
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
    const c = ext.confirm;
    if (!c || c.kind !== kind || c.name !== name || c.enabled !== targetEnabled) return "";
    const msgKey = kind === "mcp"
      ? (targetEnabled ? "extConfirmMcpEnable" : "extConfirmMcpDisable")
      : (targetEnabled ? "extConfirmPluginEnable" : "extConfirmPluginDisable");
    const busy = ext.loading || ext.busyTarget === `${kind}:${name}`;
    return `<div class="ext-confirm" data-testid="ext-confirm" role="alertdialog">
      <span>${escape(t(msgKey, { name }))}</span>
      <div class="ext-confirm-actions">
        <button type="button" class="primary" data-ext-confirm="yes" ${busy ? "disabled" : ""}>${t("extConfirm")}</button>
        <button type="button" data-ext-confirm="no" ${busy ? "disabled" : ""}>${t("extCancel")}</button>
      </div>
    </div>`;
  }

  // CLI quickstart guide (tucked into collapsible "Install via CLI" inside Install Drawer)
  const guideClient = MCP_CLIENTS.includes(ext.guideClient) ? ext.guideClient : "codex";
  const mcpClientSupported = Boolean(mcp?.mcp_client_supported);
  const addCmd = `magpie-rust mcp add local --client ${guideClient} -- /abs/path/to/server`;
  const mcpClientCmd = guideClient === "openwork"
    ? [
        "magpie-rust mcp-client preview openwork --project /abs/path/to/workspace",
        "magpie-rust mcp-client connect openwork --project /abs/path/to/workspace",
      ].join("\n")
    : [
        `magpie-rust mcp-client preview ${guideClient} --project /abs/path/to/project`,
        `magpie-rust mcp-client connect ${guideClient} --project /abs/path/to/project`,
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
    const cmd = "magpie-rust";
    const args = ["mcp", "serve", "--client", guideClient];
    if (guideClient === "codex") {
      return {
        file: ".codex/config.toml",
        code: `[mcp_servers.magpie-rust]\ncommand = "${cmd}"\nargs = ${JSON.stringify(args)}`,
      };
    }
    if (guideClient === "openwork") {
      return {
        file: "opencode.jsonc",
        code: JSON.stringify({ mcp: { "magpie-rust": { type: "local", command: [cmd, ...args], enabled: true } } }, null, 2),
      };
    }
    if (guideClient === "opencode") {
      return {
        file: "opencode.jsonc",
        code: JSON.stringify({ mcp: { servers: { "magpie-rust": { command: [cmd, ...args] } } } }, null, 2),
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

  // Install drawer preview card
  const preview = ext.preview;
  const previewHtml = preview ? `<div class="plugin-preview" data-testid="plugin-preview">
    <div class="plugin-preview-head">
      <strong>${escape(preview.package || preview.suggested_name || "plugin")}</strong>
      ${preview.version ? `<span class="tag mono">v${escape(preview.version)}</span>` : ""}
      ${preview.entry ? `<span class="tag mono">${escape(preview.entry)}</span>` : ""}
      <span class="tag mono" data-testid="plugin-preview-digest">sha256:${escape(preview.digest_prefix || String(preview.sha256 || "").slice(0, 12))}</span>
    </div>
    ${Array.isArray(preview.limitations) && preview.limitations.length ? `<ul class="plugin-limitations" data-testid="plugin-limitations">${preview.limitations.map((item) => `<li>${escape(item)}</li>`).join("")}</ul>` : `<p class="small muted" data-testid="plugin-limitations">${escape(t("pluginNoLimitations"))}</p>`}
    <form class="plugin-trust-form" data-form="plugin-trust" autocomplete="off">
      <label>${escape(t("pluginAliasLabel"))}
        <input name="name" required maxlength="24" ${NO_AUTOFILL_ATTRS} value="${escape(ext.trustAlias || preview.suggested_name || "plugin")}">
      </label>
      <div class="plugin-preview-actions">
        <button type="submit" class="primary" data-action="plugin-trust" ${ext.trusting ? "disabled" : ""}>${escape(ext.trusting ? t("pluginTrusting") : t("pluginTrustInstall"))}</button>
        <button type="button" data-action="plugin-preview-clear" ${ext.trusting ? "disabled" : ""}>${escape(t("extCancel"))}</button>
      </div>
    </form>
  </div>` : "";

  const installDrawer = `<section class="card install-drawer" data-testid="plugin-install-drawer" ${ext.installOpen ? "" : "hidden"}>
    <div class="card-head">
      <h2>${escape(t("pluginInstallTitle"))}</h2>
      <span class="hint">${escape(t("pluginInstallSafety"))}</span>
    </div>
    <form class="install-form" data-form="plugin-check" autocomplete="off">
      <div class="install-input-row">
        <input type="text" name="source" data-plugin-source ${NO_AUTOFILL_ATTRS} placeholder="${escape(t("pluginSourcePlaceholder"))}" value="${escape(ext.sourceInput || "")}" aria-label="${escape(t("pluginSourcePlaceholder"))}">
        <button type="submit" class="${preview ? "" : "primary"}" data-action="plugin-check" ${ext.checking ? "disabled" : ""}>${escape(ext.checking ? t("pluginChecking") : t("pluginCheckBtn"))}</button>
      </div>
      <div class="dropzone" data-plugin-dropzone tabindex="0" role="region" aria-label="${escape(t("pluginDropHint"))}">
        <span class="small muted">${escape(t("pluginDropHint"))}</span>
      </div>
    </form>
    ${ext.installError ? `<div class="ext-banner err" data-testid="plugin-install-error" role="alert">${escape(extErrorText(ext.installError))}</div>` : ""}
    ${previewHtml}
    <details class="ext-cli-collapse" data-testid="ext-quickstart" data-drawer="ext-cli" ${ext.guideOpen ? "open" : ""}>
      <summary>${escape(t("pluginInstallViaCli"))}</summary>
      <div class="ext-cli-inner">
        <div class="ext-toolbar">
          <div class="seg seg-scroll" data-scroll-id="ext-guide-clients" role="group">${guidePills}</div>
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
      </div>
    </details>
  </section>`;

  // Plugin cards grid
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
    const gridHtml = plugins.length
      ? `<div class="plugin-grid">${plugins.map((p) => {
          const name = String(p.name ?? "");
          const status = ["enabled", "disabled", "changed", "unavailable"].includes(p.status) ? p.status : "unavailable";
          const dotCls = status === "enabled" ? "on" : status === "changed" ? "warn" : status === "unavailable" ? "err" : "";
          const rt = formatPluginRuntime(p, t);
          const statusBadge = status === "enabled"
            ? `<span class="tag ok">${escape(t("extStatusEnabled"))}</span>`
            : status === "disabled"
              ? `<span class="tag">${escape(t("extStatusDisabled"))}</span>`
              : status === "changed"
                ? `<span class="tag amber">${escape(t("extPluginStatusChanged"))}</span>`
                : `<span class="tag warn">${escape(t("extPluginStatusUnavailable"))}</span>`;
          const canToggle = status === "enabled" || status === "disabled";
          const targetEnabled = status !== "enabled";
          const busy = ext.busyTarget === `plugin:${name}`;
          const pkg = safePackage(p.package);
          const ver = safeVersion(p.version);
          const entry = safeEntry(p.entry);
          // The offline snapshot never executes plugin hooks. Discover only on click.
          const hasLogin = status === "enabled";
          const loginInfo = ext.loginStates?.[name];
          const loginBadge = loginInfo
            ? `<span class="tag ${loginInfo.logged_in ? "ok" : ""}" data-testid="plugin-login-status">${escape(t(loginInfo.logged_in ? "pluginLoggedIn" : "pluginLoggedOut"))}</span>`
            : "";
          const metaParts = [];
          if (pkg) metaParts.push(`<span class="mono">${escape(pkg)}</span>`);
          if (ver) metaParts.push(`<span class="mono">v${escape(ver)}</span>`);
          if (entry) metaParts.push(`<span class="mono">${escape(entry)}</span>`);
          if (typeof p.digest_prefix === "string" && SAFE_DIGEST_PREFIX_RE.test(p.digest_prefix)) {
            metaParts.push(`<span class="mono muted">${escape(p.digest_prefix)}</span>`);
          }
          const helpBanner = status === "changed"
            ? `<div class="ext-banner warn" data-testid="plugin-trust-changed">${escape(t("extPluginChangedHelp"))}</div>`
            : status === "unavailable"
              ? `<div class="ext-banner err" data-testid="plugin-source-unavailable">${escape(t("extPluginUnavailableHelp"))}</div>`
              : "";
          const cfgOpen = Boolean(ext.configOpen?.[name]);
          const draft = ext.configDrafts?.[name] ?? {};
          const cfgNotice = ext.configNotices?.[name];
          const cfgForm = cfgOpen ? `<form class="plugin-cfg-form" data-form="plugin-config" data-plugin-config-name="${escape(name)}" autocomplete="off">
            <div class="plugin-cfg-fields">
              <label>${escape(t("pluginScope"))}<select name="scope"><option value="provider">${escape(t("pluginProvider"))}</option><option value="mcp" ${draft.mcp ? "selected" : ""}>MCP</option></select></label>
              ${draft.mcp ? "" : `<label>${escape(t("providerNameLabel"))}<input name="provider" required ${NO_AUTOFILL_ATTRS} value="${escape(draft.provider ?? loginInfo?.provider ?? name)}"></label>
                <span class="small muted">${escape(t("pluginNonSecret"))}</span>`}
              ${(draft.rows ?? [{}]).map((row,i) => `<div class="plugin-cfg-fields" data-option>
                <label>${escape(t("pluginOptionKey"))}<input name="opt_key${i || ""}" ${NO_AUTOFILL_ATTRS} placeholder="timeout_ms" value="${escape(row.key)}"></label>
                <label>${escape(t("pluginOptionValue"))}<input name="opt_value${i || ""}" ${NO_AUTOFILL_ATTRS} placeholder="5000" value="${escape(row.value)}"></label>
              </div>`).join("")}
            </div>
            <div class="plugin-cfg-actions">
              <button type="button" data-plugin-more="${escape(name)}">+ ${escape(t("pluginOptionKey"))}</button>
              <button type="submit" ${busy ? "disabled" : ""}>${escape(t("pluginSaveConfig"))}</button>
              <button type="submit" value="clear" ${busy ? "disabled" : ""}>${escape(t(draft.mcp ? "pluginClearMcp" : "pluginUnset"))}</button>
              <button type="button" class="ghost" data-plugin-config-toggle="${escape(name)}">${escape(t("extCancel"))}</button>
            </div>
          </form>` : "";
          const cfgStatus = cfgNotice
            ? `<span class="small ${cfgNotice.error ? "bad" : "ok"}" role="status" data-testid="plugin-config-status">${escape(cfgNotice.text)}</span>`
            : "";

          return `<article class="plugin-card" data-testid="local-plugin" data-plugin="${escape(name)}">
            <div class="plugin-card-head">
              <span class="dot ${dotCls}"></span>
              <strong class="mono">${escape(name)}</strong>
              ${ver ? `<span class="small muted mono">v${escape(ver)}</span>` : ""}
              ${statusBadge}
            </div>
            <div class="plugin-card-runtime">
              <span class="tag ${rt.cls}" data-testid="plugin-runtime">${escape(rt.text)}</span>
              ${loginBadge}
              ${p.configured ? `<span class="tag">${escape(t("pluginConfigured"))}</span>` : ""}
            </div>
            ${metaParts.length ? `<div class="plugin-card-meta">${metaParts.join('<span class="muted">·</span>')}</div>` : ""}
            <div class="plugin-card-actions">
              ${canToggle ? `<button type="button" data-ext-toggle-kind="plugin" data-ext-toggle-name="${escape(name)}" data-ext-toggle-next="${targetEnabled ? "1" : "0"}" ${busy ? "disabled" : ""}>${t(status === "enabled" ? "extDisable" : "extEnable")}</button>` : ""}
              ${hasLogin ? `<button type="button" data-plugin-login="${escape(name)}" ${busy ? "disabled" : ""}>${escape(t("pluginLogin"))}</button>` : ""}
              ${canToggle ? `<button type="button" class="ghost" data-plugin-config-toggle="${escape(name)}" aria-expanded="${cfgOpen}">${escape(t("pluginConfigure"))}</button>` : ""}
            </div>
            ${helpBanner}
            ${confirmBar("plugin", name, targetEnabled)}
            ${cfgForm}
            ${cfgStatus}
          </article>`;
        }).join("")}</div>`
      : `<p class="muted">${escape(t("extPluginEmpty"))}</p>`;
    pluginBody = `${pluginActionBanner}${gridHtml}`;
  }

  const routesList = pr?.supported && Array.isArray(pr.routes) ? pr.routes : [];
  const routesSection = routesList.length
    ? `<h3 class="sub">${escape(t("extRoutesTitle"))}</h3><div class="ext-list">${routesList
        .filter((r) => typeof r?.model === "string" && r.model.startsWith("plugin/") && typeof r?.gateway === "string" && SAFE_LOOPBACK_RE.test(r.gateway))
        .map((r) => `<div class="ext-row" data-testid="plugin-route"><div class="ext-row-top">
          <strong class="mono">${escape(r.model)}</strong>
          <span class="mono muted small">${escape(r.gateway)}</span>
          ${r.key_required ? `<span class="tag">${escape(t("extRoutesKeyRequired"))}</span>` : ""}
        </div></div>`).join("")}</div>`
    : "";

  // MCP Services section (below Plugin Center)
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
      <div class="seg seg-scroll" data-scroll-id="mcp-clients" role="group" aria-label="${escape(t("extClientFilter"))}">${clientPills}</div>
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

  return `
    <section class="card" data-testid="extensions">
      <div class="card-head">
        <h2>${escape(t("pluginCenterTitle"))}</h2>
        <div class="ext-head-actions">
          <button type="button" data-ext-action="refresh" ${ext.loading || ext.busyTarget ? "disabled" : ""}>${t("extRefresh")}</button>
          <button type="button" class="${ext.installOpen ? "" : "primary"}" data-action="toggle-plugin-install" aria-expanded="${Boolean(ext.installOpen)}">${escape(t("pluginInstallCta"))}</button>
        </div>
      </div>
      <p class="muted">${t("extIntro")}</p>
      ${snap && ext.snapshotError ? `<div class="ext-banner err" role="status">${escape(extErrorText(ext.snapshotError))}</div>` : ""}
    </section>
    ${installDrawer}
    <section class="card" data-testid="plugin-host">
      <div class="card-head">
        <h2>${escape(t("extPluginTitle"))}</h2>
        <span class="hint">${escape(t("pluginTrustHint"))}</span>
      </div>
      ${pluginBody}
      ${routesSection}
    </section>
    <section class="card" data-testid="mcp-backends">
      <div class="card-head">
        <h2>${escape(t("extMcpTitle"))}</h2>
        ${mcpHeaderMeta}
        <div class="ext-head-actions">
          ${probeSupported ? `<button type="button" data-ext-probe-all ${enabledCount === 0 || ext.probing ? "disabled" : ""}>${ext.probing?.scope === "all" ? t("extProbing") : t("extProbeAll")}</button>` : ""}
        </div>
      </div>
      <p class="small muted" style="margin:0 0 .55rem">${escape(t("extProbeNote"))}</p>
      ${mcpBody}
    </section>`;
}

// Keep credentials in the native dialog only. Dashboard refreshes replace the
// app root and must never copy passwords or Cookies into drafts or HTML.
export function choosePluginLogin(name, providers, { t, escape, NO_AUTOFILL_ATTRS }) {
  const choices = providers.flatMap(({ provider, methods, importable, importFrom }) => [
    ...methods.filter(m => ["api", "oauth"].includes(m.type)).map(m => ({ ...m, provider })),
    ...(importable ? [{ provider, type: "import", label: t("pluginImport"), importFrom, index: 0 }] : []),
  ]);
  if (!choices.length) throw new Error("pluginNoMethods");
  const dialog = document.createElement("dialog");
  dialog.className = "plugin-auth";
  dialog.setAttribute("aria-labelledby", "plugin-auth-title");
  dialog.innerHTML = `<form autocomplete="off" data-form="plugin-login">
    <h2 id="plugin-auth-title">${escape(t("pluginLogin"))} · ${escape(name)}</h2>
    <fieldset><legend>${escape(t("pluginMethod"))}</legend>
    ${choices.map((m, i) => `<label class="plugin-method">
      <input type="radio" name="method" value="${i}" ${i ? "" : "checked"}>
      <span>${escape(m.label || m.type)}<small>${escape(m.provider)} · ${escape(m.type)}</small></span></label>`).join("")}
    </fieldset>
    <div class="plugin-answers"></div>
    <div class="plugin-cfg-actions"><button class="primary" type="submit">${escape(t("pluginLogin"))}</button>
    <button type="button">${escape(t("extCancel"))}</button></div>
  </form>`;
  const form = dialog.querySelector("form");
  const answers = form.querySelector(".plugin-answers");
  const choice = () => choices[Number(form.elements.method.value)];
  function fields() {
    const m = choice();
    if (m.type === "import") {
      answers.innerHTML = `<p class="small muted">${escape(m.importFrom || "")}</p><label>${escape(t("pluginImport"))}<input required type="password" ${NO_AUTOFILL_ATTRS}></label>`;
      return;
    }
    const prompts = [...m.prompts];
    if (m.type === "api" && !m.keyless && !prompts.some(p => ["key", "apiKey"].includes(p.key))) {
      prompts.push({ key: "key", type: "password", message: t("providerApiKeyLabel"), placeholder: m.placeholder });
    }
    answers.innerHTML = prompts.map(p => `<label>${escape(p.message || p.key)}
      ${p.type === "select" ? `<select data-answer="${escape(p.key)}">${(p.options || []).map(o => `<option value="${escape(o.value)}">${escape(o.label)}</option>`).join("")}</select>`
        : `<input type="password" data-answer="${escape(p.key)}" ${NO_AUTOFILL_ATTRS} placeholder="${escape(p.placeholder || "")}">`}</label>`).join("") +
      (m.type === "oauth" ? `<p class="small muted">${escape(t("pluginBrowser"))}</p>` : "");
  }
  form.addEventListener("change", e => { if (e.target.name === "method") fields(); });
  fields();
  return new Promise(resolve => {
    function finish(value) {
      dialog.remove();
      resolve(value);
    }
    dialog.addEventListener("cancel", () => finish(null));
    form.querySelector('[type="button"]').onclick = () => finish(null);
    form.onsubmit = e => {
      e.preventDefault();
      const { provider, index: method, type } = choice();
      const inputs = Object.fromEntries([...answers.querySelectorAll("[data-answer]")].map(el => [el.dataset.answer, el.value]));
      finish({ provider, method, ...(type === "import" ? { import: answers.querySelector("input").value } : { inputs }) });
    };
    document.body.append(dialog);
    dialog.showModal?.();
  });
}

export function requestPluginCode({ t, escape, NO_AUTOFILL_ATTRS }) {
  const dialog = document.createElement("dialog");
  dialog.className = "plugin-auth";
  dialog.innerHTML = `<form autocomplete="off"><label>${escape(t("pluginCode"))}<input type="password" required ${NO_AUTOFILL_ATTRS}></label>
    <div class="plugin-cfg-actions"><button class="primary">${escape(t("pluginLogin"))}</button>
    <button type="button">${escape(t("extCancel"))}</button></div></form>`;
  const finish = code => {
    dialog.remove();
    globalThis.__TAURI__.event.emit("plugin-code", code);
  };
  dialog.querySelector("form").onsubmit = event => { event.preventDefault(); finish(dialog.querySelector("input").value); };
  dialog.querySelector('[type="button"]').onclick = () => finish("");
  dialog.oncancel = () => finish("");
  document.body.append(dialog);
  dialog.showModal();
  return dialog;
}
