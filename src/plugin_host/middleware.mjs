// Adapted from magpie-community/plugins scripts/middleware.mjs at 3d180bd,
// including order() and checkStrategies() for strategies.json cases.
/*
MIT License

Copyright (c) 2026 magpie-community contributors

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
*/

import { readFileSync, writeFileSync } from "node:fs"
import { pathToFileURL } from "node:url"

const record = x => x !== null && typeof x === "object" && !Array.isArray(x)
const copy = x => JSON.parse(JSON.stringify(x))
const fields = new Set([
  "name", "ctx", "options", "request", "provider", "reject", "expect_request",
  "events", "expect_events", "response", "status", "expect_response",
])

function valid(c) {
  if (!record(c) || typeof c.name !== "string" || !c.name.trim()) return false
  if (Object.keys(c).some(k => !fields.has(k))) return false
  if (c.ctx != null && !record(c.ctx)) return false
  if (c.provider != null && (!record(c.provider) || !c.request)) return false
  if (c.status != null && (!c.response || !Number.isInteger(c.status))) return false
  if (c.reject != null && (!c.request || !record(c.reject) || !Number.isInteger(c.reject.status) ||
      (c.reject.message != null && typeof c.reject.message !== "string"))) return false
  if (c.expect_request != null && (!c.request || c.reject)) return false
  if (c.expect_response != null && !c.response) return false
  if (c.expect_events != null && (!c.events || !Array.isArray(c.expect_events))) return false
  if (c.events != null && (!Array.isArray(c.events) || !c.events.every(e =>
    record(e) && Object.hasOwn(e, "data") && (e.event == null || typeof e.event === "string")))) return false
  return !!(c.request || c.response || c.events?.length)
}

// Strategy cases follow checkStrategies(): the seats hold only gateway seat
// fields, the rest filled in as order() does, and expect lists their keys.
const seatTypes = {
  key: "string", account: "boolean", known: "boolean", learns: "boolean", used: "number",
  soon: "array", pace: "number", weight: "number", resting: "boolean", tokens: "number",
}
const strategyFields = new Set(["name", "strategy", "pool", "seats", "options", "expect"])
const strategyName = /^[A-Za-z0-9][A-Za-z0-9._-]*$/
const isStrategyCase = c => record(c) && Object.hasOwn(c, "strategy")
const typed = (v, t) => t === "array" ? Array.isArray(v) && v.every(Number.isInteger) :
  typeof v === t && (t !== "number" || Number.isFinite(v))

function validStrategy(c) {
  if (typeof c.name !== "string" || !c.name.trim()) return false
  if (Object.keys(c).some(k => !strategyFields.has(k))) return false
  if (typeof c.strategy !== "string" || !strategyName.test(c.strategy)) return false
  if (c.pool != null && typeof c.pool !== "string") return false
  if (c.options != null && !record(c.options)) return false
  if (!Array.isArray(c.seats) || !c.seats.length || c.seats.length > 64) return false
  if (!c.seats.every(x => record(x) &&
    Object.entries(x).every(([k, v]) => Object.hasOwn(seatTypes, k) && typed(v, seatTypes[k])))) return false
  const keys = c.seats.map(x => x.key).filter(k => k !== undefined)
  if (new Set(keys).size !== keys.length) return false
  const ids = c.seats.map((x, i) => x.key ?? i)
  return Array.isArray(c.expect) && c.expect.length === ids.length &&
    new Set(c.expect).size === ids.length && c.expect.every(k => ids.includes(k))
}

// As the gateway and order() do: strategies[name] or strategies[name].order,
// called with copies and never awaited. Anything but a permutation of the
// seats' indexes is the listed order, which counts as a failure.
function order(m, c) {
  const s = record(m.strategies) && Object.hasOwn(m.strategies, c.strategy) ? m.strategies[c.strategy] : undefined
  const fn = typeof s === "function" ? s : s?.order
  if (typeof fn !== "function") return { failure: "missing_strategy" }
  const full = c.seats.map((x, i) => ({
    key: `seat-${i}`, account: false, known: false, learns: false, used: 0,
    soon: [], pace: 0, weight: 1, resting: false, tokens: 0, ...x,
  }))
  let got
  try {
    got = fn(c.pool ?? "test-pool", copy(full), copy(c.options ?? {}))
  } catch {
    return { failure: "hook_error" }
  }
  const ok = Array.isArray(got) && got.length === full.length &&
    Array.from(got).every(i => Number.isInteger(i) && i >= 0 && i < full.length) && new Set(got).size === full.length
  return ok ? { order: got.slice() } : { failure: "invalid_order" }
}

function checkStrategy(m, c) {
  const got = order(m, c)
  if (got.failure) return { name: c.name, failures: [got.failure] }
  const keys = got.order.map(i => c.seats[i].key ?? i)
  return Bun.deepEquals(keys, c.expect) ? { name: c.name, failures: [] } :
    { name: c.name, failures: ["order"], order: got.order }
}

// Each hook gets a copy. Mutating it and returning undefined preserves the input.
async function run(m, c) {
  const out = {}
  const ctx = {
    protocol: "anthropic", model: "", stream: false, path: "", ...c.ctx,
    options: c.options ?? {}, state: {},
    reject(status, message) { out.reject ??= { status, message } },
  }
  if (c.request) {
    const r = await m.onRequest?.(copy(c.request), ctx)
    if (!out.reject) {
      out.request = r === undefined ? c.request : copy(r)
      if (c.provider && m.onProvider) {
        const p = await m.onProvider(copy(out.request), { ...ctx, provider: c.provider })
        if (p != null) out.request = copy(p)
      }
    }
  }
  if (c.events) {
    out.events = []
    for (const { event, data } of c.events) {
      const selected = !m.events || (event && m.events.includes(event))
      const r = selected && typeof data === "object" ? await m.onEvent?.(copy(data), ctx) : undefined
      if (r !== null) out.events.push(r === undefined ? data : copy(r))
    }
  }
  if (c.response) {
    ctx.status = c.status ?? 200
    const r = await m.onResponse?.(copy(c.response), ctx)
    out.response = r === undefined ? c.response : copy(r)
  }
  return out
}

async function check(m, c) {
  const failures = []
  try {
    const got = await run(m, c)
    if (c.reject) {
      if (got.reject?.status !== c.reject.status ||
          (c.reject.message && !got.reject?.message?.includes(c.reject.message))) failures.push("reject")
    } else if (got.reject) {
      failures.push("reject")
    } else if (c.request && !Bun.deepEquals(got.request, c.expect_request ?? c.request)) {
      failures.push("request")
    }
    if (c.events && !Bun.deepEquals(got.events, c.expect_events ?? c.events.map(e => e.data))) {
      failures.push("events")
    }
    if (c.response && !Bun.deepEquals(got.response, c.expect_response ?? c.response)) {
      failures.push("response")
    }
  } catch {
    failures.push("hook_error")
  }
  return { name: c.name, failures }
}

async function suite(entry, cases) {
  if (!cases.every(c => isStrategyCase(c) ? validStrategy(c) : valid(c))) return "invalid_cases"
  const mod = await import(pathToFileURL(entry).href)
  const m = mod.default ?? mod
  const hooks = ["onRequest", "onProvider", "onEvent", "onResponse"].some(key => typeof m[key] === "function")
  if (cases.some(c => !isStrategyCase(c)) && !hooks) return "missing_hooks"
  if (cases.some(isStrategyCase) && !record(m.strategies)) return "missing_strategies"
  const results = []
  for (const c of cases) results.push(isStrategyCase(c) ? checkStrategy(m, c) : await check(m, c))
  return results
}

const [entry, input, output] = process.argv.slice(2)
try {
  const cases = JSON.parse(readFileSync(input, "utf8"))
  writeFileSync(output, JSON.stringify(await suite(entry, cases)))
  process.exit(0)
} catch {
  process.exit(1)
}
