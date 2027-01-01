import { rmSync, writeSync } from "node:fs"
import { AsyncLocalStorage } from "node:async_hooks"
import { createInterface } from "node:readline"
import { load, provider } from "./provider.mjs"

// Unix uses a private pipe. On Windows, delimit every frame on both sides
// and reserve stdout before loading any plugin code.
const root = process.cwd()
const snapshot = root === process.env.TMPDIR && root !== process.env.HOME &&
  import.meta.dir === root && import.meta.file === "worker.mjs"
const write = process.stdout.write.bind(process.stdout)
process.stdout.write = process.stderr.write.bind(process.stderr)
console.log = console.info = console.debug = () => {}
const context = new AsyncLocalStorage()
const calls = new Map()
let nonce, hooks
function send(id, message) {
  const line = JSON.stringify({ nonce, id, ...message }) + "\n"
  if (process.platform === "win32") return write("\n" + line)
  const bytes = Buffer.from(line)
  for (let offset = 0; offset < bytes.length;) {
    offset += writeSync(3, bytes, offset, bytes.length - offset)
  }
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
  // Detached rejections have no recipient. Never broadcast them to other calls.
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
    hooks = await load(process.argv[2], process.cwd(), undefined, params.oauth ? client : undefined, params.providerOptions)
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
input.on("close", () => {
  // EOF without shutdown means the Rust owner disappeared. Its TempDir
  // destructor cannot run. Only remove the launch snapshot, never HOME.
  if (snapshot) try { rmSync(root, { recursive: true, force: true }) } catch {}
  // Each Unix host_lite is its own group leader. This also covers children
  // launched by native code outside Bun's --no-orphans tracking.
  if (process.platform !== "win32") {
    try { process.kill(-process.pid, "SIGKILL") } catch {}
  }
  process.exit(0)
})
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
