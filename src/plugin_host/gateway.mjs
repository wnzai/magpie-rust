import { readFileSync, writeFileSync } from "node:fs"
import { pathToFileURL } from "node:url"

const [entry, input, output] = process.argv.slice(2)
try {
  const { hook, body, options, model } = JSON.parse(readFileSync(input, "utf8"))
  const mod = await import(pathToFileURL(entry).href)
  const middleware = mod.default ?? mod
  if (hook === "check") {
    writeFileSync(output, JSON.stringify(body.every(key => typeof middleware[key] === "function")))
    process.exit(0)
  }
  let rejected
  const ctx = {
    protocol: "chat", stream: false, state: {}, options,
    reject(status) { rejected ??= { status } },
  }
  if (typeof model === "string") ctx.model = model
  if (hook === "onResponse") ctx.status = 200
  const result = await middleware[hook](body, ctx)
  const reply = rejected ? { rejected: rejected.status } :
    result === undefined ? { unchanged: true } : { body: result }
  writeFileSync(output, JSON.stringify(reply))
  process.exit(0)
} catch {
  process.exit(1)
}
