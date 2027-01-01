#!/usr/bin/env node
// Reproducible headless audit of the static website (`site/`) and a live, isolated
// `magpie-rust serve` gateway `/dashboard`.
//
// Usage (from the repository root):
//   cargo build --release --locked --bin magpie-rust
//   node site/tests/visual_audit.pw.mjs [--bin target/release/magpie-rust] [--site site] [--json out.json] [--report-only]
//
// Playwright is resolved from `PLAYWRIGHT_MODULE`, the local `node_modules`, `app/node_modules`,
// or the global npm root. The script never touches the user's real config: the gateway runs
// with a temporary `--home`, a temporary `--control-dir`, and `127.0.0.1:0` ports, and every
// temporary server, process and directory is removed on exit.
//
// Checks per page x viewport x theme (x language for `site/`):
//   horizontal overflow, WCAG contrast (4.5:1 normal text, 3:1 large text), console/page errors,
//   forbidden warm-beige / coffee-brown colours (source + computed styles), XSS sentinel
//   (`window.__xss`), and mobile tap targets for primary controls.
// The dashboard pass additionally flips the remote pause gate (active -> paused -> active)
// and requires the visible Safety Controls state to follow within a few refresh cycles.

import { spawn } from "node:child_process";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { existsSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync, chmodSync, mkdirSync } from "node:fs";
import { tmpdir } from "node:os";
import { extname, join, resolve, sep } from "node:path";
import { execFileSync } from "node:child_process";
import { createInterface } from "node:readline";

const args = process.argv.slice(2);
const opt = (name, fallback) => {
  const i = args.indexOf(name);
  return i >= 0 && args[i + 1] ? args[i + 1] : fallback;
};
const ROOT = resolve(new URL("../..", import.meta.url).pathname);
const BIN = resolve(opt("--bin", join(ROOT, "target", "release", "magpie-rust")));
const SITE = resolve(opt("--site", join(ROOT, "site")));
const JSON_OUT = opt("--json", null);
const REPORT_ONLY = args.includes("--report-only");
const SITE_ONLY = args.includes("--site-only");
const SHOTS = opt("--screenshots", null);

const VIEWPORTS = [
  { name: "1440x900", width: 1440, height: 900 },
  { name: "1024x768", width: 1024, height: 768 },
  { name: "390x844", width: 390, height: 844 },
  { name: "320x568", width: 320, height: 568 },
];
const THEMES = ["light", "dark"];
const SITE_LANGS = ["en", "zh-CN", "zh-TW", "ja", "ko", "es", "de", "fr"];
const DASH_LANGS = ["en", "zh-CN"];
const HEADER_VIEWPORTS = [
  { name: "320x568", width: 320, height: 568 },
  { name: "390x844", width: 390, height: 844 },
  { name: "600x900", width: 600, height: 900 },
  { name: "768x900", width: 768, height: 900 },
  { name: "1024x768", width: 1024, height: 768 },
  { name: "1120x900", width: 1120, height: 900 },
  { name: "1121x900", width: 1121, height: 900 },
  { name: "1151x900", width: 1151, height: 900 },
  { name: "1440x900", width: 1440, height: 900 },
];
// Warm beige / cream and coffee brown-black tokens that the visual rules forbid.
const FORBIDDEN_HEX = ["#F4EFE6", "#14110E", "#F7F3EA", "#1A1612", "#FEF7E8", "#8A5300", "#FBF7F0", "#F5F0E8", "#1C1814", "#2A241D"];
const XSS_A = "<img src=x onerror=window.__xss=1>";
const XSS_B = "\"><svg/onload=window.__xss=1>";

function loadPlaywright() {
  const candidates = [
    process.env.PLAYWRIGHT_MODULE,
    join(ROOT, "node_modules", "playwright"),
    join(ROOT, "app", "node_modules", "playwright"),
  ];
  try {
    const globalRoot = execFileSync("npm", ["root", "-g"], { encoding: "utf8" }).trim();
    candidates.push(join(globalRoot, "playwright"), join(globalRoot, "@playwright", "cli", "node_modules", "playwright"));
  } catch { /* npm missing is fine when another candidate exists */ }
  const require = createRequire(import.meta.url);
  for (const c of candidates.filter(Boolean)) {
    if (existsSync(c)) return require(c);
  }
  throw new Error("Playwright not found. Set PLAYWRIGHT_MODULE or run `npm i -D playwright` in app/.");
}

const cleanups = [];
async function cleanupAll() {
  while (cleanups.length) {
    try { await cleanups.pop()(); } catch { /* best-effort */ }
  }
}
process.on("SIGINT", async () => { await cleanupAll(); process.exit(130); });

// ---------- Static site server (mirrors .github/workflows/pages.yml asset layout) ----------
const SITE_ASSETS = {
  "mark.svg": "assets/brand/mark.svg", "mark-dark.svg": "assets/brand/mark-dark.svg",
  "mark-small.svg": "assets/brand/mark-small.svg", "mark-small-dark.svg": "assets/brand/mark-small-dark.svg",
  "showcase-light.svg": "assets/showcase-light.svg", "showcase-dark.svg": "assets/showcase-dark.svg",
  "favicon.ico": "assets/favicon.ico", "social-preview.png": "assets/social-preview.png",
  "apple-touch-icon.png": "assets/brand/mark-180.png", "icon-192.png": "assets/brand/mark-192.png",
  "icon-512.png": "assets/brand/mark-512.png",
};
const MIME = { ".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8", ".svg": "image/svg+xml", ".png": "image/png", ".gif": "image/gif", ".ico": "image/x-icon", ".webmanifest": "application/manifest+json" };
function siteFile(rel) {
  if (!rel || rel.includes("..") || rel.includes("/")) return null;
  if (["index.html", "languages.js", "site.webmanifest"].includes(rel)) return join(SITE, rel);
  if (SITE_ASSETS[rel]) return join(ROOT, SITE_ASSETS[rel]);
  if (/^(phone-|app-dashboard|app-wizard-|demo-)[\w.-]*\.(png|gif)$/.test(rel)) return join(ROOT, "docs", "screenshots", rel);
  return null;
}
function startSiteServer() {
  return new Promise(res => {
    const server = createServer((req, reply) => {
      const path = decodeURIComponent(new URL(req.url, "http://localhost").pathname).replace(/^\/+/, "") || "index.html";
      const file = siteFile(path);
      if (!file || !existsSync(file) || !statSync(file).isFile()) return reply.writeHead(404).end();
      reply.writeHead(200, { "Content-Type": MIME[extname(file)] || "application/octet-stream", "Cache-Control": "no-store" }).end(readFileSync(file));
    });
    server.listen(0, "127.0.0.1", () => {
      cleanups.push(() => new Promise(r => server.close(r)));
      res(`http://127.0.0.1:${server.address().port}`);
    });
  });
}

// ---------- Mock upstreams (OpenAI-compatible) ----------
function startUpstream(kind) {
  return new Promise(res => {
    const server = createServer((req, reply) => {
      let body = "";
      req.on("data", c => { body += c; });
      req.on("end", () => {
        if (kind === "down") {
          return reply.writeHead(503, { "Content-Type": "application/json" }).end(JSON.stringify({ error: { message: "upstream overloaded" } }));
        }
        let model = "gpt-5.5";
        try { model = JSON.parse(body).model || model; } catch { /* default */ }
        reply.writeHead(200, {
          "Content-Type": "application/json",
          "x-ratelimit-limit-requests": "500", "x-ratelimit-remaining-requests": "71", "x-ratelimit-reset-requests": "42s",
          "x-ratelimit-limit-tokens": "200000", "x-ratelimit-remaining-tokens": "35000", "x-ratelimit-reset-tokens": "18s",
        }).end(JSON.stringify({
          id: "chatcmpl-audit", object: "chat.completion", created: 1, model,
          choices: [{ index: 0, message: { role: "assistant", content: "ok" }, finish_reason: "stop" }],
          usage: { prompt_tokens: 18420, completion_tokens: 2210, total_tokens: 20630 },
        }));
      });
    });
    server.listen(0, "127.0.0.1", () => {
      cleanups.push(() => new Promise(r => { server.closeAllConnections?.(); server.close(r); }));
      res(`http://127.0.0.1:${server.address().port}`);
    });
  });
}

// ---------- Isolated live gateway ----------
function cleanEnv(home) {
  const env = {};
  for (const [k, v] of Object.entries(process.env)) if (!k.startsWith("MAGPIE_RUST_")) env[k] = v;
  for (const key of ["CODEX_HOME", "CLAUDE_CONFIG_DIR", "XDG_CONFIG_HOME", "OPENCODE_CONFIG", "GEMINI_CLI_HOME"]) delete env[key];
  env.HOME = home;
  env.NO_PROXY = "127.0.0.1,localhost";
  return env;
}
function cli(home, argv) {
  return execFileSync(BIN, ["--home", home, ...argv], { env: cleanEnv(home), encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
}
async function startGateway() {
  const tmp = mkdtempSync(join(tmpdir(), "magpie-visual-audit-"));
  cleanups.push(() => rmSync(tmp, { recursive: true, force: true }));
  const home = join(tmp, "home");
  const ctrl = join(tmp, "ctrl");
  mkdirSync(home, { recursive: true });
  mkdirSync(ctrl, { recursive: true });
  chmodSync(ctrl, 0o700);
  const gatePath = join(ctrl, "magpie-rust.gate");
  writeFileSync(gatePath, "active 1");

  const paths = Object.values(JSON.parse(cli(home, ["doctor", "--clients-only", "--json"])).client_paths);
  if (!paths.length || paths.some(path => !path.startsWith(home + sep))) throw new Error("Unsafe client paths");
  const good = await startUpstream("ok");
  const down = await startUpstream("down");
  // Provider and group names are validated to [A-Za-z0-9._-]; model names, task IDs and
  // client headers are where hostile strings reach the dashboard through the real API.
  cli(home, ["provider", "add", "openai-primary", "--protocol", "openai", "--base-url", down, "--api-key", "sk-audit-primary-never-leak", "--models", `gpt-5.5,${XSS_A}`]);
  cli(home, ["provider", "add", "deepseek-backup", "--protocol", "openai", "--base-url", good, "--api-key", "sk-audit-backup-never-leak", "--models", `deepseek-v4,${XSS_B}`]);
  cli(home, ["group", "add", "opus-pool", "models=openai-primary/gpt-5.5,deepseek-backup/deepseek-v4", "routing=failover"]);
  cli(home, ["key", "add", "laptop", "--monthly-usd", "25"]);
  cli(home, ["key", "add", "ci-bot", "--daily-tokens", "250000"]);
  cli(home, ["price", "set", "deepseek-backup/deepseek-v4", "--input", "0.27", "--output", "1.10"]);

  const child = spawn(BIN, ["--home", home, "serve", "--listen", "127.0.0.1:0", "--control-dir", ctrl, "--max-attempts", "3", "--max-task-requests", "40"], {
    env: cleanEnv(home), stdio: ["ignore", "ignore", "pipe"],
  });
  cleanups.push(() => new Promise(r => {
    if (child.exitCode !== null) return r();
    child.once("exit", () => r());
    child.kill("SIGTERM");
    setTimeout(() => { try { child.kill("SIGKILL"); } catch {} r(); }, 3000);
  }));
  const address = await new Promise((res, rej) => {
    const timer = setTimeout(() => rej(new Error("gateway did not report listening within 10s")), 10000);
    createInterface({ input: child.stderr }).on("line", line => {
      try {
        const ev = JSON.parse(line);
        if (ev.event === "listening") { clearTimeout(timer); res(ev.address); }
      } catch { /* non-JSON stderr line */ }
    });
    child.once("exit", code => rej(new Error(`gateway exited early (${code})`)));
  });
  const base = `http://${address}`;
  // Seed realistic traffic: failover (503 -> backup), hostile model names, hostile client/task.
  const send = (model, extra = {}) => fetch(`${base}/v1/chat/completions`, {
    method: "POST",
    headers: { "Content-Type": "application/json", "User-Agent": `audit-client ${XSS_B}`, ...extra },
    body: JSON.stringify({ model, messages: [{ role: "user", content: `audit ${Math.random()}` }] }),
  }).then(r => r.text()).catch(() => "");
  for (let i = 0; i < 4; i++) await send("group/opus-pool", { "x-magpie-task-id": "refactor-auth-42" });
  await send(`deepseek-backup/${XSS_B}`);
  await send(`openai-primary/${XSS_A}`);
  await send("deepseek-backup/deepseek-v4", { "x-magpie-agent": XSS_A });
  return { base, gatePath, home };
}

// ---------- In-page measurement ----------
const IN_PAGE = ({ forbidden, tapCheck }) => {
  const parse = c => {
    const m = c && c.match(/rgba?\(([^)]+)\)/);
    if (!m) return null;
    const p = m[1].split(/[ ,/]+/).filter(Boolean).map(Number);
    return { r: p[0], g: p[1], b: p[2], a: p.length > 3 ? p[3] : 1 };
  };
  const blend = (top, bottom) => ({
    r: top.r * top.a + bottom.r * (1 - top.a), g: top.g * top.a + bottom.g * (1 - top.a),
    b: top.b * top.a + bottom.b * (1 - top.a), a: 1,
  });
  const applyGray = (c, amount) => {
    if (!amount || amount <= 0) return c;
    const g = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
    return { r: c.r + (g - c.r) * amount, g: c.g + (g - c.g) * amount, b: c.b + (g - c.b) * amount, a: c.a };
  };
  const grayAmount = cs => {
    const m = cs.filter && cs.filter.match(/grayscale\(([^)]+)\)/);
    if (!m) return 0;
    const raw = m[1].trim();
    const v = raw.endsWith("%") ? parseFloat(raw) / 100 : parseFloat(raw);
    return Number.isFinite(v) ? Math.max(0, Math.min(1, v)) : 0;
  };
  const lum = c => {
    const f = v => { v /= 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; };
    return 0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b);
  };
  const ratio = (a, b) => { const x = lum(a), y = lum(b); return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05); };
  // Composite foreground and background through every ancestor's background, opacity, and grayscale filter.
  // Stops searching for further backdrop colors once an opaque solid surface is reached, while still
  // folding every outer ancestor's opacity and grayscale filter up to document.documentElement.
  const effectiveColors = el => {
    const chain = [];
    let hasOpaqueSurface = false;
    for (let n = el; n; n = n.parentElement) {
      const cs = getComputedStyle(n);
      const bg = parse(cs.backgroundColor);
      const hasGradient = Boolean(cs.backgroundImage && cs.backgroundImage !== "none" && !cs.backgroundImage.startsWith("url"));
      const solidBg = Boolean(bg && bg.a >= 0.999);
      if (hasGradient && !hasOpaqueSurface && !solidBg) return null;
      if (solidBg) hasOpaqueSurface = true;
      chain.push({
        bg: bg && bg.a > 0 ? bg : null,
        op: Math.max(0, Math.min(1, Number(cs.opacity))),
        gray: grayAmount(cs),
      });
    }
    chain.reverse();
    const rootBg = parse(getComputedStyle(document.body).backgroundColor);
    const pageBase = rootBg && rootBg.a >= 1 ? rootBg : { r: 255, g: 255, b: 255, a: 1 };
    const fgRaw = parse(getComputedStyle(el).color);
    if (!fgRaw || fgRaw.a === 0) return null;
    // Track exact composited backdrop behind each opacity/filter group, then fold local fg/bg outward.
    let composited = pageBase;
    let localBg = pageBase;
    const groupStack = [];
    for (const step of chain) {
      if (step.op < 1 || step.gray > 0) {
        groupStack.push({ backdrop: composited, op: step.op, gray: step.gray });
        localBg = composited;
      }
      if (step.bg) {
        localBg = blend(step.bg, localBg);
        const effBg = applyGray(step.bg, step.gray);
        composited = blend({ ...effBg, a: effBg.a * step.op }, composited);
      }
    }
    let compBg = localBg;
    let compFg = blend(fgRaw, localBg);
    while (groupStack.length) {
      const g = groupStack.pop();
      compBg = blend({ ...applyGray(compBg, g.gray), a: g.op }, g.backdrop);
      compFg = blend({ ...applyGray(compFg, g.gray), a: g.op }, g.backdrop);
    }
    return { fg: compFg, bg: compBg };
  };
  const visible = el => {
    const r = el.getBoundingClientRect();
    if (r.width < 1 || r.height < 1) return false;
    for (let n = el; n; n = n.parentElement) {
      const cs = getComputedStyle(n);
      if (cs.display === "none" || cs.visibility === "hidden" || Number(cs.opacity) < 0.1) return false;
      if (n.hidden || n.getAttribute("aria-hidden") === "true") return false;
    }
    return true;
  };
  let minimum = 21;
  const contrast = [];
  let checked = 0;
  let stageChecked = 0;
  const seen = new Set();
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  while (walker.nextNode()) {
    const node = walker.currentNode;
    if (!node.textContent.trim()) continue;
    const el = node.parentElement;
    if (!el || seen.has(el) || ["SCRIPT", "STYLE", "NOSCRIPT", "OPTION"].includes(el.tagName)) continue;
    if (el.closest("svg") || el.closest(".flow-box .flow-svg")) continue;
    seen.add(el);
    if (!visible(el)) continue;
    const colors = effectiveColors(el);
    if (!colors) continue;
    checked++;
    if (el.closest("#live-demo .win-dimmable")) stageChecked++;
    const r = ratio(colors.fg, colors.bg);
    const need = 4.5;
    minimum = Math.min(minimum, r);
    if (r + 0.005 < need) {
      contrast.push({ text: node.textContent.trim().slice(0, 48), ratio: Math.round(r * 100) / 100, need, sel: el.tagName.toLowerCase() + (el.id ? "#" + el.id : "") + (el.className && typeof el.className === "string" ? "." + el.className.trim().split(/\s+/).slice(0, 2).join(".") : ""), color: `rgb(${Math.round(colors.fg.r)}, ${Math.round(colors.fg.g)}, ${Math.round(colors.fg.b)})`, bg: `rgb(${Math.round(colors.bg.r)}, ${Math.round(colors.bg.g)}, ${Math.round(colors.bg.b)})` });
    }
  }
  // Elements that stick out of the viewport horizontally (the real cause of page overflow).
  const vw = document.documentElement.clientWidth;
  const offenders = [];
  if (document.documentElement.scrollWidth > vw) {
    for (const el of document.body.querySelectorAll("*")) {
      const r = el.getBoundingClientRect();
      if (r.right > vw && r.width > 0 && visible(el)) offenders.push(el.tagName.toLowerCase() + (el.id ? "#" + el.id : "") + (typeof el.className === "string" && el.className ? "." + el.className.trim().split(/\s+/)[0] : ""));
      if (offenders.length > 6) break;
    }
  }
  // Computed-style palette scan (catches forbidden colours introduced through JS too).
  const hexToRgb = h => `rgb(${parseInt(h.slice(1, 3), 16)}, ${parseInt(h.slice(3, 5), 16)}, ${parseInt(h.slice(5, 7), 16)})`;
  const banned = new Set(forbidden.map(hexToRgb));
  const paletteHits = new Set();
  for (const el of [document.documentElement, ...document.body.querySelectorAll("*")]) {
    const cs = getComputedStyle(el);
    for (const p of ["color", "backgroundColor", "borderTopColor"]) if (banned.has(cs[p])) paletteHits.add(cs[p]);
  }
  const taps = [];
  if (tapCheck) {
    const controls = [];
    for (const el of document.querySelectorAll(tapCheck)) {
      if (!visible(el)) continue;
      const r = el.getBoundingClientRect();
      if (el.matches(".star-btn, .agent, .seg")) {
        for (const other of controls) {
          if (r.left < other.right && r.right > other.left && r.top < other.bottom && r.bottom > other.top) {
            taps.push("overlapping mobile controls: " + el.className);
          }
        }
        controls.push(r);
      }
      if (r.height < 44 || r.width < 24) taps.push(`${el.id || el.textContent.trim().slice(0, 20)} ${Math.round(r.width)}x${Math.round(r.height)}`);
    }
  }
  return {
    overflow: document.documentElement.scrollWidth > vw ? document.documentElement.scrollWidth - vw : 0,
    overflowOffenders: offenders,
    contrast,
    minimum,
    contrastChecked: checked,
    stageChecked,
    paletteHits: [...paletteHits],
    taps,
    xss: window.__xss !== undefined,
    injectedNodes: document.querySelectorAll("img[src='x'],svg[onload],img[onerror]").length,
  };
};

const results = [];
function record(row) {
  results.push(row);
  const bad = row.overflow || row.contrast.length || row.errors.length || row.paletteHits.length || row.xss || row.taps.length || row.injectedNodes || (row.extra || []).length;
  const tag = bad ? "FAIL" : "PASS";
  console.log(`${tag} ${row.target.padEnd(9)} ${row.viewport.padEnd(8)} ${row.theme.padEnd(5)} ${row.lang.padEnd(5)} overflow=${row.overflow} contrast=${row.contrast.length} errors=${row.errors.length} palette=${row.paletteHits.length} xss=${row.xss} taps=${row.taps.length}${(row.extra || []).length ? " extra=" + row.extra.join("; ") : ""}`);
  if (bad && process.env.AUDIT_VERBOSE !== "0") {
    if (row.overflowOffenders.length) console.log("   overflow:", row.overflowOffenders.join(", "));
    for (const c of row.contrast.slice(0, 4)) console.log(`   contrast ${c.ratio}<${c.need} ${c.sel} "${c.text}" ${c.color} on ${c.bg}`);
    for (const e of row.errors.slice(0, 3)) console.log("   error:", e);
    if (row.taps.length) console.log("   taps:", row.taps.slice(0, 6).join(", "));
  }
}

function sourcePaletteHits(text) {
  const up = text.toUpperCase();
  return FORBIDDEN_HEX.filter(h => up.includes(h));
}

async function auditSite(browser, siteUrl) {
  const srcHits = sourcePaletteHits(readFileSync(join(SITE, "index.html"), "utf8") + readFileSync(join(SITE, "languages.js"), "utf8"));
  for (const vp of VIEWPORTS) {
    for (const theme of THEMES) {
      const context = await browser.newContext({ viewport: { width: vp.width, height: vp.height }, colorScheme: theme, reducedMotion: "reduce", deviceScaleFactor: 1 });
      // Keep the audit offline and deterministic: no live GitHub star API calls.
      await context.route(/^https?:\/\/(?!127\.0\.0\.1)/, route => route.abort());
      await context.addInitScript(t => { try { localStorage.setItem("magpie.theme", t); localStorage.setItem("magpie.stars.v1", JSON.stringify({ count: 1234, ts: Date.now() })); } catch {} }, theme);
      const page = await context.newPage();
      const errors = [];
      page.on("pageerror", e => errors.push("pageerror: " + e.message));
      page.on("console", m => { if (m.type() === "error" && !/net::ERR_FAILED|ERR_BLOCKED|Failed to load resource/.test(m.text())) errors.push("console: " + m.text()); });
      page.on("response", r => { if (r.status() >= 400 && r.url().startsWith(siteUrl)) errors.push(`http ${r.status()}: ${r.url().slice(siteUrl.length)}`); });
      for (const lang of SITE_LANGS) {
        errors.length = 0;
        await page.goto(`${siteUrl}/index.html?lang=${encodeURIComponent(lang)}`, { waitUntil: "load" });
        await page.waitForTimeout(150);
        const m = await page.evaluate(IN_PAGE, { forbidden: FORBIDDEN_HEX, tapCheck: vp.width <= 600 ? "header .theme-btn, header select, header #theme, header #language, .btn, .c-actions .btn, .copy-btn, .mode-btn, .pill-btn, .star-btn, .agent, .seg, .scene, .ext-details summary" : null });
        const extra = [];
        if (vp.width <= 600) {
          for (const selector of [".star-btn", ".agent", ".seg", ".scene", ".ext-details summary"]) {
            if (!(await page.locator(selector + ":visible").count())) extra.push("missing tap target " + selector);
          }
          const smallNav = await page.evaluate(() => [...document.querySelectorAll("header nav a")].filter(el => {
            const r = el.getBoundingClientRect();
            return r.width > 0 && (r.height < 40 || r.width < 36);
          }).map(el => `${el.textContent.trim()} ${Math.round(el.getBoundingClientRect().width)}x${Math.round(el.getBoundingClientRect().height)}`));
          if (smallNav.length) extra.push("small nav tap: " + smallNav.slice(0, 3).join(", "));
        }
        const trunc = await page.evaluate(() => {
          const hits = [];
          for (const el of document.querySelectorAll(".agent code, .win-title, .c-label")) {
            const r = el.getBoundingClientRect();
            if (r.width < 1 || r.height < 1) continue;
            if (el.scrollWidth > el.clientWidth + 2) hits.push(`${el.id || el.className || el.tagName}+${Math.round(el.scrollWidth - el.clientWidth)}px`);
          }
          return hits;
        });
        if (trunc.length) extra.push("truncated: " + trunc.slice(0, 3).join(", "));
        const svgContrast = await page.evaluate(() => {
          const parse = c => {
            const m = c && c.match(/rgba?\(([^)]+)\)/);
            if (!m) return null;
            const p = m[1].split(/[ ,/]+/).filter(Boolean).map(Number);
            return { r: p[0], g: p[1], b: p[2], a: p.length > 3 ? p[3] : 1 };
          };
          const blend = (top, bottom) => ({ r: top.r * top.a + bottom.r * (1 - top.a), g: top.g * top.a + bottom.g * (1 - top.a), b: top.b * top.a + bottom.b * (1 - top.a), a: 1 });
          const lum = c => { const f = v => { v /= 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; }; return 0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b); };
          const ratio = (a, b) => { const x = lum(a), y = lum(b); return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05); };
          const rootBg = parse(getComputedStyle(document.body).backgroundColor) || { r: 255, g: 255, b: 255, a: 1 };
          const fails = [];
          for (const t of document.querySelectorAll("svg.flow-svg text")) {
            const fg = parse(getComputedStyle(t).fill);
            const g = t.closest("g");
            let rect = null;
            if (g) {
              const tr = t.getBoundingClientRect();
              const cx = tr.left + tr.width / 2, cy = tr.top + tr.height / 2;
              for (const rc of [...g.querySelectorAll("rect")].reverse()) {
                const rr = rc.getBoundingClientRect();
                if (cx >= rr.left && cx <= rr.right && cy >= rr.top && cy <= rr.bottom) { rect = rc; break; }
              }
            }
            const rf = rect ? parse(getComputedStyle(rect).fill) : null;
            const bg = rf ? blend(rf, rootBg) : rootBg;
            if (fg && bg) {
              const r = ratio(blend(fg, bg), bg);
              if (r + 0.005 < 4.5) fails.push(`${t.id || t.textContent.trim()}:${r.toFixed(2)}`);
            }
          }
          return fails;
        });
        if (svgContrast.length) extra.push("svg contrast: " + svgContrast.slice(0, 3).join(", "));
        const docLang = await page.evaluate(() => document.documentElement.lang);
        if (docLang !== lang) extra.push(`html lang=${docLang}`);
        const dataTheme = await page.evaluate(() => document.documentElement.dataset.theme || "");
        if (dataTheme !== theme) extra.push(`data-theme=${dataTheme}`);
        const a11yState = await page.evaluate(() => ({
          navLabel: document.querySelector("header nav")?.getAttribute("aria-label") || "",
          themePressed: document.getElementById("theme")?.getAttribute("aria-pressed"),
          liveCopy: document.getElementById("copy-live-status")?.getAttribute("aria-live") || "",
        }));
        if (!a11yState.navLabel) extra.push("header nav missing aria-label");
        if (a11yState.themePressed !== String(theme === "dark")) extra.push(`theme aria-pressed=${a11yState.themePressed}`);
        if (a11yState.liveCopy !== "polite") extra.push("copy live region missing");
        const cmpA11y = await page.evaluate(() => {
          const region = document.getElementById("cmp-scroll");
          const hint = document.getElementById("cmp-scroll-hint");
          return { role: region?.getAttribute("role"), label: region?.getAttribute("aria-label"), describedBy: region?.getAttribute("aria-describedby"), hint: hint?.textContent.trim(), hintVisible: !!hint && getComputedStyle(hint).display !== "none", scrollable: !!region && region.scrollWidth > region.clientWidth + 1 };
        });
        if (cmpA11y.role !== "region" || cmpA11y.describedBy !== "cmp-scroll-hint") extra.push("comparison scroller missing region semantics");
        if (!cmpA11y.label || cmpA11y.label === cmpA11y.hint) extra.push("comparison aria-label duplicates scroll hint");
        if (cmpA11y.hintVisible !== cmpA11y.scrollable) extra.push(`comparison hint state mismatch (${cmpA11y.scrollable ? "needed" : "hidden"})`);
        if (!cmpA11y.hint) extra.push("comparison scroll hint empty");
        const hiddenReveal = await page.evaluate(() => [...document.querySelectorAll(".reveal")].filter(node => { const cs = getComputedStyle(node); return cs.opacity === "0" || cs.transform !== "none"; }).length);
        if (hiddenReveal) extra.push(`reduced-motion reveal hidden ${hiddenReveal}`);
        const headerRows = await page.evaluate(() => { const header = document.querySelector("header.top"); if (!header) return 0; const tops = [...header.querySelectorAll(".top-inner > *")].map(node => node.getBoundingClientRect().top); return tops.length && Math.max(...tops) - Math.min(...tops) > 20 ? 2 : 1; });
        if (vp.width >= 1152 && headerRows > 1) extra.push("header wrapped into multiple rows");
        if (vp.width <= 600) {
          await page.locator("#cmp-scroll").focus();
          if (!(await page.evaluate(() => document.activeElement?.id === "cmp-scroll"))) extra.push("comparison scroller not keyboard focusable");
        }
        if (SHOTS && lang === "en") { mkdirSync(SHOTS, { recursive: true }); await page.screenshot({ path: join(SHOTS, `site-${vp.name}-${theme}-${lang}.png`) }); }
        record({ target: "site", viewport: vp.name, theme, lang, ...m, paletteHits: [...m.paletteHits, ...srcHits], errors: [...errors], extra });
      }
      await context.close();
    }
  }
}

async function auditHeaderGeometry(browser, siteUrl) {
  for (const vp of HEADER_VIEWPORTS) {
    for (const theme of THEMES) {
      const context = await browser.newContext({ viewport: { width: vp.width, height: vp.height }, colorScheme: theme, reducedMotion: "reduce" });
      await context.route(/^https?:\/\/(?!127\.0\.0\.1)/, route => route.abort());
      for (const lang of SITE_LANGS) {
        const page = await context.newPage();
        await page.goto(`${siteUrl}/index.html?lang=${encodeURIComponent(lang)}`, { waitUntil: "load" });
        await page.waitForTimeout(80);
        await page.evaluate(() => { const count = document.querySelector(".star-count"); if (count) { count.hidden = false; count.textContent = "1.2k"; } });
        const result = await page.evaluate(() => {
          const header = document.querySelector("header.top");
          const inner = header?.querySelector(".top-inner");
          const actions = header?.querySelector(".top-actions");
          const nav = [...(header?.querySelectorAll("nav a") || [])];
          const brand = header?.querySelector(".brand");
          const brandLabel = brand?.querySelector("span:not(.brand-ver)");
          const badge = header?.querySelector(".brand-ver");
          const star = header?.querySelector(".star-btn");
          const rect = node => { const r = node?.getBoundingClientRect(); return r ? { left: r.left, right: r.right, top: r.top, height: r.height } : null; };
          const tops = [...(inner?.children || [])].map(node => node.getBoundingClientRect().top);
          const navRects = nav.map(rect);
          const navTops = navRects.filter(Boolean).map(r => r.top);
          const overlaps = (a, b) => a && b && a.left < b.right - 1 && a.right > b.left + 1 && a.top < b.top + b.height - 1 && a.top + a.height > b.top + 1;
          return { header: rect(header), inner: rect(inner), innerScroll: inner ? inner.scrollWidth <= inner.clientWidth + 1 : false, actions: rect(actions), nav: navRects, navTopSpread: navTops.length ? Math.max(...navTops) - Math.min(...navTops) : 0, brand: rect(brand), badge: rect(badge), star: rect(star), brandBadgeOverlap: overlaps(rect(brandLabel), rect(badge)), brandActionsOverlap: overlaps(rect(brand), rect(actions)), rows: tops.length ? Math.max(...tops) - Math.min(...tops) > 20 : false, viewport: innerWidth };
        });
        const extra = [];
        if (!result.innerScroll) extra.push("top-inner horizontal overflow");
        if (result.actions && (result.actions.left < -1 || result.actions.right > vp.width + 1)) extra.push("top-actions outside viewport");
        if (result.nav.some(r => !r || r.left < -1 || r.right > vp.width + 1)) extra.push("navigation link outside viewport");
        if (!result.brand || result.brand.height > 34) extra.push("brand wraps vertically");
        if (!result.badge || result.badge.height > 24 || result.brandBadgeOverlap) extra.push("brand version badge wraps or overlaps");
        if (result.brandActionsOverlap) extra.push("brand and actions overlap");
        if (vp.width >= 1024 && result.navTopSpread > 8) extra.push(`navigation links split across rows (${Math.round(result.navTopSpread)}px)`);
        if (vp.width >= 1121 && result.rows) extra.push("wide header wrapped");
        if (vp.width >= 768 && vp.width <= 1120) {
          if (result.header && result.header.height > 125) extra.push(`mid header too tall ${Math.round(result.header.height)}px`);
          if (result.navTopSpread > 8) extra.push(`mid navigation split ${Math.round(result.navTopSpread)}px`);
        }
        if (vp.width <= 600 && result.header && result.header.height > 240) extra.push(`mobile header too tall ${Math.round(result.header.height)}px`);
        if (extra.length) throw new Error(`${vp.name} ${theme} ${lang}: ${extra.join(", ")}`);
        await page.close();
      }
      await context.close();
    }
  }
}

async function readGateText(page) {
  return page.evaluate(() => {
    const card = document.getElementById("safety-kpis");
    return {
      safety: card ? card.textContent : "",
      banner: document.getElementById("gate-banner")?.textContent || "",
      live: document.getElementById("live-pill")?.textContent || "",
    };
  });
}

async function auditDashboard(browser, gw) {
  const res = await fetch(`${gw.base}/dashboard`);
  const html = await res.text();
  const headerIssues = [];
  for (const [k, v] of [["x-content-type-options", "nosniff"], ["x-frame-options", "DENY"], ["cache-control", "no-store"], ["referrer-policy", "no-referrer"]]) {
    if (res.headers.get(k) !== v) headerIssues.push(`${k}=${res.headers.get(k)}`);
  }
  if (!/default-src 'none'/.test(res.headers.get("content-security-policy") || "")) headerIssues.push("csp");
  if (/<(script|link)[^>]+(src|href)=["']?https?:/i.test(html)) headerIssues.push("external asset reference");
  const srcHits = sourcePaletteHits(html);
  const status = await (await fetch(`${gw.base}/api/status`)).text();
  const quota = await (await fetch(`${gw.base}/api/quota`)).json();
  for (const report of [JSON.parse(status), quota]) {
    if (!Number.isSafeInteger(report.ledger_storage?.active_bytes)) headerIssues.push("missing ledger storage");
  }
  console.log("ledger_storage", JSON.stringify(quota.ledger_storage));
  if (/sk-audit-(primary|backup)-never-leak/.test(status)) headerIssues.push("api key leaked in /api/status");

  for (const vp of VIEWPORTS) {
    for (const theme of THEMES) {
      for (const lang of DASH_LANGS) {
        const context = await browser.newContext({ viewport: { width: vp.width, height: vp.height }, colorScheme: theme, reducedMotion: "reduce", locale: lang });
        await context.addInitScript(([t, l]) => { try { localStorage.setItem("magpie.dashboard.theme", t); localStorage.setItem("magpie.dashboard.lang", l); } catch {} }, [theme, lang]);
        const page = await context.newPage();
        const errors = [];
        page.on("pageerror", e => errors.push("pageerror: " + e.message));
        page.on("console", m => { if (m.type() === "error" && !/Failed to load resource/.test(m.text())) errors.push("console: " + m.text()); });
        page.on("response", r => { if (r.status() >= 400) errors.push(`http ${r.status()}: ${r.url().slice(gw.base.length)}`); });
        await page.goto(`${gw.base}/dashboard`, { waitUntil: "load" });
        // Wait for the first status + quota render (providers card and trace rows).
        await page.waitForFunction(() => !document.getElementById("pool-card").classList.contains("hidden") && document.querySelectorAll("#trace-body tr").length > 1, null, { timeout: 8000 }).catch(() => errors.push("timeout waiting for live data"));
        const extra = [...headerIssues];
        // Token + quota clarity: the dashboard must render the seeded numbers, not blanks.
        const body = await page.evaluate(() => document.body.innerText);
        for (const needle of ["deepseek-backup", "opus-pool", "laptop", "refactor-auth-42"]) if (!body.includes(needle)) extra.push(`missing ${needle}`);
        if (!body.includes(XSS_A) || !body.includes(XSS_B)) extra.push("hostile names not rendered as literal text");
        const m = await page.evaluate(IN_PAGE, { forbidden: FORBIDDEN_HEX, tapCheck: vp.width <= 600 ? "header button, header a.btn, #gate-cmds button" : null });
        // Pause/Resume reflection (once per viewport/theme pair is enough; run on the first language).
        if (lang === "en") {
          writeFileSync(gw.gatePath, "paused 1");
          const paused = await page.waitForFunction(() => /PAUSED/.test(document.getElementById("live-pill")?.textContent || "") && document.getElementById("gate-banner")?.classList.contains("paused"), null, { timeout: 9000 }).then(() => true).catch(() => false);
          if (!paused) extra.push("pause not reflected in header/banner");
          const panelPaused = await page.evaluate(() => document.getElementById("gate-state")?.dataset.gate === "paused");
          if (!panelPaused) extra.push("pause not reflected in Safety Controls panel");
          if (SHOTS) await page.screenshot({ path: join(SHOTS, `dashboard-${vp.name}-${theme}-paused.png`) });
          const pausedMetrics = await page.evaluate(IN_PAGE, { forbidden: FORBIDDEN_HEX, tapCheck: null });
          if (pausedMetrics.overflow) extra.push(`paused overflow ${pausedMetrics.overflow}px`);
          if (pausedMetrics.contrast.length) extra.push(`paused contrast ${pausedMetrics.contrast.map(c => c.sel + ":" + c.ratio).slice(0, 3).join(",")}`);
          const bannerVisible = await page.evaluate(() => { const b = document.getElementById("gate-banner"); const r = b.getBoundingClientRect(); return r.height > 0 && r.top < innerHeight; });
          if (!bannerVisible) extra.push("pause banner not visible above the fold");
          writeFileSync(gw.gatePath, "active 2");
          const resumed = await page.waitForFunction(() => document.getElementById("live-pill")?.textContent === "LIVE" && !document.getElementById("gate-banner")?.textContent, null, { timeout: 9000 }).then(() => true).catch(() => false);
          if (!resumed) extra.push("resume not reflected in header/banner");
          const panelActive = await page.evaluate(() => document.getElementById("gate-state")?.dataset.gate === "active");
          if (!panelActive) extra.push("resume not reflected in Safety Controls panel");
        }
        if (SHOTS) { mkdirSync(SHOTS, { recursive: true }); await page.screenshot({ path: join(SHOTS, `dashboard-${vp.name}-${theme}-${lang}.png`), fullPage: true }); }
        // Read-only kill-switch: copy buttons must be visible, 44px on mobile, and give feedback.
        if (lang === "en") {
          const cmd = await page.evaluate(() => ({
            visible: !document.getElementById("gate-cmds")?.classList.contains("hidden"),
            pause: document.getElementById("gate-pause-cmd")?.textContent || "",
            resume: document.getElementById("gate-resume-cmd")?.textContent || "",
          }));
          if (!cmd.visible) extra.push("gate commands hidden");
          if (!/paused %s/.test(cmd.pause) || !/active %s/.test(cmd.resume)) extra.push("gate commands wrong");
          await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: gw.base }).catch(() => {});
          const safetySummary = page.locator("#safety-drawer > summary");
          if (await safetySummary.count() && (await page.locator("#safety-drawer").getAttribute("open")) === null) {
            await safetySummary.click({ timeout: 3000 });
          }
          const gateSummary = page.locator("#gate-cmds summary");
          if (await gateSummary.count() && (await page.locator("#gate-cmds").getAttribute("open")) === null) {
            await gateSummary.click({ timeout: 3000 });
          }
          const copyBtn = page.locator('button[data-copy="gate-pause-cmd"]');
          if (await copyBtn.count()) {
            await copyBtn.click({ timeout: 3000 });
            const fb = await page.waitForFunction(() => document.getElementById("copy-status")?.textContent.trim().length > 0, null, { timeout: 2000 }).then(() => true).catch(() => false);
            if (!fb) extra.push("copy gave no feedback");
            const clip = await page.evaluate(() => navigator.clipboard.readText().catch(() => null));
            if (clip !== null && clip !== cmd.pause) extra.push("clipboard does not match pause command");
          } else extra.push("no copy button");
        }
        record({ target: "dashboard", viewport: vp.name, theme, lang, ...m, paletteHits: [...m.paletteHits, ...srcHits], errors, extra });
        await context.close();
      }
    }
  }
}

// Malformed / hostile JSON from /api/status, /api/quota and SSE must never throw, print NaN/Infinity,
// or inject markup. Routes are intercepted so every field the dashboard formats gets a bad value.
const BAD = ["bad", null, undefined, NaN, Infinity, -Infinity, {}, [], "NaN", "", true, -5, 1e308];
function malformedFixtures(i) {
  const v = k => BAD[(i + k) % BAD.length];
  const xss = k => (k % 2 ? XSS_A : XSS_B);
  const usage = k => ({ input_tokens: v(k), output_tokens: v(k + 1), total_tokens: v(k + 2), cache_read_tokens: v(k + 3), cache_write_tokens: v(k + 4), cost_usd: v(k + 5), requests: "NaN", client_requests: v(k + 6), failovers: v(k + 7), status_429: v(k + 8), status_503: v(k + 9), unpriced_requests: v(k + 10) });
  const budget = k => ({ name: xss(k), scope: xss(k + 1), unit: k % 2 ? "USD" : "tokens", used_percent: "bad", used: "oops", limit: null, reset_in_seconds: v(k) });
  const status = {
    gate: k => k, config: { max_identical_requests: v(1), duplicate_window_ms: v(2), max_task_requests: "NaN", max_attempts: {}, retries: [] },
    current_provider: xss(1), current_upstream: v(3), failover_count: v(4),
    providers: [{ name: xss(1), protocol: xss(2), enabled: true, auth: "oauth", base_url: v(5), oauth: { provider: xss(3), plan: xss(4), status: xss(5), import_source: xss(6), expires_in_seconds: "bad", expires_at_unix_s: {}, refresh_health: { state: "degraded", last_error_code: xss(7) } } }, "junk", null, 7],
    groups: [{ name: xss(2), strategy: xss(3), targets: [{ provider: xss(1), spec: xss(4) }, null, "x"] }, { name: "g2", targets: "notarray" }],
    failovers: [{ time_unix_ms: "bad", reason: xss(1), from: v(1), to: {}, provider_from: xss(2), group: xss(3) }, null],
    tasks: [{ id: xss(1), requests_used_percent: "bad", requests: { used: "oops", limit: null }, input_bytes: { used: NaN, limit: "x" }, input_bytes_used_percent: Infinity, total_tokens: "NaN", cost_usd: "bad" }, { id: "t2", requests: "str", input_bytes: [] }],
    cooldowns: [{ key: xss(1), until_unix_ms: "bad", remaining_seconds: "x" }, { key: xss(2), remaining_seconds: 30 }, null],
    budgets: [budget(1), budget(2), "junk"],
    usage_ledger: { by_auth: { subscription: usage(1), api_key: usage(2), [xss(1)]: usage(3) }, by_provider: { [xss(1)]: usage(4) } },
    extensions: { mcp_servers: [{ name: xss(1), transport: xss(2), enabled: true, clients: "claude", visible_clients: {} }, null], plugins: [{ name: xss(1), status: "enabled", package: xss(2), version: xss(3) }], plugin_routes: [{ model: xss(1), gateway: xss(2), key_required: true }] },
  };
  const quota = {
    totals: { ...usage(5), upstream_attempts: "bad", client_requests: null },
    cache: { saved_usd: "bad", hit_rate_pct: "NaN" },
    burn_rate: { samples: "bad", observed_seconds: {}, usd_per_hour: Infinity, tokens_per_minute: "x", estimated_daily_limit_eta_seconds: "soon", window_minutes: [] },
    alerts: [{ severity: xss(1), message: xss(2), used_percent: "bad" }, null],
    by_auth: { api_key: usage(6) }, by_provider: { [xss(2)]: usage(7), ok: usage(8) }, by_model: { [xss(1)]: usage(9), [xss(2)]: "junk" }, by_client: "notobject",
    budgets: [budget(3), budget(4)],
    upstream_quotas: [{ ok: true, provider: xss(1), group: xss(2), used_percent: "bad", remaining: "oops", unit: xss(3), used: "x", limit: null }, { ok: true, provider: "p", group: "g", used: 30, limit: 120 }],
    rate_limits: [{ provider: xss(1), window: xss(2), used_percent: "bad", remaining: "oops", limit: null, reset_in_seconds: "x", unit: "requests" }, { provider: "p", window: "tokens", remaining: 40, limit: 200 }],
  };
  const sse = [{ seq: 1, time_unix_ms: "bad", status: "bad", provider: xss(1), routed_model: xss(2), request_model: xss(1), client: xss(2), account: xss(1), flags: "notarray", ttfb_ms: "x", duration_ms: {}, input_tokens: "NaN", output_tokens: null, cache_read_tokens: [], cost_usd: "bad", reason: xss(1) }, { seq: 2, status: 503, flags: [xss(1), "failover"], failover_from: xss(2), failover_reason: xss(1) }, "junk", null, [1, 2]];
  return { status, quota, sse };
}

async function auditMalformed(browser, gw) {
  const gates = ["paused", "open", "active", "bogus", null];
  for (const vp of [VIEWPORTS[0], VIEWPORTS[3]]) {
    for (const theme of THEMES) {
      for (let i = 0; i < gates.length; i++) {
        const fx = malformedFixtures(i);
        fx.status.gate = gates[i];
        fx.status.ledger_storage = {
          active_bytes: 1024, rollup_bytes: 4096, rollup_days: 12,
          backup_used: i === 1 || i === 4, rotation_pending: i === 2 || i === 4, unreadable: i === 3,
          backup_degraded: i === 4, skipped_lines: i === 4 ? 2 : 0,
        };
        const context = await browser.newContext({ viewport: { width: vp.width, height: vp.height }, colorScheme: theme, reducedMotion: "reduce" });
        await context.addInitScript(t => { try { localStorage.setItem("magpie.dashboard.theme", t); localStorage.setItem("magpie.dashboard.lang", "en"); } catch {} }, theme);
        await context.route(/\/api\/status/, r => r.fulfill({ contentType: "application/json", body: JSON.stringify(fx.status) }));
        await context.route(/\/api\/quota/, r => r.fulfill({ contentType: "application/json", body: JSON.stringify(fx.quota) }));
        await context.route(/\/api\/events/, r => r.fulfill({ contentType: "text/event-stream", body: fx.sse.map(row => `event: request\ndata: ${JSON.stringify(row)}\n\n`).join("") + "event: request\ndata: {not json\n\n" }));
        const page = await context.newPage();
        const errors = [];
        page.on("pageerror", e => errors.push("pageerror: " + e.message));
        page.on("console", m => { if (m.type() === "error" && !/Failed to load resource/.test(m.text())) errors.push("console: " + m.text()); });
        await page.goto(`${gw.base}/dashboard`, { waitUntil: "load" });
        await page.waitForTimeout(1200);
        const safetySummary = page.locator("#safety-drawer > summary");
        if (await safetySummary.count() && (await page.locator("#safety-drawer").getAttribute("open")) === null) {
          await safetySummary.click({ timeout: 3000 });
        }
        const extra = [];
        const health = await page.locator("#storage-health").innerText();
        if (i === 4 && (!health.includes("Backup missing or damaged") || health.includes("Healthy"))) extra.push("backup warning missing");
        const expected = ["Healthy", "Using backup", "Rotation pending", "Read failed", "Skipped lines"];
        if (!health.includes(expected[i]) || health.includes("quota --offline --json") !== (i !== 0)) extra.push("storage warning mismatch");
        // refresh() runs inside Promise.allSettled, which swallows render exceptions; call the
        // renderers directly so a TypeError (e.g. "pct.toFixed is not a function") is reported.
        for (const fn of ["renderQuota", "renderStatusPanels", "renderTraces", "renderCooldowns"]) {
          const thrown = await page.evaluate(name => { try { globalThis[name](); return null; } catch (e) { return `${name}: ${e && e.name}: ${e && e.message}`; } }, fn);
          if (thrown) errors.push("render threw " + thrown);
        }
        const state = await page.evaluate(() => ({
          text: document.body.innerText,
          windows: document.querySelectorAll("#windows .bar-row").length,
          budgets: document.querySelectorAll("#budgets .bar-row").length,
          tasks: document.querySelectorAll("#tasks .task-item").length,
          kpis: document.querySelectorAll("#kpis .kpi").length,
          safety: document.querySelectorAll("#safety-kpis .kpi").length,
          traces: document.querySelectorAll("#trace-body tr").length,
          widths: [...document.querySelectorAll(".meter>span")].map(e => e.style.width),
        }));
        if (/\bNaN\b|Infinity|undefined|\[object Object\]/.test(state.text)) extra.push("renders NaN/Infinity/undefined/[object Object]: " + (state.text.match(/.{0,30}(\bNaN\b|Infinity|undefined|\[object Object\]).{0,30}/) || [""])[0].replace(/\s+/g, " "));
        if (state.windows < 4) extra.push(`quota rows ${state.windows}/4`);
        if (state.budgets < 2) extra.push(`budget rows ${state.budgets}/2`);
        if (state.tasks < 2) extra.push(`task rows ${state.tasks}/2`);
        if (state.kpis !== 4 || state.safety !== 5) extra.push(`kpis ${state.kpis} safety ${state.safety}`);
        if (state.traces < 1) extra.push("trace table empty");
        const badW = state.widths.filter(w => !/^(\d+(\.\d+)?)%$/.test(w) || parseFloat(w) > 100);
        if (badW.length) extra.push("bad meter widths " + badW.slice(0, 3).join(","));
        if (!state.text.includes(XSS_A) || !state.text.includes(XSS_B)) extra.push("hostile names not shown as text");
        const m = await page.evaluate(IN_PAGE, { forbidden: FORBIDDEN_HEX, tapCheck: null });
        record({ target: "malformed", viewport: vp.name, theme, lang: String(gates[i]), ...m, errors, extra });
        await context.close();
      }
    }
  }
}

async function auditSiteInteractions(browser, siteUrl) {
  for (const vp of [{ name: "1440x900", width: 1440, height: 900 }, { name: "1024x768", width: 1024, height: 768 }]) {
    for (const theme of THEMES) {
      const context = await browser.newContext({ viewport: { width: vp.width, height: vp.height }, colorScheme: theme, reducedMotion: "reduce" });
      await context.route(/^https?:\/\/(?!127\.0\.0\.1)/, route => route.abort());
      await context.grantPermissions(["clipboard-read", "clipboard-write"], { origin: siteUrl }).catch(() => {});
      await context.addInitScript(t => { try { localStorage.setItem("magpie.theme", t); localStorage.setItem("magpie.stars.v1", JSON.stringify({ count: 1234, ts: Date.now() })); } catch {} }, theme);
      const page = await context.newPage();
      const errors = [];
      page.on("pageerror", e => errors.push("pageerror: " + e.message));
      page.on("console", m => { if (m.type() === "error" && !/net::ERR_FAILED|ERR_BLOCKED|Failed to load resource/.test(m.text())) errors.push("console: " + m.text()); });
      await page.goto(`${siteUrl}/index.html?lang=en`, { waitUntil: "load" });
      await page.waitForTimeout(100);
      const extra = [];

      // 1. Theme toggle flips data-theme, aria-pressed, and themed brand image
      await page.click("#theme");
      const flipped = await page.evaluate(() => ({
        theme: document.documentElement.dataset.theme,
        pressed: document.getElementById("theme")?.getAttribute("aria-pressed"),
        mark: document.querySelector(".brand img")?.getAttribute("src"),
      }));
      const expectTheme = theme === "dark" ? "light" : "dark";
      if (flipped.theme !== expectTheme || flipped.pressed !== String(expectTheme === "dark")) extra.push(`theme toggle failed (${JSON.stringify(flipped)})`);
      if (flipped.mark !== (expectTheme === "dark" ? "mark-dark.svg" : "mark.svg")) extra.push(`themed mark mismatch (${flipped.mark})`);
      await page.click("#theme");

      // 2. Language switching across zh-CN, de, ja, back to en
      for (const lang of ["zh-CN", "de", "ja", "en"]) {
        await page.selectOption("#language", lang);
        const docLang = await page.evaluate(() => document.documentElement.lang);
        if (docLang !== lang) extra.push(`language switch to ${lang} failed (got ${docLang})`);
      }

      // 3. Interactive console: 429 failover, 503 no-replay, 4-row loop log non-clipping, pause contrast
      await page.click("#c-sim429");
      await page.waitForTimeout(60);
      if ((await page.locator("#p-badge-0").textContent()) !== "429") extra.push("429 simulation did not mark primary 429");
      await page.click("#c-sim503");
      await page.waitForTimeout(60);
      if ((await page.locator("#p-badge-0").textContent()) !== "503" || (await page.locator("#p-badge-1").textContent()) !== "0 REQ") extra.push("503 no-replay state mismatch");

      // 3b. Simulate loop x4 must render all 4 entries (400/400/400/200) without clipping the 4th row
      await page.click("#c-reset");
      await page.click("#c-loop");
      await page.waitForTimeout(80);
      const loopLog = await page.evaluate(() => {
        const log = document.getElementById("c-log");
        const box = log.getBoundingClientRect();
        const codes = [...log.querySelectorAll(".code")].map(n => n.textContent.trim());
        const lastBottom = log.lastElementChild ? log.lastElementChild.getBoundingClientRect().bottom : 0;
        return {
          codes,
          clientHeight: log.clientHeight,
          scrollHeight: log.scrollHeight,
          overflowY: getComputedStyle(log).overflowY,
          bottomClip: Math.round((lastBottom - box.bottom) * 100) / 100,
        };
      });
      if (loopLog.codes.join(",") !== "400,400,400,200") extra.push(`loop log codes mismatch (${loopLog.codes.join(",")})`);
      if (loopLog.scrollHeight > loopLog.clientHeight + 1 || loopLog.bottomClip > 0.5) extra.push(`loop log clipped (${loopLog.scrollHeight}>${loopLog.clientHeight}, bottom+${loopLog.bottomClip}px)`);
      if (loopLog.overflowY === "hidden") extra.push("loop log overflow-y must not be hidden");

      // 3c. Pause state: .win-dimmable readable/interactive text must stay >= 4.5:1 (with ancestor opacity/filter compositing)
      await page.click("#c-pause");
      await page.waitForTimeout(80);
      if (!(await page.evaluate(() => document.getElementById("live-demo")?.classList.contains("is-paused")))) extra.push("pause toggle did not engage stage");
      const pausedMetrics = await page.evaluate(IN_PAGE, { forbidden: FORBIDDEN_HEX, tapCheck: null });
      const dimmableCheck = await page.evaluate(() => {
        const dim = document.querySelector(".win-dimmable");
        let accOpacity = dim ? 1 : 0;
        let maxGray = 0;
        for (let n = dim; n; n = n.parentElement) {
          const cs = getComputedStyle(n);
          accOpacity *= Math.max(0, Math.min(1, Number(cs.opacity)));
          const gm = cs.filter && cs.filter.match(/grayscale\(([^)]+)\)/);
          if (gm) {
            const raw = gm[1].trim();
            const gv = raw.endsWith("%") ? parseFloat(raw) / 100 : parseFloat(raw);
            if (Number.isFinite(gv)) maxGray = Math.max(maxGray, gv);
          }
        }
        const chip = document.querySelector(".pause-chip");
        const chipCs = chip ? getComputedStyle(chip) : null;
        const parse = c => {
          const m = c && c.match(/rgba?\(([^)]+)\)/);
          if (!m) return null;
          const p = m[1].split(/[ ,/]+/).filter(Boolean).map(Number);
          return { r: p[0], g: p[1], b: p[2], a: p.length > 3 ? p[3] : 1 };
        };
        const lum = c => { const f = v => { v /= 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; }; return 0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b); };
        const ratio = (a, b) => { const x = lum(a), y = lum(b); return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05); };
        const chipRatio = chipCs ? ratio(parse(chipCs.color), parse(chipCs.backgroundColor)) : 0;
        return { opacity: Math.round(accOpacity * 1000) / 1000, maxGray, chipRatio: Math.round(chipRatio * 100) / 100 };
      });
      if (!pausedMetrics.stageChecked || pausedMetrics.stageChecked < 15) extra.push(`paused simulator text skipped (stageChecked=${pausedMetrics.stageChecked})`);
      if (dimmableCheck.opacity < 0.99) extra.push(`paused .win-dimmable dimmed via ancestor opacity=${dimmableCheck.opacity}`);
      if (dimmableCheck.maxGray > 0.01) extra.push(`paused .win-dimmable grayscaled via ancestor filter=${dimmableCheck.maxGray}`);
      if (dimmableCheck.chipRatio < 4.5) extra.push(`pause-chip contrast ${dimmableCheck.chipRatio}<4.5`);
      if (pausedMetrics.contrast.length) extra.push(`paused contrast fails: ${pausedMetrics.contrast.map(c => c.sel + ":" + c.ratio).slice(0, 3).join(",")}`);
      await page.click("#c-reset");

      // 4. Copy button feedback + aria-live status
      if (await page.locator("#copy:visible").count()) {
        await page.click("#copy");
        await page.waitForTimeout(60);
        const liveText = await page.evaluate(() => document.getElementById("copy-live-status")?.textContent.trim() || "");
        if (!liveText) extra.push("copy button did not update aria-live status");
      }

      // 5. Keyboard navigation: WAI-ARIA tablist (ArrowLeft / Home / End) & Escape on open <details>
      await page.locator("#tab-desktop").focus();
      await page.keyboard.press("ArrowLeft");
      const tabAfterArrow = await page.evaluate(() => ({
        activeId: document.activeElement?.id,
        phoneSel: document.getElementById("tab-phone")?.getAttribute("aria-selected"),
        phoneTab: document.getElementById("tab-phone")?.tabIndex,
        deskTab: document.getElementById("tab-desktop")?.tabIndex,
      }));
      if (tabAfterArrow.activeId !== "tab-phone" || tabAfterArrow.phoneSel !== "true" || tabAfterArrow.phoneTab !== 0 || tabAfterArrow.deskTab !== -1) {
        extra.push(`tablist keyboard mismatch (${JSON.stringify(tabAfterArrow)})`);
      }
      await page.keyboard.press("End");
      if ((await page.evaluate(() => document.activeElement?.id)) !== "tab-desktop") extra.push("tablist End key failed");

      await page.locator("#mcp-more-actions summary").click();
      await page.locator("#copy-mcp-status").focus();
      await page.keyboard.press("Escape");
      const escState = await page.evaluate(() => ({
        open: document.getElementById("mcp-more-actions")?.open,
        focusTag: document.activeElement?.tagName,
      }));
      if (escState.open !== false || escState.focusTag !== "SUMMARY") extra.push(`Escape details close failed (${JSON.stringify(escState)})`);

      record({ target: "site", viewport: vp.name, theme, lang: "ux", ...pausedMetrics, errors, extra });
      await context.close();
    }
  }
}

async function main() {
  if (!SITE_ONLY && !existsSync(BIN)) throw new Error(`magpie-rust binary not found at ${BIN}; run cargo build --release --locked first`);
  const { chromium } = loadPlaywright();
  const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROME_PATH });
  cleanups.push(() => browser.close());
  const siteUrl = await startSiteServer();
  await auditSite(browser, siteUrl);
  await auditHeaderGeometry(browser, siteUrl);
  await auditSiteInteractions(browser, siteUrl);
  if (!SITE_ONLY) {
    const gw = await startGateway();
    await auditDashboard(browser, gw);
    await auditMalformed(browser, gw);
  }
  const sum = target => {
    const rows = results.filter(r => r.target === target);
    return {
      cases: rows.length,
      overflow: rows.filter(r => r.overflow).length,
      contrast: rows.reduce((n, r) => n + r.contrast.length, 0),
      errors: rows.reduce((n, r) => n + r.errors.length, 0),
      palette: rows.reduce((n, r) => n + r.paletteHits.length, 0),
      xss: rows.filter(r => r.xss || r.injectedNodes).length,
      taps: rows.reduce((n, r) => n + r.taps.length, 0),
      extra: rows.reduce((n, r) => n + (r.extra || []).length, 0),
      failed: rows.filter(r => r.overflow || r.contrast.length || r.errors.length || r.paletteHits.length || r.xss || r.injectedNodes || r.taps.length || (r.extra || []).length).length,
    };
  };
  const summary = { site: sum("site"), dashboard: sum("dashboard"), malformed: sum("malformed") };
  console.log("\nSUMMARY " + JSON.stringify(summary));
  if (JSON_OUT) writeFileSync(JSON_OUT, JSON.stringify({ summary, results }, null, 2));
  const failed = summary.site.failed + summary.dashboard.failed + summary.malformed.failed;
  console.log(failed ? `RESULT: ${failed} failing case(s)` : `RESULT: 100% PASS (${results.length} cases)`);
  return failed;
}

let code = 1;
try {
  const failed = await main();
  code = failed && !REPORT_ONLY ? 1 : 0;
} catch (e) {
  console.error(e);
  code = 2;
} finally {
  await cleanupAll();
}
process.exit(code);
