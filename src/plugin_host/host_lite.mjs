import { AsyncLocalStorage } from "node:async_hooks"
import { createInterface } from "node:readline"
import { load, provider } from "./provider.mjs"

// Reserve stdout for RPC. The nonce also distinguishes native stdout noise.
const write = process.stdout.write.bind(process.stdout)
console.log = console.info = console.debug = () => {}
const context = new AsyncLocalStorage()
const calls = new Map()
let nonce, hooks
function send(id, message) {
  write(JSON.stringify({ nonce, id, ...message }) + "\n")
}

const client = { auth: { async set({ path, body }) {
  const request = context.getStore()?.params
  if (!request?.session || path?.id !== request.provider || body?.type !== "oauth" || typeof body.access !== "string") {
    throw Error("invalid auth update")
  }
  request.session.auth = structuredClone(body)
  request.updatedAuth = request.session.auth
} } }

function cancel(call, code) {
  if (!calls.delete(call.id)) return
  if (code) send(call.id, { error: { code } })
  call.controller.abort()
  void call.reader?.cancel().catch(() => {})
}

process.on("unhandledRejection", () => {
  const call = context.getStore()
  if (call) cancel(call, "unhandled_rejection")
  else send(null, { error: { code: "unhandled_rejection" } })
})

// One credit buys at most 16 KiB. Never read ahead while Rust is blocked
// delivering a previous frame to the client.
async function pull(call) {
  if (!call.bytes?.length) {
    const part = await call.reader.read()
    if (!calls.has(call.id)) return
    if (part.done) {
      calls.delete(call.id)
      return send(call.id, { result: { done: true } })
    }
    call.bytes = Buffer.from(part.value.buffer, part.value.byteOffset, part.value.byteLength)
  }
  const chunk = call.bytes.subarray(0, 16384).toString("base64")
  call.bytes = call.bytes.subarray(16384)
  send(call.id, { result: { chunk } })
}

async function dispatch(call, method) {
  const { id, params, controller } = call
  if (method === "credit") return pull(call)
  if (method === "init") {
    nonce = params.nonce
    hooks = await load(process.argv[2], process.cwd(), undefined, params.oauth ? client : undefined)
    calls.delete(id)
    return send(id, { result: true })
  }
  const value = await provider(hooks, params, controller.signal)
  if (!calls.has(id)) {
    void value.response?.body?.cancel().catch(() => {})
    return
  }
  if (method === "providers" || value.loginRequired) {
    calls.delete(id)
    return send(id, { result: value })
  }
  const { response, head } = value
  if (response.status === 200) call.reader = response.body?.getReader() ?? { read: async () => ({ done: true }), cancel: async () => {} }
  else {
    calls.delete(id)
    if (!response.body?.locked) void response.body?.cancel().catch(() => {})
  }
  send(id, { result: { head } })
}

const input = createInterface({ input: process.stdin, crlfDelay: Infinity })
input.on("close", () => process.exit(0))
input.on("line", line => {
  const { id, method, params } = JSON.parse(line)
  if (method === "shutdown") process.exit(0)
  let call = calls.get(id)
  if (method === "abort") return call && cancel(call)
  if (method !== "credit") {
    call = { id, params, controller: new AbortController() }
    calls.set(id, call)
  }
  if (call) context.run(call, () => dispatch(call, method).catch(() => cancel(call, "plugin_failed")))
})
