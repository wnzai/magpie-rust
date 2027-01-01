import { pathToFileURL } from "node:url"

export async function load(entry, directory, options, client) {
  const mod = await import(pathToFileURL(entry).href)
  const d = mod.default
  const exports = d && typeof d === "object" && !Array.isArray(d) && ("server" in d || "id" in d || "tui" in d) ? [d] : Object.values(mod)
  const factories = new Set(exports.map(value => typeof value === "function" ? value : value?.server))
  const hooks = []
  for (const init of factories) {
    if (typeof init === "function") {
      const input = { ...(client ? { client } : {}), directory, worktree: directory, project: { id: "magpie-rust", worktree: directory }, $: Bun.$ }
      hooks.push(await (options === undefined ? init(input) : init(input, structuredClone(options))))
    }
  }
  return hooks
}

const WORKBUDDY_PROVIDERS = new Set(["workbuddy", "workbuddy-ai"])
const QUEUE_LIMIT = 8192

async function workbuddyQueueSignal(response, provider) {
  if (response.status !== 429 || !WORKBUDDY_PROVIDERS.has(provider) || !response.body) return false
  const reader = response.body.getReader()
  // A slow error body must not stall a request that already returned 429.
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
      if (size > QUEUE_LIMIT) {
        void reader.cancel().catch(() => {})
        return false
      }
      chunks.push(part.value)
    }
  } catch {
    return false
  } finally {
    clearTimeout(timer)
  }
  if (expired) return false
  let value
  try {
    value = JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(Buffer.concat(chunks)))
  } catch {
    return false
  }
  const text = typeof value?.msg === "string" ? value.msg
    : typeof value?.error?.message === "string" ? value.error.message : typeof value?.message === "string" ? value.message : ""
  return /^(?:WorkBuddy[^:]{0,12}: )?queue\.waiting\.title$/.test(text.trim())
}

export async function provider(hooks, request, signal) {
  const id = request.provider
  const config = { provider: {} }
  for (const hook of hooks) {
    if (typeof hook?.config === "function") await hook.config(config)
  }
  const declaration = config.provider[id]
  const modelHooks = hooks.filter(h => h?.provider?.id === id)
  if (!declaration && !modelHooks.length) throw Error("unknown provider")
  const loader = hooks.findLast(h => h?.auth?.provider === id)?.auth
  if (request.session && !loader) throw Error("missing provider auth")
  const saved = request.session?.auth
  const lead = Number.isFinite(loader?.refreshLead) ? Math.max(0, Math.min(loader.refreshLead, 86400000)) : 60000
  if (saved?.expires > 0 && saved.expires <= Date.now() + lead && typeof loader.refresh === "function") {
    try {
      const fields = await loader.refresh(structuredClone(saved), id)
      if (!fields && saved.expires <= Date.now()) return { loginRequired: true }
      if (fields) {
        if (typeof fields.access !== "string" || (fields.expires > 0 && fields.expires <= Date.now())) {
          return { loginRequired: true }
        }
        request.session.auth = { ...saved, ...fields, type: "oauth" }
        request.updatedAuth = request.session.auth
      }
    } catch {
      return { loginRequired: true }
    }
  }
  const auth = request.session?.auth ?? (request.key ? { type: "api", key: request.key } : undefined)
  const info = { name: id, options: {}, models: {}, ...declaration, id, source: "config" }
  for (const hook of modelHooks) {
    if (typeof hook.provider.models === "function") {
      info.models = await hook.provider.models(info, { auth, signal })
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
  const loaded = auth && typeof loader?.loader === "function"
    ? await loader.loader(async () => structuredClone(request.session?.auth ?? auth), info)
    : {}
  const options = { ...info.options, ...loaded }
  // OpenCode loaders can explicitly defer to each model's endpoint.
  const base = options.baseURL === "" || options.baseURL == null
    ? model.provider?.api ?? model.api?.url ?? info.api
    : options.baseURL
  const url = new URL(base)
  if (!["http:", "https:"].includes(url.protocol) || url.username || url.password || url.search || url.hash) {
    throw Error("invalid base")
  }
  const path = url.pathname.replace(/\/+$/, "")
  const endpoint = kind === "chat" ? "/chat/completions" : "/" + kind
  if (path.endsWith("/messages") || path.endsWith("/responses") || path.endsWith("/chat/completions")) {
    if (!path.endsWith(endpoint)) throw Error("invalid base")
  } else {
    url.pathname = path + endpoint
  }
  const headers = new Headers(options.headers)
  headers.set("content-type", "application/json")
  const apiKey = options.apiKey ?? auth?.key
  if (kind === "messages" && !headers.has("anthropic-version")) headers.set("anthropic-version", "2023-06-01")
  if (apiKey && !headers.has("authorization") && (kind !== "messages" || !headers.has("x-api-key"))) {
    if (kind === "messages") headers.set("x-api-key", apiKey)
    else headers.set("authorization", "Bearer " + apiKey)
  }
  const response = await (options.fetch ?? fetch)(url.href, {
    method: "POST", headers, body: JSON.stringify({ ...body, model: model.id ?? body.model }),
    redirect: "error", signal,
  })
  const type = response.headers.get("content-type")?.split(";")[0].trim().toLowerCase()
  const queueWaiting = await workbuddyQueueSignal(response, id)
  return { head: { status: response.status, type, queueWaiting, updatedAuth: request.updatedAuth }, response }
}
