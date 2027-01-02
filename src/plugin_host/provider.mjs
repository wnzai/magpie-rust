import { pathToFileURL } from "node:url"

function magpieApi(providers = {}, account = () => "default") {
  function values(id) {
    return typeof id === "string" && Object.hasOwn(providers, id) ? providers[id] : {}
  }
  function readonly(value) {
    if (value && typeof value === "object") {
      for (const child of Object.values(value)) readonly(child)
      Object.freeze(value)
    }
    return value
  }
  return {
    // Only proxy variables explicitly granted to this worker are visible.
    proxy: process.env.HTTPS_PROXY || process.env.https_proxy || process.env.HTTP_PROXY || process.env.http_proxy || process.env.ALL_PROXY || process.env.all_proxy || "",
    option(id, key) {
      const row = values(id)
      return typeof key === "string" && Object.hasOwn(row, key) ? structuredClone(row[key]) : undefined
    },
    options(id) { return readonly(structuredClone(values(id))) },
    account,
    load() {}, tag() {}, usage() {}, cardActions: false,
  }
}

// The host chooses the slot. A plugin cannot redirect a write by changing
// path.id or by returning another provider's account.
export function authClient(current) {
  return { auth: { async set({ path, body }) {
    const request = current()
    if (!request || path?.id !== request.provider || (!request.session && request.login === undefined) ||
        !((body?.type === "oauth" && typeof body.access === "string" && body.access) ||
          (body?.type === "api" && typeof body.key === "string" && body.key))) throw Error("invalid auth update")
    const saved = structuredClone(body)
    if (saved.type === "oauth") saved.refresh ??= request.session?.auth.refresh ?? ""
    if (request.session) request.session.auth = saved
    request.updatedAuth = saved
  } } }
}

export async function load(entry, directory, options, client, providers, account) {
  const mod = await import(pathToFileURL(entry).href)
  const d = mod.default
  const exports = d && typeof d === "object" && !Array.isArray(d) && ("server" in d || "id" in d || "tui" in d) ? [d] : Object.values(mod)
  const factories = new Set(exports.map(value => typeof value === "function" ? value : value?.server))
  const hooks = []
  for (const init of factories) {
    if (typeof init === "function") {
      const input = { client, magpie: magpieApi(providers, account), directory, worktree: directory, project: { id: "magpie-rust", worktree: directory }, $: Bun.$ }
      hooks.push(await (options === undefined ? init(input) : init(input, structuredClone(options))))
    }
  }
  return hooks
}

const WORKBUDDY_PROVIDERS = new Set(["workbuddy", "workbuddy-ai"])
const QUEUE_LIMIT = 8192

async function readError(response) {
  if (!response.body || response.body.locked) return null
  const reader = response.body.getReader()
  // A slow error body must not stall delivery of the status.
  let expired = false
  const timer = setTimeout(() => {
    expired = true
    void reader.cancel().catch(() => {})
  }, 500)
  const chunks = []
  let size = 0
  try {
    for (;;) {
      const part = await reader.read()
      if (part.done) break
      size += part.value.byteLength
      if (size > 16384) {
        void reader.cancel().catch(() => {})
        return null
      }
      chunks.push(part.value)
    }
  } catch {
    return null
  } finally {
    clearTimeout(timer)
  }
  if (expired) return null
  try {
    return new TextDecoder("utf-8", { fatal: true }).decode(Buffer.concat(chunks))
  } catch {
    return null
  }
}

// Extract one diagnostic string here, where the loader credentials and actual
// outgoing headers are available. Never send arbitrary error objects over IPC.
async function errorDetails(response, provider, headers, secrets) {
  const raw = await readError(response)
  if (!raw) return {}
  let text
  try {
    const value = JSON.parse(raw)
    text = value?.error?.message ?? value?.message ?? value?.msg ?? value?.error ?? value
    if (typeof text !== "string") return {}
    if (response.status === 429 && WORKBUDDY_PROVIDERS.has(provider) &&
        Buffer.byteLength(raw) <= QUEUE_LIMIT && /^(?:WorkBuddy[^:]{0,12}: )?queue\.waiting\.title$/.test(text.trim())) {
      return { queueWaiting: true }
    }
  } catch {
    if (/^\s*[<{\[]/.test(raw) || response.headers.get("content-type")?.includes("json")) return {}
    text = raw
  }
  if (text.includes("queue.waiting.title")) return {}
  for (const [name, value] of headers) {
    if (/auth|cookie|key|token|secret/i.test(name)) {
      // Ignore short cookie names, never short values or the complete header.
      const parts = name.toLowerCase() === "cookie"
        ? value.replace(/(^|;)\s*[^\s;=]{1,3}\s*=/g, "$1")
        : value
      secrets.push(value, ...parts.split(/[\s;=]+/).filter(v => v && !/^(bearer|basic)$/i.test(v)))
    }
  }
  for (const secret of new Set(secrets)) {
    if (typeof secret === "string" && secret && text.includes(secret)) {
      text = text.slice(0, text.indexOf(secret)) + "[REDACTED]"
    }
  }
  return { message: text.replace(/[\x00-\x1f\x7f]/g, " ").trim() }
}

const forbidden = new Set([
  "host", "content-length", "transfer-encoding", "connection", "upgrade", "proxy-connection",
  "proxy-authenticate", "proxy-authorization", "te", "trailer", "expect", "keep-alive",
])

function merge(headers, source) {
  const entries = source instanceof Headers || Array.isArray(source) ? source : Object.entries(source ?? {})
  for (const [name, raw] of entries) {
    if (typeof name !== "string" || !/^[!#$%&'*+.^_`|~0-9A-Za-z-]+$/.test(name) || forbidden.has(name.toLowerCase())) continue
    if (typeof raw !== "string") continue
    const value = raw
    if (/[^\t\x20-\x7e\x80-\xff]/.test(value)) continue
    headers.set(name, value)
  }
}

function decode(text) {
  try { return decodeURIComponent(text ?? "") } catch { return "" }
}

async function chatHeaders(hooks, headers, caller, model, info, options) {
  const sessionID = caller["x-magpie-session-id"] ?? ""
  const agent = decode(caller["x-magpie-caller-agent"])
  for (const hook of hooks) {
    try {
      if (typeof hook?.["chat.headers"] !== "function") continue
      const output = { headers: {} }
      const result = await hook["chat.headers"]({
        sessionID, agent: "build", model,
        caller: {
          agent, name: decode(caller["x-magpie-caller-name"]) || agent,
          via: (caller["x-magpie-caller-via"] ?? "").split(",").map(decode).filter(Boolean),
        },
        provider: { source: "custom", info, options },
        message: { id: "", sessionID, role: "user", time: { created: Date.now() }, agent: "build",
          model: { providerID: info.id, modelID: model.id } },
      }, output)
      // Commit only after the whole hook succeeds, including reading its result.
      const next = new Headers(headers)
      merge(next, output.headers)
      if (result && typeof result === "object") merge(next, result.headers ?? result)
      headers = next
    } catch {
      // Optional hooks can throw credentials or partial headers. Discard both.
    }
  }
  return headers
}

function needsLogin(error) {
  return error?.loginRequired === true || error?.signIn === "expired" || error?.status === 401 ||
    /missing (?:credentials|api key)|not logged in|sign[- ]?in required|login required|unauthorized/i.test(error?.message ?? "")
}

export async function provider(hooks, request, signal) {
  const id = request.provider
  const loader = hooks.findLast(h => h?.auth?.provider === id)?.auth
  if (request.session && !loader) throw Error("missing provider auth")
  if (request.refreshPolicy) {
    if (typeof loader?.refresh !== "function") return {}
    const lead = loader.refreshLead
    return { lead: Number.isFinite(lead) ? Math.trunc(Math.max(0, Math.min(lead, 86400000))) : 60000 }
  }
  // Only Rust's locked rotation RPC may spend a refresh token.
  if (request.refreshOnly) {
    const saved = request.session.auth
    if (typeof loader?.refresh !== "function") return { loginRequired: true }
    try {
      const fields = await loader.refresh(structuredClone(saved), id)
      if (fields?.signIn === "expired") return { loginRequired: true }
      if (!fields || typeof fields.access !== "string" || !fields.access ||
          (fields.expires > 0 && fields.expires <= Date.now())) throw Error()
      return { updatedAuth: { ...saved, ...fields, expires: fields.expires ?? 0, type: "oauth" } }
    } catch (error) {
      if (error?.signIn === "expired") return { loginRequired: true }
      throw Error("refresh unavailable")
    }
  }
  const config = { provider: {} }
  for (const hook of hooks) {
    if (typeof hook?.config === "function") await hook.config(config)
  }
  if (request.discover) {
    const ids = [...Object.keys(config.provider), ...hooks.map(h => h?.provider?.id)]
    return { providers: [...new Set(ids.filter(id => typeof id === "string"))] }
  }
  const declaration = config.provider[id]
  const modelHooks = hooks.filter(h => h?.provider?.id === id)
  if (!declaration && !modelHooks.length) throw Error("unknown provider")
  const auth = request.session?.auth ?? (request.key ? { type: "api", key: request.key } : undefined)
  const info = { name: id, options: {}, models: {}, ...declaration, id, source: "config" }
  // A standalone host may deliberately serve an anonymous loopback API.
  // Direct routes require a session unless the plugin supplies public access.
  if (request.direct && loader && !info.options?.apiKey && !info.options?.fetch &&
      (!auth || (auth.type === "api" && !auth.key) || (auth.type === "oauth" && !auth.access))) {
    return { loginRequired: true }
  }
  for (const hook of modelHooks) {
    if (typeof hook.provider.models === "function") {
      try {
        info.models = await hook.provider.models(info, { auth, signal })
      } catch (error) {
        if (needsLogin(error)) return { loginRequired: true }
        throw Error("provider models failed")
      }
    }
  }
  if (!info.models || Array.isArray(info.models) || typeof info.models !== "object") throw Error("invalid models")
  // npm identifies an implementation dependency, not necessarily the wire
  // protocol. Plugins may explicitly mark an OpenAI SDK model as Chat.
  const protocolOf = model => {
    const npm = model?.provider?.npm ?? model?.api?.npm ?? info.npm
    const protocol = model?.protocol ?? model?.api?.protocol ?? model?.provider?.protocol
      ?? declaration?.protocol
      ?? (npm === "@ai-sdk/anthropic" ? "messages" : undefined)
      ?? (npm === "@ai-sdk/openai" ? "responses" : "chat")
    if (protocol === "openai-chat") return "chat"
    if (protocol === "openai-responses") return "responses"
    if (protocol === "anthropic-messages") return "messages"
    return protocol === "messages" || protocol === "responses" || protocol === "chat" ? protocol : undefined
  }
  const supported = model => {
    const npm = model.provider?.npm ?? model.api?.npm ?? info.npm
    return (!npm || ["@ai-sdk/anthropic", "@ai-sdk/openai-compatible", "@ai-sdk/openai"].includes(npm))
      && protocolOf(model) !== undefined
  }
  if (!request.chat && !request.responses && !request.messages) {
    const ids = Object.keys(info.models)
    const models = ids.filter(id => supported(info.models[id]))
    // Send only capability hints to Rust, never the provider's full model or options.
    return { models: models.map(id => {
      const m = info.models[id]
      return {
        id, protocol: protocolOf(m),
        context_window: m.limit?.context ?? m.context_window,
        max_output_tokens: m.limit?.output ?? m.max_output_tokens,
        modalities: { input: m.modalities?.input },
        tool_call: m.tool_call ?? m.capabilities?.toolcall ?? m.capabilities?.tool_call,
        reasoning: m.reasoning ?? m.capabilities?.reasoning,
        reasoning_levels: m.reasoning_levels ?? m.efforts ?? m.supported_reasoning_levels
          ?? Object.values(m.variants ?? {}).map(v => v?.reasoningEffort).filter(v => typeof v === "string"),
      }
    }), updatedAuth: request.updatedAuth, unsupported: ids.length - models.length }
  }
  const kind = ["chat", "responses", "messages"].find(protocol => request[protocol])
  const body = request[kind]
  if (!Object.hasOwn(info.models, body.model)) throw Error("model unavailable")
  const model = info.models[body.model]
  if (!supported(model) || protocolOf(model) !== kind) throw Error("unsupported API")
  let loaded = {}
  if (auth && typeof loader?.loader === "function") {
    try {
      loaded = await loader.loader(async () => structuredClone(request.session?.auth ?? auth), info)
      if (needsLogin(loaded) || (loaded?.apiKey === "" && !loaded.fetch)) {
        return { loginRequired: true }
      }
    } catch (error) {
      if (needsLogin(error)) return { loginRequired: true }
      throw Error("provider loader failed")
    }
  }
  const options = { ...info.options, ...loaded }
  // OpenCode loaders can explicitly defer to each model's endpoint.
  const base = options.baseURL === "" || options.baseURL == null
    ? model.provider?.api ?? model.api?.url ?? info.api
    : options.baseURL
  const url = new URL(base)
  if (!["http:", "https:"].includes(url.protocol) || url.username || url.password || url.search || url.hash) {
    throw Error("invalid base")
  }
  // Custom fetch implementations often use a placeholder as their dispatch key.
  const placeholder = /\.invalid\.?$/i.test(url.hostname)
  if (placeholder && !options.fetch) return { loginRequired: true }
  const path = url.pathname.replace(/\/+$/, "")
  const endpoint = kind === "chat" ? "/chat/completions" : "/" + kind
  if (path.endsWith("/messages") || path.endsWith("/responses") || path.endsWith("/chat/completions")) {
    if (!path.endsWith(endpoint)) throw Error("invalid base")
  } else {
    url.pathname = path + endpoint
  }
  const headers = new Headers()
  headers.set("content-type", "application/json")
  const apiKey = options.apiKey ?? auth?.key
  if (kind === "messages") headers.set("anthropic-version", "2023-06-01")
  if (apiKey && !(kind === "messages" && new Headers(options.headers).has("authorization"))) {
    if (kind === "messages") headers.set("x-api-key", apiKey)
    else headers.set("authorization", "Bearer " + apiKey)
  }
  merge(headers, options.headers)
  const caller = { ...request.headers }
  for (const key of ["x-magpie-session-id", "x-magpie-caller-agent", "x-magpie-caller-name", "x-magpie-caller-via"]) delete caller[key]
  merge(headers, caller)
  const send = options.fetch ?? fetch
  const finalHeaders = await chatHeaders(hooks, headers, request.headers ?? {},
    { id: body.model, providerID: id, ...model }, info, options)
  let response
  try {
    response = await send(url.href, {
      method: "POST", headers: finalHeaders, body: JSON.stringify({ ...body, model: model.id ?? body.model }),
      redirect: "error", signal,
    })
  } catch (error) {
    if ((placeholder && !auth) || (loader && needsLogin(error))) return { loginRequired: true }
    throw Error("provider fetch failed")
  }
  const type = response.headers.get("content-type")?.split(";")[0].trim().toLowerCase()
  const head = { status: response.status, type, updatedAuth: request.updatedAuth }
  if (response.status >= 400 && response.status !== 401) {
    const retryAfter = response.headers.get("retry-after")
    if (retryAfter && retryAfter.length <= 64 && (/^\d+$/.test(retryAfter) ||
        new Date(retryAfter).toUTCString() === retryAfter && retryAfter.endsWith(" GMT"))) {
      head.retryAfter = retryAfter
    }
    Object.assign(head, await errorDetails(response, id, finalHeaders,
      [apiKey, request.key, auth?.key, auth?.access, auth?.refresh, request.updatedAuth?.key, request.updatedAuth?.access, request.updatedAuth?.refresh]))
  }
  return { head, response }
}
