import { readFileSync } from "node:fs"
import { Console } from "node:console"
import { createInterface } from "node:readline"
import { pathToFileURL } from "node:url"

const [entry, input] = process.argv.slice(2)
// Reserve stdout for the protocol. Discard ordinary plugin logs.
const write = process.stdout.write.bind(process.stdout)
process.stdout.write = process.stderr.write.bind(process.stderr)
globalThis.console = new Console({ stdout: process.stderr, stderr: process.stderr })
const send = value => new Promise((resolve, reject) => {
  write(JSON.stringify(value) + "\n", error => error ? reject(error) : resolve())
})
try {
  const options = JSON.parse(readFileSync(input, "utf8"))
  const mod = await import(pathToFileURL(entry).href)
  const middleware = mod.default ?? mod
  if (typeof middleware.onEvent !== "function" || middleware.events) process.exit(1)
  let rejected = false
  const ctx = {
    protocol: "chat", stream: true, options, state: {},
    reject() { rejected = true },
  }
  await send({ ready: true })
  for await (const line of createInterface({ input: process.stdin, crlfDelay: Infinity })) {
    const event = JSON.parse(line)
    const result = await middleware.onEvent(event, ctx)
    if (rejected) process.exit(1)
    await send(
      result === undefined
        ? { unchanged: true }
        : result === null
          ? { drop: true }
          : { body: result }
    )
  }
} catch {
  process.exit(1)
}
