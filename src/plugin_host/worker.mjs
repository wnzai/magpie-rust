import { readFileSync, writeFileSync } from "node:fs"
import { authClient, load } from "./provider.mjs"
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
function displayText(value, limit = 256) {
  if (typeof value !== "string") return ""
  const clean = value.replace(/(?:\x1b\[|\x9b)[0-?]*[ -/]*[@-~]/gu, "")
    .replace(/[\p{Cc}\p{Cs}\p{Bidi_Control}\u2028\u2029]/gu, " ").trim()
  return Array.from(clean).slice(0, limit).join("")
}

function describePrompt(p) {
  const prompt = { type: p.type, key: p.key, message: displayText(p.message, 600) }
  if (p.placeholder) prompt.placeholder = displayText(p.placeholder)
  if (p.type === "select" && Array.isArray(p.options)) {
    prompt.options = p.options.slice(0, 128).flatMap(o => {
      const value = o?.value ?? o
      if (typeof value !== "string" || !value || value !== displayText(value)) return []
      return [{ value, label: displayText(o.label) || value }]
    })
  }
  return prompt
}

function authMethods(hooks) {
  const providers = []
  for (const { auth } of hooks) {
    if ((!Array.isArray(auth?.methods) && typeof auth?.import !== "function") || typeof auth.provider !== "string" ||
        !/^[a-zA-Z0-9_.+-]{1,128}$/.test(auth.provider)) continue
    const methods = (auth.methods ?? []).slice(0, 32).map((method, index) => {
      const type = ["api", "oauth"].includes(method?.type) ? method.type : "unknown"
      const prompts = Array.isArray(method?.prompts) ? method.prompts.slice(0, 64)
        .filter(p => ["text", "select", "password"].includes(p?.type) &&
          typeof p.key === "string" && p.key && p.key === displayText(p.key, 128))
        .map(describePrompt) : []
      return { index, type, label: displayText(method?.label) || type, prompts,
        ...(method?.keyless === true ? { keyless: true } : {}),
        ...(method?.placeholder ? { placeholder: displayText(method.placeholder) } : {}) }
    })
    const item = { provider: auth.provider, methods }
    if (typeof auth.import === "function") {
      item.importable = true
      if (typeof auth.importFrom === "string") item.importFrom = displayText(auth.importFrom, 600)
    }
    providers.push(item)
  }
  return { providers }
}

function applies(prompt, inputs) {
  const { when, condition } = prompt
  if (typeof when === "function") {
    if (!when(inputs)) return false
  } else if (when) {
    // Accept a single field comparison without evaluating plugin text.
    const match = typeof when === "string" && /^([\w.-]+)\s*(==|!=)\s*["']?([\w.-]+)["']?$/.exec(when)
    const { key, op = "eq", value } = match ? { key: match[1], op: match[2], value: match[3] } : when
    if (typeof key !== "string") throw Error()
    if (!Object.hasOwn(inputs, key)) return false
    if (!["eq", "neq", "ne", "==", "!="].includes(op)) throw Error()
    if ((inputs[key] === value) !== ["eq", "=="].includes(op)) return false
  }
  return typeof condition !== "function" || condition(inputs)
}

async function login(hooks, request) {
  const auth = hooks.findLast(h => h?.auth?.provider === request.provider)?.auth
  const signal = AbortSignal.timeout(300000)
  const socket = createConnection({ host: "127.0.0.1", port: request.port })
  await once(socket, "connect")
  const lines = createInterface({ input: socket, crlfDelay: Infinity })[Symbol.asyncIterator]()
  async function ask(prompt) {
    socket.write(request.token + " " + JSON.stringify(prompt) + "\n")
    return JSON.parse((await lines.next()).value)
  }
  const inputs = Object.create(null)
  const metadata = Object.create(null)
  async function answer(p) {
    if (!["select", "password", "text"].includes(p.type) || typeof p.key !== "string") throw Error()
    const options = p.type === "select" ? p.options.map(o => o.value ?? o) : undefined
    const v = Object.hasOwn(request.inputs, p.key) ? request.inputs[p.key]
      : await ask({ type: p.type, key: p.key, message: p.message, placeholder: p.placeholder, options })
    if (typeof v !== "string" || (options && !options.includes(v)) || await p.validate?.(v)) throw Error()
    if (options) metadata[p.key] = v
    return v
  }
  let result, key
  if (request.importText != null) {
    const got = await auth.import([request.importText], { signal })
    if (Array.isArray(got) && got.length !== 1) throw Error()
    result = Array.isArray(got) ? got[0] : got
  } else {
    const method = auth.methods[request.login]
    for (const p of method.prompts ?? []) {
      if (applies(p, inputs)) inputs[p.key] = await answer(p)
    }
    if (method.type === "api") {
      key = inputs.key ?? request.inputs.key ?? request.inputs.apiKey
      if (method.authorize) result = await method.authorize(inputs, { signal })
      else result = { type: "success" }
      if (result?.type === "success" && result.key == null && result.access == null && key == null && !method.keyless) {
        key = await answer({ type: "password", key: "key", message: "API key", placeholder: method.placeholder })
      }
    } else if (method.type === "oauth") {
      const flow = await method.authorize(method.prompts?.length ? inputs : undefined, { signal })
      if (!["auto", "code"].includes(flow.method) || typeof flow.callback !== "function") throw Error()
      const code = flow.method === "code" && request.inputs.code != null ? request.inputs.code
        : await ask({ method: flow.method, url: flow.url ?? "" })
      result = await flow.callback(flow.method === "code" ? code : undefined, { signal })
    }
  }
  if (result?.type !== "success" || (result.provider && result.provider !== request.provider)) throw Error()
  if (request.updatedAuth && result.key == null && result.access == null) result = request.updatedAuth
  let saved
  // Desktop reference accounts (e.g. Kimi Work) use a local account ID
  // and intentionally return an empty, non-expiring token pair.
  const reference = result.access === "" && result.refresh === "" && result.expires === 0 &&
    typeof result.accountId === "string" && result.accountId.trim() &&
    typeof result.uid === "string" && result.uid.trim()
  if ((typeof result.access === "string" && result.access) || reference) {
    saved = { ...result, type: "oauth", refresh: result.refresh ?? "" }
  } else {
    key = result.key ?? key
    if (typeof key !== "string" || !key) throw Error()
    saved = { ...result, type: "api", key, metadata: { ...metadata, ...result.metadata } }
  }
  await ask({ done: true })
  socket.destroy()
  return { auth: saved }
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
  const client = request.session || request.login !== undefined ? authClient(() => request) : undefined
  const hooks = await load(entry, directory, request.toolOptions, client, request.providerOptions, () => request.account ?? "default")
  const output = request.reuse ? await reuse(hooks, request, directory)
    : request.login !== undefined ? await login(hooks, request)
    : request.authMethods ? authMethods(hooks)
    : await tools(hooks, request, directory)
  if (output) writeFileSync(outputPath, JSON.stringify(output))
  process.exit(0)
} catch {
  // Plugin exceptions may contain credentials or client inputs.
  process.exit(1)
}
