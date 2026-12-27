import { createConnection } from "node:net"
import { once } from "node:events"

export async function provider(hooks, request) {
  const id = request.provider
  const config = { provider: {} }
  for (const hook of hooks) {
    if (typeof hook?.config === "function") await hook.config(config)
  }
  const declaration = config.provider[id]
  const modelHooks = hooks.filter(h => h?.provider?.id === id)
  if (!declaration && !modelHooks.length) throw Error("unknown provider")
  const auth = request.key ? { type: "api", key: request.key } : undefined
  const signal = AbortSignal.timeout(request.timeout * 1000)
  const info = { name: id, options: {}, models: {}, ...declaration, id, source: "config" }
  for (const hook of modelHooks) {
    if (typeof hook.provider.models === "function") {
      info.models = await hook.provider.models(info, { auth, signal })
    }
  }
  if (!info.models || Array.isArray(info.models) || typeof info.models !== "object") throw Error("invalid models")
  const supported = model => {
    const npm = model.provider?.npm ?? model.api?.npm ?? info.npm
    return !npm || ["@ai-sdk/openai-compatible", "@ai-sdk/openai"].includes(npm)
  }
  if (!request.chat) {
    const ids = Object.keys(info.models)
    const models = ids.filter(id => supported(info.models[id]))
    return { models, unsupported: ids.length - models.length }
  }
  const chat = request.chat
  if (!Object.hasOwn(info.models, chat.model)) throw Error("model unavailable")
  const model = info.models[chat.model]
  if (!supported(model)) throw Error("unsupported API")
  const loader = hooks.findLast(h => h?.auth?.provider === id)?.auth
  const loaded = auth && typeof loader?.loader === "function"
    ? await loader.loader(async () => ({ ...auth }), info)
    : {}
  const options = { ...info.options, ...loaded }
  const base = options.baseURL ?? model.provider?.api ?? model.api?.url ?? info.api
  const url = new URL(base)
  if (!["http:", "https:"].includes(url.protocol) || url.username || url.password || url.search || url.hash) {
    throw Error("invalid base")
  }
  url.pathname = url.pathname.replace(/\/+$/, "") + "/chat/completions"
  const headers = new Headers(options.headers)
  headers.set("content-type", "application/json")
  const apiKey = options.apiKey ?? auth?.key
  if (apiKey && !headers.has("authorization")) headers.set("authorization", "Bearer " + apiKey)
  const response = await (options.fetch ?? fetch)(url.href, {
    method: "POST", headers, body: JSON.stringify({ ...chat, model: model.id ?? chat.model }),
    redirect: "error", signal,
  })
  const type = response.headers.get("content-type")?.split(";")[0].trim().toLowerCase()
  const socket = createConnection({ host: "127.0.0.1", port: request.port })
  await once(socket, "connect")
  const write = data => new Promise((resolve, reject) => {
    socket.write(data, error => error ? reject(error) : resolve())
  })
  await write(request.token + "\n" + JSON.stringify({ status: response.status, type }) + "\n")
  if (response.ok && response.body) {
    for await (const chunk of response.body) await write(chunk)
  }
  socket.end()
}
