// Providers tab, 12-preset quick-add grid (+ Custom/Relay), original Magpie import,
// single-provider partial-save editor, and connection testing for Magpie-Rust Desktop.

export const PROVIDER_PRESETS = [
  { id: "anthropic", name: "Anthropic", abbr: "A", protocol: "anthropic", url: "https://api.anthropic.com", model: "claude-sonnet-4-6", envHint: "ANTHROPIC_API_KEY" },
  { id: "openai", name: "OpenAI", abbr: "O", protocol: "openai-responses", url: "https://api.openai.com", model: "gpt-5.5", envHint: "OPENAI_API_KEY" },
  { id: "deepseek", name: "DeepSeek", abbr: "D", protocol: "openai", url: "https://api.deepseek.com", model: "deepseek-chat", envHint: "DEEPSEEK_API_KEY" },
  { id: "gemini", name: "Gemini", abbr: "G", protocol: "openai", url: "https://generativelanguage.googleapis.com/v1beta/openai", model: "gemini-2.5-pro", envHint: "GEMINI_API_KEY" },
  { id: "openrouter", name: "OpenRouter", abbr: "R", protocol: "openai", url: "https://openrouter.ai/api", model: "anthropic/claude-sonnet-4-6", envHint: "OPENROUTER_API_KEY" },
  { id: "kimi", name: "Kimi", abbr: "K", protocol: "openai", url: "https://api.moonshot.cn", model: "kimi-k2.5", envHint: "MOONSHOT_API_KEY" },
  { id: "glm", name: "GLM", abbr: "Z", protocol: "openai", url: "https://open.bigmodel.cn/api/paas/v4", model: "glm-5", envHint: "ZHIPU_API_KEY" },
  { id: "minimax", name: "MiniMax", abbr: "M", protocol: "openai", url: "https://api.minimaxi.com", model: "MiniMax-M1", envHint: "MINIMAX_API_KEY" },
  { id: "qwen", name: "Qwen", abbr: "Q", protocol: "openai", url: "https://dashscope.aliyuncs.com/compatible-mode", model: "qwen-plus", envHint: "DASHSCOPE_API_KEY" },
  { id: "siliconflow", name: "SiliconFlow", abbr: "S", protocol: "openai", url: "https://api.siliconflow.cn", model: "deepseek-ai/DeepSeek-V3", envHint: "SILICONFLOW_API_KEY" },
  { id: "volcengine", name: "Volcengine", abbr: "V", protocol: "openai", url: "https://ark.cn-beijing.volces.com/api/v3", model: "doubao-1-5-pro-32k", envHint: "ARK_API_KEY" },
  { id: "ollama", name: "Ollama", abbr: "L", protocol: "openai", url: "http://127.0.0.1:11434", model: "qwen3-coder", envHint: "", keyOptional: true },
];

export const EYE_OPEN_SVG = '<svg viewBox="0 0 16 16" width="15" height="15" aria-hidden="true"><path fill="currentColor" d="M8 3C4.36 3 1.4 5.28.5 8c.9 2.72 3.86 5 7.5 5s6.6-2.28 7.5-5C14.6 5.28 11.64 3 8 3Zm0 8.2A3.2 3.2 0 1 1 8 4.8a3.2 3.2 0 0 1 0 6.4Zm0-5A1.8 1.8 0 1 0 8 9.8 1.8 1.8 0 0 0 8 6.2Z"/></svg>';
export const EYE_OFF_SVG = '<svg viewBox="0 0 16 16" width="15" height="15" aria-hidden="true"><path fill="currentColor" d="M2.22 1.16 1.16 2.22l2.12 2.12A8.1 8.1 0 0 0 .5 8c.9 2.72 3.86 5 7.5 5 1.42 0 2.74-.35 3.88-.96l1.9 1.9 1.06-1.06L2.22 1.16ZM8 11.5c-2.67 0-4.96-1.5-5.86-3.5a6.6 6.6 0 0 1 2.21-2.55l1.16 1.16A3.2 3.2 0 0 0 9.39 10.5l1.07 1.07A6.7 6.7 0 0 1 8 11.5Zm0-7c2.67 0 4.96 1.5 5.86 3.5a6.6 6.6 0 0 1-1.55 2.04l1.07 1.07A8.1 8.1 0 0 0 15.5 8c-.9-2.72-3.86-5-7.5-5-.95 0-1.85.16-2.68.45l1.22 1.22c.46-.11.95-.17 1.46-.17Z"/></svg>';

export function normalizeBaseUrl(raw) {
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

export function presetById(id) {
  return PROVIDER_PRESETS.find((p) => p.id === id) ?? null;
}

export function providerAbbr(name) {
  const preset = presetById(String(name ?? "").toLowerCase());
  if (preset) return preset.abbr;
  const clean = String(name ?? "").replace(/[^A-Za-z0-9]/g, "");
  return (clean[0] || "P").toUpperCase();
}

export function computeProviderHealth(st, p, now, { providerCooldownUntil, oauthPresentation }) {
  if (!p || !p.enabled) return { dot: "", isWarn: false, isErr: false, cdSec: 0, r429: 0, authErr: false };
  const u = st.usage_ledger?.by_provider?.[p.name] ?? {};
  const r429 = Number(u.status_429 ?? 0) || 0;
  const succ = Number(u.success ?? 0) || 0;
  const cdUntil = providerCooldownUntil(st, p.name, now);
  const cdSec = cdUntil ? Math.max(1, Math.ceil((cdUntil - now) / 1000)) : 0;
  const recent = st.recent_requests ?? [];
  let recentAuthErr = false;
  for (let i = recent.length - 1; i >= 0; i -= 1) {
    const r = recent[i];
    if (r.provider === p.name) {
      recentAuthErr = r.status === 401 || r.status === 403;
      break;
    }
  }
  const oa = oauthPresentation(p);
  if (recentAuthErr || (oa && oa.statusMeta.dot === "err")) {
    return { dot: "err", isWarn: false, isErr: true, cdSec, r429, authErr: true };
  }
  const isPassthrough = p.auth === "passthrough";
  const configured = isPassthrough || Boolean(p.api_key_configured || p.oauth?.configured);
  if (!configured) return { dot: "err", isWarn: false, isErr: true, cdSec, r429, authErr: false, missingKey: true };
  if (cdSec > 0 || r429 >= 3 || (r429 > 0 && succ === 0)) {
    return { dot: "warn", isWarn: true, isErr: false, cdSec, r429, authErr: false };
  }
  if (oa && oa.statusMeta.dot === "warn") {
    return { dot: "warn", isWarn: true, isErr: false, cdSec, r429, authErr: false };
  }
  return { dot: "on", isWarn: false, isErr: false, cdSec: 0, r429, authErr: false };
}

export function renderProviderEditor(p, app, { t, escape, NO_AUTOFILL_ATTRS }) {
  const editable = p.auth === "api-key";
  const protocols = ["anthropic", "openai", "openai-responses"];
  const credential = p.uses_env ? "api_key_env" : "api_key";
  const draftUrl = app.editor?.draft?.base_url ?? p.base_url;
  const urlChanged = Boolean(draftUrl && normalizeBaseUrl(draftUrl) !== String(p.base_url ?? "").trim());
  const showOriginHint = editable && urlChanged;
  const originHintKey = p.fixed_origin ? "providerFixedOrigin" : "providerNewOrigin";

  return `<form class="provider-editor" data-form="provider" autocomplete="off">
    <fieldset>
      <label class="wide">${t("upstreamUrl")}<input name="base_url" ${NO_AUTOFILL_ATTRS} value="${escape(p.base_url)}" ${editable ? "" : "disabled"}></label>
      <label>${t("providerProtocol")}<select name="protocol" ${editable ? "" : "disabled"}>
        ${protocols.map((v) => `<option ${v === p.protocol ? "selected" : ""}>${v}</option>`).join("")}
      </select></label>
      <label class="toggle-inline"><input type="checkbox" name="enabled" ${NO_AUTOFILL_ATTRS} ${p.enabled ? "checked" : ""}> ${t("providerEnabled")}</label>
      <label>
        <span class="label-with-help">${t("providerPriority")}<span class="help-tip" tabindex="0" title="${escape(t("providerPriorityHelp"))}" aria-label="${escape(t("providerPriorityHelp"))}">?</span></span>
        <input type="number" name="priority" ${NO_AUTOFILL_ATTRS} min="0" max="4294967295" value="${p.priority}">
      </label>
      <label>
        <span class="label-with-help">${t("providerWeight")}<span class="help-tip" tabindex="0" title="${escape(t("providerWeightHelp"))}" aria-label="${escape(t("providerWeightHelp"))}">?</span></span>
        <input type="number" name="weight" ${NO_AUTOFILL_ATTRS} min="1" max="100" value="${p.weight}">
      </label>
      <label class="wide">${t("providerModels")}<input name="models" ${NO_AUTOFILL_ATTRS} value="${escape(p.models.join(", "))}"></label>
      ${editable ? `<label class="wide">${t(p.uses_env ? "providerEnv" : "providerKey")}
        <input type="${p.uses_env ? "text" : "password"}" name="${credential}" ${NO_AUTOFILL_ATTRS} placeholder="${t("providerKeep")}"></label>
        ${showOriginHint ? `<span class="wide muted small" data-testid="origin-hint">${t(originHintKey)}</span>` : ""}` : ""}
      <div class="wide provider-actions">
        <button type="submit" class="primary">${t("providerSaveSingle")}</button>
        <button type="button" data-action="cancel-provider">${t("providerCancel")}</button>
      </div>
    </fieldset>
    <span class="bad small" role="alert"></span>
  </form>`;
}

function renderTestResultPill(tr, { t, escape }) {
  if (!tr) return "";
  if (tr.state === "testing") {
    return `<span class="tag" data-testid="provider-test-result">${escape(t("providerTesting"))}</span>`;
  }
  if (tr.state === "ok") {
    return `<span class="tag ok" data-testid="provider-test-result">${escape(t("providerTestOk", { ms: tr.latency_ms ?? 0 }))}</span>`;
  }
  const errLabel = t(tr.error) || t("providerTestFailed");
  const statusPart = tr.status ? ` · HTTP ${tr.status}` : "";
  return `<span class="tag warn" data-testid="provider-test-result">${escape(errLabel + statusPart)}</span>`;
}

export function renderProviderRow(name, summary, meta, app, helpers, opts = {}) {
  const { t, escape } = helpers;
  const editing = app.editor?.name === name;
  const lockedByOther = Boolean(app.editor && !editing);
  const lockTitle = lockedByOther ? ` title="${escape(t("providerEditLocked", { name: app.editor.name }))}"` : "";
  const notice = app.providerNotice?.name === name ? app.providerNotice : null;
  const noticeText = notice
    ? (notice.text ?? t(notice.key, notice.vars))
    : "";
  const tr = app.providerTests?.[name] ?? null;
  const isTesting = tr?.state === "testing";
  const showTestBtn = opts.canTest !== false;
  const testModelAttr = opts.defaultModel ? ` data-test-model="${escape(opts.defaultModel)}"` : "";
  const testBtn = showTestBtn
    ? `<button type="button" class="small" data-test-provider="${escape(name)}"${testModelAttr} ${isTesting || app.editor ? "disabled" : ""}>${escape(isTesting ? t("providerTesting") : t("providerTestBtn"))}</button>`
    : "";
  const testPill = renderTestResultPill(tr, helpers);

  return `<div class="provider" data-testid="provider" data-provider-name="${escape(name)}">
    <div class="provider-top">${summary}${testPill}${testBtn}
      <button type="button" class="small" data-edit-provider="${escape(name)}" ${app.editor ? "disabled" : ""}${lockTitle} aria-expanded="${editing}">${t("providerEdit")}</button>
    </div>
    ${meta}
    ${editing && app.editor.data ? renderProviderEditor(app.editor.data, app, helpers) : ""}
    ${notice ? `<span role="status" class="small ${notice.error ? "bad" : "ok"}" data-testid="provider-save-toast">${escape(noticeText)}</span>` : ""}
  </div>`;
}

export function renderPoolCard(app, st, helpers) {
  const { t, escape, clock, countdown, num, cost, servers, cooldownBadges, providerCooldownUntil, oauthPresentation, NO_AUTOFILL_ATTRS } = helpers;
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
    const health = computeProviderHealth(st, p, now, { providerCooldownUntil, oauthPresentation });
    const cdUntil = p.enabled ? providerCooldownUntil(st, p.name, now) : null;
    const cdSec = cdUntil ? Math.max(1, Math.ceil((cdUntil - now) / 1000)) : 0;
    const live = Boolean(p.enabled && (hasCurrentProv ? st.current_provider === p.name : fallbackName === p.name));
    const isPassthrough = p.auth === "passthrough";
    const isOAuth = p.auth === "oauth";
    const configured = isPassthrough || Boolean(p.api_key_configured || p.oauth?.configured);
    const oa = oauthPresentation(p);
    const oauthBadge = oa
      ? `<span class="tag">${escape(oa.provider ? `OAuth · ${oa.provider}` : "OAuth")}</span>${oa.plan ? `<span class="tag">${escape(oa.plan)}</span>` : ""}<span class="tag ${oa.statusMeta.cls}" data-testid="oauth-status">${escape(oa.statusMeta.label)}</span>${oa.healthBadge}`
      : "";
    const cdBadge = cdUntil
      ? `<span class="tag amber prov-cd" data-testid="provider-cooldown">${t("cooldown")} · <time data-until="${cdUntil}">${countdown(cdSec)}</time></span>`
      : "";
    // No duplicate "API key" + "Key configured" chips — show high-contrast red "Missing key" ONLY when missing.
    const state = !p.enabled
      ? `<span class="tag off">${t("providerOff")}</span>`
      : !configured
        ? `<span class="tag warn" data-testid="provider-missing-key">${t("keyMissing")}</span>`
        : `${cdBadge}${live ? `<span class="tag live" data-testid="provider-current">${t("current")}</span>` : ""}`;
    const modelCount = Array.isArray(p.models) ? p.models.length : 0;
    const firstModel = modelCount > 0 ? p.models[0] : (presetById(p.name)?.model ?? "");
    const modelChip = modelCount > 0 ? `<span class="muted small">${escape(t("providerModelCount", { n: modelCount }))}</span>` : "";
    const totTok = u.total_tokens ?? ((u.input_tokens ?? 0) + (u.output_tokens ?? 0));
    const tokMeta = totTok > 0
      ? `<span>${escape(t("tokensTotal", { n: num(totTok) }))} · ${escape(cost(u))}</span>`
      : "";
    const metaLine = oa
      ? `<div class="provider-meta" data-testid="oauth-meta"><span>${oa.metaParts.join(" · ")}</span>${tokMeta}${oa.cmdHint}</div>`
      : tokMeta
        ? `<div class="provider-meta">${tokMeta}</div>`
        : "";
    const canTest = Boolean(p.enabled && !isOAuth && !isPassthrough);
    return renderProviderRow(
      p.name,
      `<span class="dot ${health.dot}"></span>
       <span class="preset-badge preset-badge-sm" aria-hidden="true">${escape(providerAbbr(p.name))}</span>
       <strong class="mono">${escape(p.name)}</strong><span class="muted mono small">${escape(p.protocol)}</span>${modelChip}${oauthBadge}${state}
       <span class="muted mono small push">${escape(num(u.requests ?? 0))} ${t("attempts")}${u.status_429 || u.status_503 ? ` · <b class="${(u.status_429 ?? 0) >= 3 ? "bad" : "amber"}">${escape(u.status_429 ?? 0)}×429 ${escape(u.status_503 ?? 0)}×503</b>` : ""}</span>`,
      metaLine,
      app,
      helpers,
      { canTest, defaultModel: firstModel },
    );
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
      const h = computeProviderHealth(st, prov, now, { providerCooldownUntil, oauthPresentation });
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

export function renderAddProviderCard(app, { t, escape, NO_AUTOFILL_ATTRS }) {
  const selectedId = app.addPreset || "anthropic";
  const preset = presetById(selectedId);
  const isCustom = !preset;
  const draft = app.addDraft ?? {};
  const nameVal = draft.name ?? (preset ? preset.id : "");
  const urlVal = draft.base_url ?? (preset ? preset.url : "");
  const protoVal = draft.protocol ?? (preset ? preset.protocol : "openai");
  const modelsVal = draft.models ?? (preset ? preset.model : "");
  const useEnv = Boolean(app.addUseEnv);
  const showKey = Boolean(app.addShowKey);
  const keyRequired = !preset?.keyOptional;
  const applyClaude = Boolean(app.addApplyAgents?.claude);
  const applyCodex = Boolean(app.addApplyAgents?.codex);
  const normalizedPreview = urlVal ? normalizeBaseUrl(urlVal) : "";

  return `<section class="card add-provider-card" data-testid="add-provider-card">
    <div class="card-head">
      <h2>${escape(t("providerAddTitle"))}</h2>
      <button type="button" class="ghost small-btn" data-action="close-add-provider">${escape(t("extCancel"))}</button>
    </div>
    <div class="preset-grid" role="group" aria-label="${escape(t("wizardPresets"))}">
      ${PROVIDER_PRESETS.map((p) => `<button type="button" class="preset-chip ${selectedId === p.id ? "on" : ""}" data-add-preset="${p.id}">
        <span class="preset-badge">${escape(p.abbr)}</span><span>${escape(p.name)}</span>
      </button>`).join("")}
      <button type="button" class="preset-chip ${isCustom ? "on" : ""}" data-add-preset="custom">
        <span class="preset-badge">+</span><span>${escape(t("providerPresetCustomRelay"))}</span>
      </button>
    </div>
    <form class="add-provider-form" data-form="provider-create" autocomplete="off">
      ${preset ? `<div class="preset-autofill small muted mono" data-testid="preset-autofill">${escape(protoVal)} · ${escape(normalizedPreview || preset.url)}</div>` : ""}
      <div class="grid-form">
        <label>${escape(t("providerNameLabel"))}
          <input name="name" required ${NO_AUTOFILL_ATTRS} value="${escape(nameVal)}" placeholder="${isCustom ? "my-relay" : "deepseek"}">
        </label>
        <label>${escape(useEnv ? t("providerEnv") : t("providerApiKeyLabel"))}
          ${useEnv
            ? `<input type="text" name="api_key_env" ${keyRequired ? "required" : ""} ${NO_AUTOFILL_ATTRS} value="${escape(draft.api_key_env ?? "")}" placeholder="${escape(preset?.envHint || "API_KEY_ENV")}">`
            : `<div class="input-eye-wrap">
                <input type="${showKey ? "text" : "password"}" name="api_key" ${keyRequired ? "required" : ""} ${NO_AUTOFILL_ATTRS} value="${escape(draft.api_key ?? "")}" placeholder="${escape(preset?.keyOptional ? t("optional") : "sk-...")}">
                <button type="button" class="eye-btn" data-action="toggle-add-key" aria-label="${escape(t(showKey ? "hideApiKey" : "showApiKey"))}" aria-pressed="${showKey}">${showKey ? EYE_OFF_SVG : EYE_OPEN_SVG}</button>
              </div>`}
        </label>
      </div>
      <div class="grid-form">
        <label>${escape(t("upstreamUrl"))}
          <input type="url" name="base_url" required ${NO_AUTOFILL_ATTRS} value="${escape(urlVal)}" placeholder="https://relay.example.com">
          <span class="muted small">${escape(t("baseUrlAutoStripHint"))}</span>
        </label>
        <label>${escape(t("providerProtocol"))}<select name="protocol">
          ${["anthropic", "openai", "openai-responses"].map((v) => `<option value="${v}" ${v === protoVal ? "selected" : ""}>${v}</option>`).join("")}
        </select></label>
      </div>
      <div class="grid-form">
        <label>${escape(t("providerModels"))}<input name="models" ${NO_AUTOFILL_ATTRS} value="${escape(modelsVal)}" placeholder="model-id"></label>
        <label class="toggle-inline"><input type="checkbox" data-action="toggle-add-env" ${NO_AUTOFILL_ATTRS} ${useEnv ? "checked" : ""}> ${escape(t("providerUseEnvToggle"))}</label>
      </div>
      <div class="wizard-apply-row" data-testid="add-apply-agents">
        <span class="small muted">${escape(t("providerApplyAfterSave"))}</span>
        <label class="apply-check"><input type="checkbox" name="apply_claude" data-add-agent="claude" ${NO_AUTOFILL_ATTRS} ${applyClaude ? "checked" : ""}> <span>Claude Code</span></label>
        <label class="apply-check"><input type="checkbox" name="apply_codex" data-add-agent="codex" ${NO_AUTOFILL_ATTRS} ${applyCodex ? "checked" : ""}> <span>Codex</span></label>
      </div>
      ${app.addError ? `<div class="bad small" role="alert" data-testid="add-provider-error">${escape(t(app.addError) || app.addError)}</div>` : ""}
      <div class="provider-actions">
        <button type="submit" class="primary" ${app.addSaving ? "disabled" : ""}>${escape(app.addSaving ? t("providerCreating") : t("providerCreateBtn"))}</button>
        <button type="button" data-action="close-add-provider" ${app.addSaving ? "disabled" : ""}>${escape(t("providerCancel"))}</button>
      </div>
    </form>
  </section>`;
}

export function renderImportMagpieCard(app, { t, escape }) {
  if (!app.importOpen) return "";
  const preview = app.importPreview;
  let body = "";
  if (app.importLoading) {
    body = `<p class="muted">${escape(t("unknown"))}</p>`;
  } else if (app.importError) {
    body = `<div class="ext-banner err" role="alert" data-testid="import-error">${escape(t(app.importError) || app.importError)}</div>`;
  } else if (preview) {
    const list = Array.isArray(preview.providers) ? preview.providers : [];
    const warnings = Array.isArray(preview.warnings) ? preview.warnings : [];
    const rows = list.length
      ? `<div class="ext-list">${list.map((p) => `<div class="ext-row"><div class="ext-row-top">
          <strong class="mono">${escape(p.name)}</strong>
          <span class="tag">${escape(p.protocol)}</span>
          <span class="tag ${p.action === "skipped" ? "amber" : "ok"}">${escape(p.action)}</span>
          <span class="mono small muted">${escape(p.base_url)}</span>
        </div></div>`).join("")}</div>`
      : `<p class="muted small">${escape(t("importNoneFound"))}</p>`;
    const warnHtml = warnings.length
      ? `<ul class="plugin-limitations">${warnings.map((w) => `<li>${escape(w)}</li>`).join("")}</ul>`
      : "";
    body = `${rows}${warnHtml}
      <div class="provider-actions" style="margin-top:.7rem">
        ${list.length && preview.dry_run ? `<button type="button" class="primary" data-action="import-magpie-apply" ${app.importApplying ? "disabled" : ""}>${escape(t("importConfirmBtn"))}</button>` : ""}
        <button type="button" data-action="close-import-magpie">${escape(t("extCancel"))}</button>
      </div>`;
  }
  return `<section class="card" data-testid="import-magpie-card">
    <div class="card-head">
      <h2>${escape(t("wizardImportMagpie"))}</h2>
      <span class="hint">${escape(t("importDryRunHint"))}</span>
    </div>
    ${body}
  </section>`;
}

export function renderProvidersTab(app, helpers) {
  const { t, escape, offlinePool } = helpers;
  const st = app.status;
  return `
    <section class="card" data-testid="providers-header">
      <div class="card-head">
        <h2>${escape(t("tabProviders"))}</h2>
        <div class="ext-head-actions">
          <button type="button" data-action="import-magpie-preview" ${app.importLoading ? "disabled" : ""}>${escape(t("wizardImportMagpie"))}</button>
          <button type="button" class="${app.addProviderOpen ? "" : "primary"}" data-action="toggle-add-provider" aria-expanded="${Boolean(app.addProviderOpen)}">${escape(t("providerAddCta"))}</button>
        </div>
      </div>
      <p class="muted small" style="margin:0">${escape(t("providersTabIntro"))}</p>
    </section>
    ${app.addProviderOpen ? renderAddProviderCard(app, helpers) : ""}
    ${renderImportMagpieCard(app, helpers)}
    ${st ? renderPoolCard(app, st, helpers) : offlinePool()}`;
}
