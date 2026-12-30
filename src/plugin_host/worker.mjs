import { readFileSync, writeFileSync } from "node:fs"
import { pathToFileURL } from "node:url"
import { provider } from "./provider.mjs"
import { createConnection } from "node:net"
import { once } from "node:events"
import { createInterface } from "node:readline"

const record = value => value !== null && typeof value === "object" && !Array.isArray(value)
const definition = z => z?._zod?.def ?? z?._def
const kind = z => z?._zod?.def?.type ?? z?._def?.typeName?.replace(/^Zod/, "").toLowerCase()

function shape(fields, depth) {
  const properties = Object.create(null)
  const required = []
  for (const [key, z] of Object.entries(fields)) {
    properties[key] = schema(z, depth + 1)
    if (z?._zod?.optin !== "optional" && !["optional", "default", "prefault", "catch"].includes(kind(z))) {
      required.push(key)
    }
  }
  return { type: "object", properties, ...(required.length ? { required } : {}) }
}

// Map the public argument shape and use the plugin's own parser for refinements.
function schema(z, depth = 0) {
  if (depth > 16 || !definition(z)) throw Error("unsupported schema")
  const d = definition(z)
  const inner = value => schema(value, depth + 1)
  let result
  switch (kind(z)) {
    case "string": case "boolean": case "null": case "number": case "int":
      result = { type: kind(z) }
      if (kind(z) === "int" || d.checks?.some(c => c.kind === "int" || c._zod?.def?.format === "safeint")) {
        result.type = "integer"
      }
      break
    case "enum": result = { type: "string", enum: d.values ?? Object.values(d.entries) }; break
    case "literal": {
      const values = d.values ?? [d.value]
      result = values.length === 1 ? { const: values[0] } : { enum: values }
      break
    }
    case "array": result = { type: "array", items: inner(d.element ?? d.type) }; break
    case "object": result = shape(typeof d.shape === "function" ? d.shape() : d.shape, depth); break
    case "union": result = { anyOf: d.options.map(inner) }; break
    case "record": result = { type: "object", additionalProperties: inner(d.valueType) }; break
    case "nullable": result = { anyOf: [inner(d.innerType), { type: "null" }] }; break
    case "optional": case "readonly": case "catch": case "prefault": case "default":
      result = inner(d.innerType)
      if (kind(z) === "default") result.default = typeof d.defaultValue === "function" ? d.defaultValue() : d.defaultValue
      break
    default: throw Error("unsupported schema")
  }
  const description = z.description ?? d.description
  if (typeof description === "string") result.description = description
  return result
}

function inputSchema(args) {
  if (!record(args)) throw Error("missing args")
  if (definition(args)) return schema(args)
  if (typeof args.type === "string" || (record(args.properties) && !definition(args.properties))) {
    return { type: "object", ...args }
  }
  return shape(args, 0)
}

function parse(args, input, spec) {
  if (typeof args.safeParse === "function") {
    const parsed = args.safeParse(input)
    if (!parsed.success) throw Error("invalid arguments")
    return parsed.data
  }
  if (Object.values(args).every(z => typeof z?.safeParse === "function")) {
    const out = { ...input }
    for (const [key, z] of Object.entries(args)) {
      const parsed = z.safeParse(input[key])
      if (!parsed.success) throw Error("invalid arguments")
      if (parsed.data !== undefined) out[key] = parsed.data
    }
    return out
  }
  // JSON Schema plugins own their full validation. Reject missing required fields here.
  if (spec.required?.some(k => !Object.hasOwn(input, k))) throw Error("missing argument")
  return input
}

async function load(entry, directory, options, client) {
  const mod = await import(pathToFileURL(entry).href)
  const d = mod.default
  const exports = record(d) && ("server" in d || "id" in d || "tui" in d) ? [d] : Object.values(mod)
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

// Keep the MCP result envelope separate from an ordinary JSON return value.
// Never stringify the whole envelope: it may contain private plugin metadata.
function toolResult(output) {
  const blocks = output?.content
  const structured = record(output?.structuredContent) ? output.structuredContent : undefined
  const error = typeof output?.isError === "boolean" ? output.isError : undefined
  const texts = Array.isArray(blocks) ? blocks.filter(p => p?.type === "text" && typeof p.text === "string") : []
  // A business record can have both content and isError fields.
  const envelope = structured || error === true ||
    (texts.length && texts.length === blocks.length) ||
    (error === false && typeof output.output === "string")
  if (envelope) {
    const result = {}
    if (error !== undefined) result.isError = error
    if (structured) result.structuredContent = structured
    const fallback = typeof output.output === "string" && output.output ? output.output
      : typeof blocks === "string" && blocks ? blocks
      : structured ? JSON.stringify(structured)
      : error ? "Plugin reported an error" : ""
    result.content = texts.length ? texts : [{ type: "text", text: fallback }]
    return result
  }
  const text = typeof output === "string" ? output : typeof output?.output === "string" ? output.output : JSON.stringify(output) ?? ""
  return { content: [{ type: "text", text }] }
}

function toolSkills(request) {
  if (!Object.hasOwn(request, "skills") && !Object.hasOwn(request, "skillsError")) return {}
  const list = Array.isArray(request.skills) ? request.skills : null
  const texts = new Map((list ?? []).map(s => [String(s.name), String(s.text ?? "")]))
  const error = list ? "" : String(request.skillsError || "the Library's skills couldn't be read")
  const skills = list
    ? Object.freeze(list.map(s => Object.freeze({
        name: String(s.name),
        description: String(s.description ?? ""),
        source: String(s.source ?? ""),
        manual: !!s.manual,
      })))
    : null
  return {
    skills,
    skillsError: error,
    async readSkill(name) {
      if (!list) throw new Error(error)
      const key = String(name)
      if (!texts.has(key)) throw new Error(`no skill ${key} is given to this agent`)
      return texts.get(key)
    },
  }
}

async function tools(hooks, request, directory) {
  const definitions = new Map()
  for (const hook of hooks) {
    for (const [key, def] of Object.entries(hook?.tool ?? {})) {
      if (!/^[A-Za-z0-9_-]{1,48}$/.test(key) || typeof def?.execute !== "function") continue
      const name = (request.name + "_" + key).slice(0, 64)
      if (definitions.has(name) && definitions.get(name).key !== key) throw Error("ambiguous tool name")
      definitions.set(name, { key, def })
    }
  }
  if (!definitions.size) throw Error("no tools")
  const list = []
  for (const [name, { def }] of definitions) {
    const spec = inputSchema(def.args)
    if (spec.type !== "object") throw Error("expected object arguments")
    list.push({ name, description: String(def.description ?? "").slice(0, 2000), inputSchema: spec })
  }
  if (!request.call) return { tools: list }
  const selected = definitions.get(request.call.name)
  if (!selected) return { unknown: true }
  const spec = list.find(tool => tool.name === request.call.name).inputSchema
  const args = parse(selected.def.args, request.call.arguments, spec)
  const output = await selected.def.execute(args, {
    sessionID: "", messageID: "", callID: "", agent: "", directory, worktree: directory,
    abort: AbortSignal.timeout(request.timeout * 1000), metadata() {},
    ...toolSkills(request),
  })
  return toolResult(output)
}

// Report declarations only. Labels, prompts and callback URLs are plugin-controlled.
function authMethods(hooks) {
  const providers = []
  for (const { auth } of hooks) {
    if (!Array.isArray(auth?.methods) || typeof auth.provider !== "string" ||
        !/^[a-zA-Z0-9_-]{1,128}$/.test(auth.provider)) continue
    const methods = auth.methods.slice(0, 32).map(method =>
      ["api", "oauth"].includes(method?.type) ? method.type : "unknown")
    providers.push({ provider: auth.provider, methods })
  }
  return { providers }
}

async function login(hooks, request) {
  const method = hooks.findLast(h => h?.auth?.provider === request.provider)?.auth.methods[request.login]
  if (method?.type !== "oauth") throw Error("expected OAuth")
  const signal = AbortSignal.timeout(300000)
  const flow = await method.authorize(method.prompts?.length ? {} : undefined, { signal })
  if (!["auto", "code"].includes(flow.method) || typeof flow.callback !== "function") throw Error("unsupported login")
  const socket = createConnection({ host: "127.0.0.1", port: request.port })
  await once(socket, "connect")
  const lines = createInterface({ input: socket, crlfDelay: Infinity })
  socket.write(request.token + " " + JSON.stringify({ method: flow.method, url: flow.url ?? "" }) + "\n")
  const line = await lines[Symbol.asyncIterator]().next()
  socket.destroy()
  const code = JSON.parse(line.value)
  const result = await flow.callback(flow.method === "code" ? code : undefined, { signal })
  if (result?.type !== "success" || typeof result.access !== "string" ||
      (result.refresh != null && typeof result.refresh !== "string")) throw Error("login failed")
  return { auth: { ...result, type: "oauth", refresh: result.refresh ?? "" } }
}

const [entry, outputPath] = process.argv.slice(2)
async function reuse(hooks, request, directory) {
  const socket = createConnection({ host: "127.0.0.1", port: request.reuse.port })
  await once(socket, "connect")
  const frames = createInterface({ input: socket, crlfDelay: Infinity })
  const write = data => new Promise((resolve, reject) => {
    socket.write(data + "\n", error => error ? reject(error) : resolve())
  })
  await write(request.reuse.token)
  await write(JSON.stringify(await tools(hooks, request, directory)))
  for await (const line of frames) {
    const call = JSON.parse(line)
    await write(JSON.stringify(await tools(hooks, { ...request, call }, directory)))
  }
}

try {
  const request = JSON.parse(readFileSync(0, "utf8"))
  const directory = process.cwd()
  const client = request.session ? { auth: { async set({ path, body }) {
    if (path?.id !== request.provider || body?.type !== "oauth" || typeof body.access !== "string") {
      throw Error("invalid auth update")
    }
    request.session.auth = structuredClone(body)
    request.updatedAuth = request.session.auth
  } } } : undefined
  const hooks = await load(entry, directory, request.toolOptions, client)
  const output = request.reuse ? await reuse(hooks, request, directory)
    : request.login !== undefined ? await login(hooks, request)
    : request.authMethods ? authMethods(hooks)
    : request.provider ? await provider(hooks, request) : await tools(hooks, request, directory)
  if (output?.loginRequired && request.port) {
    const socket = createConnection({ host: "127.0.0.1", port: request.port })
    await once(socket, "connect")
    socket.end(request.token + "\n" + JSON.stringify({ status: 401 }) + "\n")
    await once(socket, "finish")
  }
  if (output) writeFileSync(outputPath, JSON.stringify(output))
  process.exit(0)
} catch {
  // Plugin exceptions may contain credentials or client inputs.
  process.exit(1)
}
