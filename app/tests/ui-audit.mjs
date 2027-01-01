// Automated UI regression guard for Magpie-Rust website (`site/`) and Web Dashboard (`app/ui/dist`).
// Checks 4 viewports (1440x900, 1024x768, 390x844, 320x568) x light/dark x en/zh-CN for:
// - zero horizontal overflow (scrollWidth <= clientWidth)
// - zero WCAG AA contrast violations (>= 4.5:1 normal, >= 3.0:1 large)
// - zero console/page errors or broken local assets
// - zero forbidden warm/brown legacy palette hexes (#F4EFE6, #14110E)
// - zero synthetic PII leaks in rendered DOM
// - 100% i18n key parity on `site/index.html` + `site/languages.js` across all 8 languages
import { createServer } from "node:http";
import { cpSync, existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { extname, join, resolve } from "node:path";
import { tmpdir } from "node:os";
import vm from "node:vm";
import { IN_PAGE_AUDIT } from "./page-audit.mjs";
import puppeteer from "puppeteer-core";
import { runningMock } from "./mock-status.js";

const APP_DIR = resolve(".");
const REPO = resolve("..");
const DIST = resolve("ui/dist");

const CHROME = [
  process.env.CHROME,
  "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
  "/usr/bin/google-chrome",
  "/usr/bin/chromium",
  "/usr/bin/chromium-browser",
].find((p) => p && existsSync(p));
if (!CHROME) throw new Error("Chrome/Chromium not found; set CHROME");
if (!existsSync(join(DIST, "index.html"))) {
  throw new Error(`Built dashboard not found at ${DIST}; run 'npm run build' first`);
}

const MIME = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".gif": "image/gif",
  ".ico": "image/x-icon",
  ".webmanifest": "application/manifest+json",
  ".json": "application/json",
};

const FORBIDDEN_HEXES = ["#F4EFE6", "#14110E", "#F7F3EA", "#1A1612"];
const SYNTHETIC_PII = [
  "SECRET_ACCESS_TOKEN_999",
  "SECRET_REFRESH_TOKEN_888",
  "acct_secret_org_444",
  "secret-owner@example.invalid",
  "sk-synthetic-inline-777",
  "sk-ext-argv-secret-666",
  "/Users/synthetic-private/plugin-dir",
  "RAW_PROBE_HINT_SECRET_555",
];

// 1. Static check: 100% i18n key parity on site/ across all 8 languages + forbidden palette check
function checkSiteStaticGuards() {
  const errors = [];
  const html = readFileSync(join(REPO, "site/index.html"), "utf8");
  const js = readFileSync(join(REPO, "site/languages.js"), "utf8");
  const dashTokens = readFileSync(join(APP_DIR, "ui/src/tokens.css"), "utf8");
  const dashCss = readFileSync(join(APP_DIR, "ui/src/style.css"), "utf8");
  const builtinDash = readFileSync(join(REPO, "src/dashboard_html.rs"), "utf8");

  for (const hex of FORBIDDEN_HEXES) {
    if (html.toUpperCase().includes(hex)) errors.push(`site/index.html contains forbidden palette hex ${hex}`);
    if (dashTokens.toUpperCase().includes(hex)) errors.push(`app/ui/src/tokens.css contains forbidden palette hex ${hex}`);
    if (dashCss.toUpperCase().includes(hex)) errors.push(`app/ui/src/style.css contains forbidden palette hex ${hex}`);
    if (builtinDash.toUpperCase().includes(hex)) errors.push(`src/dashboard_html.rs contains forbidden palette hex ${hex}`);
  }

  const keys = [...new Set([...html.matchAll(/data-i18n(?:-rich)?="([^"]+)"/g)].map((m) => m[1]))];
  const idx = js.indexOf("const RELEASE_TAG_URL");
  if (idx === -1) throw new Error("Could not locate RELEASE_TAG_URL marker in site/languages.js");
  const sandbox = {};
  vm.runInNewContext(js.slice(0, idx) + "\nglobalThis.__T = translations;", sandbox);
  const T = sandbox.__T;
  const expectedLangs = ["en", "zh-CN", "zh-TW", "ja", "ko", "es", "de", "fr"];
  for (const lang of expectedLangs) {
    if (!T[lang]) {
      errors.push(`site/languages.js missing language '${lang}'`);
      continue;
    }
    const missing = keys.filter((k) => !(k in T[lang]) || String(T[lang][k]).trim() === "");
    if (missing.length) {
      errors.push(`site/languages.js '${lang}' missing keys: ${missing.join(", ")}`);
    }
  }
  return { errors, keyCount: keys.length };
}

function startStaticServer(rootDir) {
  const srv = createServer((req, res) => {
    const pathname = decodeURIComponent(new URL(req.url, "http://127.0.0.1").pathname);
    const rel = pathname === "/" ? "/index.html" : pathname;
    const file = join(rootDir, rel);
    if (!file.startsWith(rootDir) || !existsSync(file)) {
      res.writeHead(404).end("not found");
      return;
    }
    res.writeHead(200, { "content-type": MIME[extname(file)] || "application/octet-stream" });
    res.end(readFileSync(file));
  });
  return new Promise((ok) => srv.listen(0, "127.0.0.1", () => ok(srv)));
}

function assembleSite() {
  const dir = mkdtempSync(join(tmpdir(), "magpie-site-audit-"));
  for (const f of ["index.html", "languages.js", "site.webmanifest"]) {
    cpSync(join(REPO, "site", f), join(dir, f));
  }
  const shots = join(REPO, "docs/screenshots");
  for (const f of [
    "phone-light.png", "phone-dark.png", "phone-offline.png",
    "app-dashboard-light.png", "app-dashboard-dark.png",
    "app-dashboard-zh-light.png", "app-dashboard-zh-dark.png",
    "app-dashboard-ja-light.png", "app-dashboard-ja-dark.png",
    "app-wizard-light.png", "demo-light.gif", "demo-dark.gif",
  ]) {
    if (existsSync(join(shots, f))) cpSync(join(shots, f), join(dir, f));
  }
  const assets = join(REPO, "assets");
  for (const [src, dst] of [
    ["social-preview.png", "social-preview.png"],
    ["favicon.ico", "favicon.ico"],
    ["brand/mark.svg", "mark.svg"],
    ["brand/mark-dark.svg", "mark-dark.svg"],
    ["brand/mark-small.svg", "mark-small.svg"],
    ["brand/mark-small-dark.svg", "mark-small-dark.svg"],
    ["showcase-light.svg", "showcase-light.svg"],
    ["showcase-dark.svg", "showcase-dark.svg"],
    ["brand/mark-180.png", "apple-touch-icon.png"],
    ["brand/mark-192.png", "icon-192.png"],
    ["brand/mark-512.png", "icon-512.png"],
  ]) {
    if (existsSync(join(assets, src))) cpSync(join(assets, src), join(dir, dst));
  }
  return dir;
}

const VIEWPORTS = [
  { name: "1440x900", width: 1440, height: 900 },
  { name: "1024x768", width: 1024, height: 768 },
  { name: "390x844", width: 390, height: 844 },
  { name: "320x568", width: 320, height: 568 },
];

const nowS = Math.floor(Date.now() / 1000);
const dashboardAuditMock = {
  ...runningMock,
  status: {
    ...runningMock.status,
    usage_ledger: {
      ...runningMock.status.usage_ledger,
      by_auth: {
        subscription: { requests: 120, input_tokens: 830000, output_tokens: 40200, cost_usd: 0, unpriced_requests: 120 },
        api_key: { requests: 64, input_tokens: 282000, output_tokens: 12100, cost_usd: 1.22 },
      },
    },
    providers: [
      {
        name: "codex-oauth",
        protocol: "openai-responses",
        auth: "oauth",
        base_url: "https://chatgpt.com/backend-api/codex",
        enabled: true,
        api_key_configured: true,
        api_key: SYNTHETIC_PII[4],
        oauth: {
          provider: "codex",
          configured: true,
          status: "valid",
          has_refresh_token: true,
          expires_at_unix_s: nowS + 7200,
          expired: false,
          plan: "plus",
          access_token: SYNTHETIC_PII[0],
          refresh_token: SYNTHETIC_PII[1],
          account_id: SYNTHETIC_PII[2],
          email: SYNTHETIC_PII[3],
        },
      },
      {
        name: "claude-oauth",
        protocol: "anthropic",
        auth: "oauth",
        base_url: "https://api.anthropic.com",
        enabled: true,
        api_key_configured: true,
        oauth: {
          provider: "claude",
          configured: true,
          status: "expiring_soon",
          has_refresh_token: true,
          expires_at_unix_s: nowS + 180,
          expired: false,
          plan: "max",
          refresh_health: { state: "degraded", last_error_code: "temporarily_unavailable", failure_count: 1 },
        },
      },
      {
        name: "gemini-oauth",
        protocol: "openai",
        auth: "oauth",
        base_url: "https://generativelanguage.googleapis.com",
        enabled: true,
        api_key_configured: true,
        oauth: {
          provider: "gemini",
          configured: true,
          status: "expired",
          has_refresh_token: false,
          expires_at_unix_s: nowS - 600,
          expired: true,
          plan: null,
          refresh_health: { state: "relogin_required", last_error_code: "invalid_grant", failure_count: 2 },
        },
      },
      ...runningMock.status.providers.slice(1),
    ],
    groups: [
      {
        name: "sub-hybrid",
        strategy: "failover",
        targets: [
          { provider: "codex-oauth", model: "gpt-5.3-codex", spec: "codex-oauth/gpt-5.3-codex" },
          { provider: "openai", model: "gpt-5.5", spec: "openai/gpt-5.5" },
          { provider: "deepseek", model: "deepseek-v4", spec: "deepseek/deepseek-v4" },
        ],
      },
      ...runningMock.status.groups.slice(1),
    ],
  },
  update: {
    current_version: "0.11.0",
    latest_version: "0.11.1",
    update_available: true,
    status: "update_available",
    cached: true,
    auto_check: true,
    skipped_version: null,
    dismissed_version: null,
    release_url: "https://github.com/wnzai/magpie-rust/releases/tag/v0.11.1",
    install_method: "homebrew",
    upgrade_command: "brew update && brew upgrade wnzai/tap/magpie-rust",
  },
  extensions: {
    ...structuredClone(runningMock.extensions),
    mcp: {
      ...structuredClone(runningMock.extensions.mcp),
      mcp_add_plugin_supported: true,
      servers: runningMock.extensions.mcp.servers.map((s) => ({
        ...s,
        argv: ["/usr/local/bin/server", `--key=${SYNTHETIC_PII[5]}`],
      })),
    },
    plugin_host: {
      ...structuredClone(runningMock.extensions.plugin_host),
      plugins: runningMock.extensions.plugin_host.plugins.map((p) => ({
        ...p,
        path: SYNTHETIC_PII[6],
        providers: [{ provider: "demo", importable: true, importFrom: "文".repeat(600), methods: [
          { index: 0, type: "api", label: "Zen 免费访问（密钥填 public）", prompts: [{ key: "key", type: "password", message: "API Key" }] },
          { index: 1, type: "oauth", label: "OAuth".repeat(50), prompts: [] },
        ] }],
      })),
    },
    probes: {
      ...structuredClone(runningMock.extensions.probes),
      "search-http": {
        name: "search-http",
        state: "error",
        why: "exited",
        detail: "plugin_changed",
        hint: SYNTHETIC_PII[7],
        protocol: null,
        list_ms: 19,
        tools: 0,
        clients: {},
      },
    },
  },
};

const staticCheck = checkSiteStaticGuards();
const failures = [...staticCheck.errors];

const siteDir = assembleSite();
const siteSrv = await startStaticServer(siteDir);
const appSrv = await startStaticServer(DIST);
const siteUrl = `http://127.0.0.1:${siteSrv.address().port}/`;
const appUrl = `http://127.0.0.1:${appSrv.address().port}/`;

const browser = await puppeteer.launch({ executablePath: CHROME, headless: true, args: ["--no-sandbox", "--hide-scrollbars"] });
let siteMinContrast = 21;
let dashMinContrast = 21;
let totalChecks = 0;

try {
  // Audit Website
  for (const vp of VIEWPORTS) {
    for (const theme of ["light", "dark"]) {
      for (const lang of ["en", "zh-CN"]) {
        totalChecks += 1;
        const page = await browser.newPage();
        const errs = [];
        await page.setRequestInterception(true);
        page.on("request", (req) => {
          if (req.url().startsWith("https://api.github.com/")) {
            req.respond({
              status: 200,
              headers: { "access-control-allow-origin": "*" },
              contentType: "application/json",
              body: JSON.stringify({ stargazers_count: 128 }),
            });
          } else {
            req.continue();
          }
        });
        page.on("pageerror", (e) => errs.push(e.message));
        page.on("console", (m) => m.type() === "error" && errs.push(m.text()));
        page.on("response", (r) => { if (r.status() >= 400 && r.url().startsWith("http://127.0.0.1")) errs.push(`${r.status()} ${r.url()}`); });
        await page.setViewport({ width: vp.width, height: vp.height });
        await page.emulateMediaFeatures([
          { name: "prefers-color-scheme", value: theme },
          { name: "prefers-reduced-motion", value: "reduce" },
        ]);
        await page.goto(`${siteUrl}?lang=${lang}`, { waitUntil: "networkidle0" });
        await page.evaluate((t) => {
          document.documentElement.dataset.theme = t;
          for (const el of document.querySelectorAll(".reveal")) el.classList.add("in");
        }, theme);
        const res = await page.evaluate(IN_PAGE_AUDIT);
        siteMinContrast = Math.min(siteMinContrast, res.minContrast);
        const label = `site[${vp.name} ${theme} ${lang}]`;
        if (res.docOverflow) failures.push(`${label}: horizontal overflow (+${res.overflowPx}px)`);
        if (res.contrastFailures.length) failures.push(`${label}: ${res.contrastFailures.length} contrast failures (e.g. ${JSON.stringify(res.contrastFailures[0])})`);
        if (errs.length) failures.push(`${label}: console/network errors: ${errs.join("; ")}`);
        await page.close();
      }
    }
  }

  // Verify sticky header does not overlap section headings on nav anchor clicks (1440px single-row & 1024px wrapped nav)
  for (const vp of [VIEWPORTS[0], VIEWPORTS[1]]) {
    for (const lang of ["en", "zh-CN"]) {
      totalChecks += 1;
      const page = await browser.newPage();
      await page.setRequestInterception(true);
      page.on("request", (req) => {
        if (req.url().startsWith("https://api.github.com/")) {
          req.respond({ status: 200, headers: { "access-control-allow-origin": "*" }, contentType: "application/json", body: JSON.stringify({ stargazers_count: 128 }) });
        } else {
          req.continue();
        }
      });
      await page.setViewport({ width: vp.width, height: vp.height });
      await page.emulateMediaFeatures([{ name: "prefers-reduced-motion", value: "reduce" }]);
      await page.goto(`${siteUrl}?lang=${lang}`, { waitUntil: "networkidle0" });
      await page.evaluate(() => {
        for (const el of document.querySelectorAll(".reveal")) el.classList.add("in");
      });
      const hrefs = await page.$$eval('header.top nav a[href^="#"]', (as) => as.map((a) => a.getAttribute("href")));
      for (const href of hrefs) {
        await page.click(`header.top nav a[href="${href}"]`);
        await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
        const clearance = await page.evaluate((hash) => {
          const header = document.querySelector("header.top");
          const target = document.querySelector(hash);
          if (!header || !target) return { ok: false, reason: "missing element" };
          const hRect = header.getBoundingClientRect();
          const heading = target.querySelector("h2, .metric-kicker") || target;
          const tRect = heading.getBoundingClientRect();
          const sticky = getComputedStyle(header).position === "sticky";
          return {
            ok: !sticky || tRect.top >= hRect.bottom - 1,
            headerBottom: Math.round(hRect.bottom),
            headingTop: Math.round(tRect.top),
            sticky,
          };
        }, href);
        if (!clearance.ok) {
          failures.push(`site-anchor[${vp.name} ${lang} ${href}]: heading top ${clearance.headingTop}px overlaps sticky header bottom ${clearance.headerBottom}px`);
        }
      }
      await page.close();
    }
  }

  // Audit Web Dashboard (Dashboard + Providers + Plugins + Settings tabs)
  for (const vp of VIEWPORTS) {
    for (const theme of ["light", "dark"]) {
      for (const lang of ["en", "zh-CN"]) {
        for (const tab of ["dashboard", "providers", "plugins", "settings"]) {
          totalChecks += 1;
          const page = await browser.newPage();
          const errs = [];
          page.on("pageerror", (e) => errs.push(e.message));
          page.on("console", (m) => m.type() === "error" && errs.push(m.text()));
          page.on("response", (r) => { if (r.status() >= 400) errs.push(`${r.status()} ${r.url()}`); });
          await page.setViewport({ width: vp.width, height: vp.height });
          await page.emulateMediaFeatures([
            { name: "prefers-color-scheme", value: theme },
            { name: "prefers-reduced-motion", value: "reduce" },
          ]);
          await page.evaluateOnNewDocument((m) => { window.__MAGPIE_RUST_MOCK__ = m; }, dashboardAuditMock);
          await page.goto(`${appUrl}?lang=${lang}&tab=${tab}`, { waitUntil: "networkidle0" });
          await page.waitForSelector("main > *");
          const res = await page.evaluate(IN_PAGE_AUDIT);
          dashMinContrast = Math.min(dashMinContrast, res.minContrast);
          const label = `dashboard[${tab} ${vp.name} ${theme} ${lang}]`;
          if (res.docOverflow) failures.push(`${label}: horizontal overflow (+${res.overflowPx}px)`);
          if (res.contrastFailures.length) failures.push(`${label}: ${res.contrastFailures.length} contrast failures (e.g. ${JSON.stringify(res.contrastFailures[0])})`);
          if (errs.length) failures.push(`${label}: console/network errors: ${errs.join("; ")}`);
          for (const secret of SYNTHETIC_PII) {
            if (res.text.includes(secret) || res.html.includes(secret)) {
              failures.push(`${label}: PII leaked (${secret})`);
            }
          }
          if (tab === "providers" && vp.width <= 390) {
            await page.click('[data-edit-provider="ollama"]');
            await page.waitForSelector(".provider-editor");
            const editor = await page.evaluate(IN_PAGE_AUDIT);
            if (editor.docOverflow) failures.push(`${label} editor: horizontal overflow (+${editor.overflowPx}px)`);
            if (editor.contrastFailures.length) failures.push(`${label} editor: ${JSON.stringify(editor.contrastFailures[0])}`);
            if (await page.$eval('.provider-editor input[type="password"]', field => field.value !== "")) {
              failures.push(`${label} editor: prefilled key`);
            }
          }
          await page.close();
        }
      }
    }
  }
  // Audit Extensions post-probe operability across ALL 8 languages × light/dark × narrow/min viewports
  const EXT_PROBE_VIEWPORTS = [
    { name: "760x560", width: 760, height: 560 },
    { name: "390x844", width: 390, height: 844 },
    { name: "320x568", width: 320, height: 568 },
  ];
  const ALL_LANGS = ["en", "zh-CN", "zh-TW", "ja", "ko", "es", "de", "fr"];
  for (const vp of EXT_PROBE_VIEWPORTS) {
    for (const theme of ["light", "dark"]) {
      for (const lang of ALL_LANGS) {
        totalChecks += 1;
        const page = await browser.newPage();
        const errs = [];
        page.on("pageerror", (e) => errs.push(e.message));
        page.on("console", (m) => m.type() === "error" && errs.push(m.text()));
        await page.setViewport({ width: vp.width, height: vp.height });
        await page.emulateMediaFeatures([
          { name: "prefers-color-scheme", value: theme },
          { name: "prefers-reduced-motion", value: "reduce" },
        ]);
        await page.evaluateOnNewDocument((m) => { window.__MAGPIE_RUST_MOCK__ = m; }, dashboardAuditMock);
        await page.goto(`${appUrl}?lang=${lang}&tab=extensions&static=1`, { waitUntil: "networkidle0" });
        await page.waitForSelector('[data-ext-probe-server="docs-local"]');
        await page.click('[data-ext-probe-server="docs-local"]');
        await page.waitForSelector('[data-server="docs-local"] [data-testid="ext-probe-result"]');
        await page.click('[data-ext-probe-server="search-http"]');
        await page.waitForSelector('[data-server="search-http"] [data-testid="ext-probe-detail"]');
        const res = await page.evaluate(IN_PAGE_AUDIT);
        dashMinContrast = Math.min(dashMinContrast, res.minContrast);
        const clipped = await page.evaluate((vw) => {
          const bad = [];
          for (const rail of document.querySelectorAll('[data-testid="mcp-backends"] .seg-scroll, [data-testid="plugin-host"] .seg-scroll, [data-testid="plugin-install-drawer"] .seg-scroll')) {
            const rr = rail.getBoundingClientRect();
            if (rr.width === 0 && rr.height === 0) continue;
            if (rr.left < -1 || rr.right > vw + 1) {
              bad.push({ text: "seg-scroll", left: Math.round(rr.left), right: Math.round(rr.right), vw });
            }
            const active = rail.querySelector(".seg-btn.on");
            if (active) {
              const ar = active.getBoundingClientRect();
              if (ar.left < rr.left - 1 || ar.right > rr.right + 1 || ar.left < -1 || ar.right > vw + 1) {
                bad.push({
                  text: `active:${active.textContent?.trim()}`,
                  left: Math.round(ar.left),
                  right: Math.round(ar.right),
                  railLeft: Math.round(rr.left),
                  railRight: Math.round(rr.right),
                  vw,
                });
              }
            }
          }
          for (const btn of document.querySelectorAll('[data-testid="mcp-backends"] button, [data-testid="plugin-host"] button')) {
            const r = btn.getBoundingClientRect();
            if (r.width === 0 && r.height === 0) continue;
            if (btn.closest(".seg-scroll")) {
              if (btn.clientWidth && btn.scrollWidth > btn.clientWidth + 1) {
                bad.push({ text: btn.textContent?.trim(), scrollWidth: btn.scrollWidth, clientWidth: btn.clientWidth, vw });
              }
              continue;
            }
            if (r.left < -1 || r.right > vw + 1) {
              bad.push({ text: btn.textContent?.trim(), left: Math.round(r.left), right: Math.round(r.right), vw });
            }
          }
          return bad;
        }, vp.width);
        // Verify clicking the tail button (OpenWork) inside .seg-scroll keeps it visible inside the rail (no bounce to scrollLeft=0)
        const tailClipped = await page.evaluate((vw) => {
          const rail = document.querySelector('[data-testid="mcp-backends"] .seg-scroll');
          const tail = rail?.querySelector('[data-ext-client="openwork"]');
          if (!rail || !tail) return null;
          rail.scrollLeft = rail.scrollWidth;
          tail.click();
          const railAfter = document.querySelector('[data-testid="mcp-backends"] .seg-scroll');
          const activeAfter = railAfter?.querySelector('[data-ext-client="openwork"].on');
          if (!railAfter || !activeAfter) return { reason: "missing-active-openwork" };
          const rr = railAfter.getBoundingClientRect();
          const ar = activeAfter.getBoundingClientRect();
          if (ar.left < rr.left - 1 || ar.right > rr.right + 1 || ar.left < -1 || ar.right > vw + 1) {
            return {
              text: "openwork-after-click",
              scrollLeft: Math.round(railAfter.scrollLeft),
              left: Math.round(ar.left),
              right: Math.round(ar.right),
              railLeft: Math.round(rr.left),
              railRight: Math.round(rr.right),
              vw,
            };
          }
          return null;
        }, vp.width);
        if (tailClipped) clipped.push(tailClipped);
        const label = `extensions-probed[${vp.name} ${theme} ${lang}]`;
        await page.click('[data-plugin-config-toggle="calc"]');
        await page.waitForSelector(".plugin-cfg-form");
        await page.click('[data-plugin-login="calc"]');
        await page.waitForSelector(".plugin-auth[open]");
        for (const choice of [0, 1, 2]) {
          await page.click(`.plugin-method input[value="${choice}"]`);
          const auth = await page.evaluate(IN_PAGE_AUDIT, true);
          dashMinContrast = Math.min(dashMinContrast, auth.minContrast);
          const overflow = await page.evaluate(() => [".plugin-auth", ".plugin-cfg-form"].some(sel => {
            const el = document.querySelector(sel);
            return el.scrollWidth > el.clientWidth + 1;
          }));
          if (auth.docOverflow || overflow) failures.push(`${label} method ${choice}: form overflow`);
          if (auth.contrastFailures.length) failures.push(`${label} method ${choice}: ${JSON.stringify(auth.contrastFailures[0])}`);
          if (SYNTHETIC_PII.some(secret => auth.html.includes(secret) || auth.text.includes(secret))) failures.push(`${label}: login PII leak`);
        }
        if (res.docOverflow) failures.push(`${label}: horizontal overflow (+${res.overflowPx}px)`);
        if (clipped.length) failures.push(`${label}: clipped buttons (${JSON.stringify(clipped[0])})`);
        if (res.contrastFailures.length) failures.push(`${label}: ${res.contrastFailures.length} contrast failures (e.g. ${JSON.stringify(res.contrastFailures[0])})`);
        if (errs.length) failures.push(`${label}: console errors: ${errs.join("; ")}`);
        if (res.text.includes(SYNTHETIC_PII[7]) || res.html.includes(SYNTHETIC_PII[7])) {
          failures.push(`${label}: leaked raw probe hint`);
        }
        await page.close();
      }
    }
  }
} finally {
  await browser.close();
  siteSrv.close();
  appSrv.close();
  rmSync(siteDir, { recursive: true, force: true });
}

if (failures.length) {
  console.error(`UI audit FAILED (${failures.length} issue(s)):\n` + failures.map((f) => `  - ${f}`).join("\n"));
  process.exit(1);
}

console.log(
  `UI audit PASSED (${totalChecks} browser matrix runs, ${staticCheck.keyCount} site i18n keys × 8 langs): ` +
  `0 overflows, 0 console errors, 0 PII leaks, site min contrast ${siteMinContrast}:1, dashboard min contrast ${dashMinContrast}:1.`
);
