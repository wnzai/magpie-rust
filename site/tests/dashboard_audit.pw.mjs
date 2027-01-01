// NODE_PATH (or PLAYWRIGHT_MODULE) must resolve Playwright. Set MAGPIE_BIN and an
// existing, empty AUDIT_HOME. Optionally set AUDIT_OUTPUT for screenshots/metrics,
// AUDIT_BASELINE=1 for the old build, and PLAYWRIGHT_CHROMIUM_EXECUTABLE for a cached Chromium.
import assert from "node:assert/strict";
import { spawn, execFileSync } from "node:child_process";
import { once } from "node:events";
import { mkdirSync, readdirSync, realpathSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { isAbsolute, join, relative, resolve, sep } from "node:path";
import { createInterface } from "node:readline";

const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_MODULE || "playwright");
const { MAGPIE_BIN, AUDIT_HOME, AUDIT_OUTPUT, PLAYWRIGHT_CHROMIUM_EXECUTABLE } = process.env;
const baseline = process.env.AUDIT_BASELINE === "1";
assert(MAGPIE_BIN && AUDIT_HOME);
const home = realpathSync(AUDIT_HOME);
assert.equal(readdirSync(home).length, 0, "Use an empty, disposable AUDIT_HOME");
const bin = resolve(MAGPIE_BIN);
const excluded = /^(?:MAGPIE_|CODEX_HOME$|CLAUDE_CONFIG_DIR$|XDG_CONFIG_HOME$|OPENCODE_CONFIG(?:_DIR)?$|GEMINI_(?:CLI_HOME|CONFIG_DIR)$|(?:NO|ALL|HTTP|HTTPS)_PROXY$|HOME$|USERPROFILE$|APPDATA$|LOCALAPPDATA$)/i;
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !excluded.test(k)));
Object.assign(env, {HOME: home, USERPROFILE: home, APPDATA: join(home, "AppData", "Roaming"), LOCALAPPDATA: join(home, "AppData", "Local"), MAGPIE_RUST_LISTEN: "127.0.0.1:0"});
const args = ["--home", home];
const cli = (...cmd) => execFileSync(bin, [...args, ...cmd], {env, timeout: 15000, encoding: "utf8"});
const paths = JSON.parse(cli("doctor", "--clients-only", "--json")).client_paths;
assert(Object.keys(paths).length);
for (const file of Object.values(paths)) {
  const rel = relative(home, file);
  assert(rel && rel !== ".." && !rel.startsWith(".." + sep) && !isAbsolute(rel), `Non-isolated client: ${file}`);
}
if (AUDIT_OUTPUT) mkdirSync(AUDIT_OUTPUT, {recursive: true});
const screenshot = async (page, name) => {
  if (AUDIT_OUTPUT) await page.screenshot({path: join(AUDIT_OUTPUT, name + ".png"), fullPage: true});
};
const secret = "run24-private-fixture";
const key = "fixture-upstream-key";
let release;
const held = new Promise(r => {release = r});
let slowEntered;
const slow = new Promise(r => {slowEntered = r});
let upstreamError;
const mock = createServer(async (req, res) => {
  try {
    const chunks = [];
    for await (const part of req) chunks.push(part);
    const body = JSON.parse(Buffer.concat(chunks).toString() || "{}");
    if (req.url === "/limited/v1/chat/completions") {
      res.writeHead(429, {"Content-Type": "application/json", "Retry-After": "300"});
      return res.end(JSON.stringify({error:{message:"exhausted your capacity on this model"}}));
    }
    assert.equal(req.url, "/v1/chat/completions");
    const text = body.messages[0].content;
    if (text === "hold me") {
      slowEntered();
      await held;
    } else {
      assert(!text.includes(secret));
      if (text.startsWith("hide ")) assert(text.includes("{{"));
    }
    res.writeHead(200, {"Content-Type":"application/json"});
    res.end(JSON.stringify({id:"mock",object:"chat.completion",model:"echo",choices:[{message:{role:"assistant",content:text},finish_reason:"stop"}],usage:{prompt_tokens:10,completion_tokens:5,total_tokens:15}}));
  } catch (error) {
    upstreamError = error;
    res.writeHead(500).end();
  }
});
let browser, gw, exited;
const results = [];
try {
  mock.listen(0, "127.0.0.1");
  await once(mock, "listening");
  const origin = `http://127.0.0.1:${mock.address().port}`;
  const config = join(home, ".config", "magpie-rust");
  mkdirSync(config, {recursive: true});
  const provider = (name, fields = {}) => ({name, protocol:"openai", base_url:origin, models:["echo"], ...fields});
  writeFileSync(join(config, "magpie.json"), JSON.stringify({
    schema_version:1,
    providers:{
      limited:provider("limited", {base_url:origin + "/limited", api_key:key, priority:1}),
      backup:provider("backup", {api_key:key, quota_limit:100, quota_reset:"daily", priority:2}),
      subscription:provider("subscription", {auth:"oauth", oauth:{provider:"codex", access_token:"fixture-oauth-token", account_id:"fixture-oauth-account", plan:"plus", import_source:"codex", expires_at_unix_s:Math.floor(Date.now()/1000)+86400}}),
      passthrough:provider("passthrough", {auth:"passthrough"}),
    },
    groups:{audit:{name:"audit", targets:[{provider:"limited",model:"echo"},{provider:"backup",model:"echo"}]}},
    plugin_routes:{"fixture/echo":{gateway:origin, key_env:"MAGPIE_PLUGIN_FIXTURE_KEY"}},
  }), {mode:0o600});
  cli("mcp", "add", "fixture-tools", "--url", origin + "/mcp", "--client", "codex");
  const gate = join(home, "magpie-rust.gate");
  writeFileSync(gate, "active 1\n", {mode:0o600});
  gw = spawn(bin, [...args, "serve", "--listen", "127.0.0.1:0", "--control-dir", home, "--privacy", "--privacy-literal", secret, "--max-task-requests", "1"], {env, stdio:["ignore", "ignore", "pipe"]});
  exited = new Promise(r => gw.once("close", r));
  const addr = await new Promise((ok, fail) => {
    const timer = setTimeout(() => fail(Error("Gateway did not listen")), 15000);
    const drain = createInterface({input:gw.stderr});
    let last = "";
    gw.once("error", error => {clearTimeout(timer); fail(error)});
    gw.once("close", () => {clearTimeout(timer); fail(Error("Gateway exited: " + last))});
    drain.on("line", line => {
      last = line;
      try {
        const event = JSON.parse(line);
        if (event.event === "listening") {clearTimeout(timer); ok(event.address)}
      } catch {}
    });
  });
  assert.match(addr, /^127\.0\.0\.1:[1-9]\d*$/);
  const url = `http://${addr}`;
  const post = (model, text, task) => fetch(url + "/v1/chat/completions", {
    method:"POST", signal:AbortSignal.timeout(45000),
    headers:{"Content-Type":"application/json", "user-agent":"Codex", ...(task ? {"X-Magpie-Task-Id":task} : {})},
    body:JSON.stringify({model,messages:[{role:"user",content:text}]}),
  });
  const checked = async (req, expectedStatus) => {
    const res = await req;
    const body = await res.text();
    assert.equal(res.status, expectedStatus, upstreamError?.stack || body);
    return JSON.parse(body);
  };
  const first = await checked(post("group/audit", "hide " + secret, "fixture-task"), 200);
  assert.equal(first.choices[0].message.content, "hide " + secret);
  await checked(post("backup/echo", "budget rejection", "fixture-task"), 400);
  if (!baseline) {
    const secretTask = await checked(post("backup/echo", "hide " + secret, secret), 200);
    assert.equal(secretTask.choices[0].message.content, "hide " + secret);
    const secretBlocked = await checked(post("backup/echo", "secret task budget rejection", secret), 400);
    assert.equal(secretBlocked.error?.reason, "task_requests_exceeded");
  }
  const status = await checked(fetch(url + "/api/status?flush=true"), 200);
  assert(status.failovers.some(x => x.provider_from === "limited" && x.provider_to === "backup"));
  assert(status.cooldowns.some(x => x.provider === "limited" && x.reason === "http_429" && x.model === "echo" && x.remaining_seconds > 0));
  assert(status.privacy.enabled && status.privacy.redacted_count >= 1 && status.privacy.restored_count >= 1);
  assert(status.budgets.some(x => x.name === "backup" && x.limit === 100));
  for (const value of [secret, key, "fixture-oauth-token", "fixture-oauth-account", "MAGPIE_PLUGIN_FIXTURE_KEY"]) assert(!JSON.stringify(status).includes(value));
  if (!baseline) {
    const eventsJson = await checked(fetch(url + "/api/events?limit=20"), 200);
    assert(!JSON.stringify(eventsJson).includes(secret), "/api/events leaked secret task id");
    const csvResp = await fetch(url + "/api/quota?window=today&format=csv");
    assert.equal(csvResp.status, 200);
    assert(!(await csvResp.text()).includes(secret), "/api/quota CSV leaked secret");
  }
  browser = await chromium.launch({executablePath: PLAYWRIGHT_CHROMIUM_EXECUTABLE});
  for (const [width, height] of [[1440,900],[1024,768],[390,844],[320,660]]) {
    for (const locale of ["en-US","zh-CN"]) for (const colorScheme of ["light","dark"]) {
      const page = await browser.newPage({viewport:{width,height}, colorScheme, locale});
      const errors = [];
      page.on("console", msg => {if (["warning", "error"].includes(msg.type())) errors.push(msg.text())});
      page.on("pageerror", error => errors.push(error.message));
      await page.goto(url + "/dashboard");
      await page.waitForSelector(baseline ? '#gate-state[data-gate="active"]' : "#guard-bar .guard-pill");
      await page.waitForSelector("#trace-body tr");
      await page.waitForSelector("#kpis .kpi");
      assert.equal(await page.locator("html").getAttribute("lang"), locale === "en-US" ? "en" : locale);
      assert.equal(await page.locator("html").getAttribute("data-theme"), colorScheme);
      if (!baseline) {
        const contains = async (locator, en, zh) => assert((await page.locator(locator).textContent()).includes(locale === "en-US" ? en : zh), locator);
        await contains('#providers [data-provider="subscription"]', "Subscription OAuth", "订阅 OAuth");
        await contains('#providers [data-provider="backup"]', "Key configured", "密钥已配置");
        await contains('#providers [data-provider="passthrough"]', "Client credentials", "透传客户端凭据");
        await contains('#providers [data-provider="limited"]', "Partial cooldown", "部分冷却");
        await contains("#cooldowns", "Rate limit (429) · Model: echo", "限流 (429) · 模型: echo");
        await contains("#guard-bar", "Privacy redaction", "隐私脱敏");
        await contains("#guard-bar", "MiB", "MiB");
        await contains("#plugin-list", "fixture/echo", "fixture/echo");
        assert((await page.locator("#tasks").textContent()).includes("{{TOKEN_"), "#tasks missing redacted task placeholder");
        assert(!(await page.content()).includes(secret), "dashboard DOM leaked secret");
        assert.equal(await page.locator("#safety-drawer").getAttribute("open"), null);
        assert.equal(await page.locator("#gate-cmds").getAttribute("open"), null);
      }
      await screenshot(page, `${locale === "en-US" ? "" : "zh-"}${width}-${colorScheme}`);
      const stats = await measure(page);
      if (!baseline) assert(stats.tallestTrace < 140, `Trace became a column of stacked characters: ${stats.tallestTrace}px`);
      if (!baseline) {
        await page.locator("#safety-drawer > summary").press("Enter");
        assert.equal(await page.locator("#safety-drawer").getAttribute("open"), "");
        await page.waitForSelector('#gate-state[data-gate="active"]');
        const contains = async (locator, en, zh) => assert((await page.locator(locator).textContent()).includes(locale === "en-US" ? en : zh), locator);
        await contains("#safety-kpis", "Privacy redaction", "隐私脱敏");
        await contains("#safety-kpis", "MiB", "MiB");
        await page.locator("#gate-cmds summary").press("Enter");
        assert.equal(await page.locator("#gate-cmds").getAttribute("open"), "");
        const opened = await measure(page);
        stats.text = Math.min(stats.text, opened.text);
        stats.control = Math.min(stats.control, opened.control);
        stats.overflow = Math.max(stats.overflow, opened.overflow);
        stats.small = Math.max(stats.small, opened.small);
        stats.clipped = Math.max(stats.clipped, opened.clipped);
        await page.locator("#gate-cmds summary").press("Enter");
        await page.locator("#safety-drawer > summary").press("Enter");
      }
      const checkbox = page.locator("#err-only");
      if (!baseline) {
        await page.locator('#trace-filter button[data-filter="errors"]').click();
        assert(await checkbox.isChecked());
        assert.equal(await page.locator('#trace-filter button[aria-pressed="true"]').count(), 1);
        assert.equal(await page.locator('#trace-filter button[aria-pressed="true"]').getAttribute("data-filter"), "errors");
        await page.locator('#trace-filter button[data-filter="all"]').click();
        assert(!(await checkbox.isChecked()));
        assert.equal(await page.locator('#trace-filter button[aria-pressed="true"]').count(), 1);
        assert.equal(await page.locator('#trace-filter button[aria-pressed="true"]').getAttribute("data-filter"), "all");
      }
      await page.locator("label:has(#err-only) span").click();
      assert(await checkbox.isChecked());
      if (!baseline) {
        assert.equal(await page.locator('#trace-filter button[aria-pressed="true"]').count(), 1);
        assert.equal(await page.locator('#trace-filter button[aria-pressed="true"]').getAttribute("data-filter"), "errors");
      }
      await checkbox.press("Space");
      assert(!(await checkbox.isChecked()));
      if (!baseline) {
        assert.equal(await page.locator('#trace-filter button[aria-pressed="true"]').count(), 1);
        assert.equal(await page.locator('#trace-filter button[aria-pressed="true"]').getAttribute("data-filter"), "all");
      }
      await page.keyboard.press("Tab");
      stats.focus = await page.evaluate(() => {
        const target = document.activeElement;
        const css = getComputedStyle(target);
        return target.matches(":focus-visible") && css.outlineStyle !== "none" && parseFloat(css.outlineWidth) >= 2;
      });
      if (width === 320 && colorScheme === "dark" && locale === "en-US") {
        const inFlight = checked(post("backup/echo", "hold me"), 200);
        // Attach a handler immediately, including on a failing audit path.
        inFlight.catch(() => {});
        await Promise.race([slow, inFlight.then(() => {throw Error("Slow request returned before the fixture was released")})]);
        await page.waitForSelector('#flight-count[data-count="1"]');
        const live = await checked(fetch(url + "/api/status"), 200);
        const slots = await page.locator("#flight-detail span").allTextContents();
        assert.equal(slots.length, 2);
        assert.deepEqual(live.in_flight_breakdown.by_provider, {backup:1});
        const [client] = Object.keys(live.in_flight_breakdown.by_client);
        assert(client && slots[0].includes("backup") && slots[1].includes(client));
        await screenshot(page, "active");
        release();
        await inFlight;
        await page.waitForSelector('#flight-count[data-count="0"]');
        if (!baseline) {
          const tool = page.locator('[data-ext-client="codex"]');
          await tool.press("Enter");
          assert(await tool.evaluate(el => el === document.activeElement));
          const refreshed = page.waitForResponse(r => r.url().endsWith("/api/status"));
          await refreshed;
          await page.waitForFunction(() => document.querySelector('[data-ext-client="codex"][aria-pressed="true"]') === document.activeElement);
          await page.evaluate(() => {
            const originalFetch = window.fetch.bind(window);
            window.fetch = (...args) => window.auditOffline ? Promise.reject(Error("offline")) : originalFetch(...args);
            window.auditOffline = true;
          });
          await page.locator("#refresh-btn").click();
          await page.waitForSelector("#retry:visible");
          assert(await page.locator("#kpis .kpi").count());
          await screenshot(page, "offline");
          await page.evaluate(() => {window.auditOffline = false});
          await page.waitForSelector("#retry", {state:"hidden"});
          // Exercise the read-only page against a real on-disk gate transition.
          await page.locator("#safety-drawer > summary").press("Enter");
          for (const [index, mode] of ["paused", "open", "active"].entries()) {
            writeFileSync(gate, `${mode} ${index+2}\n`);
            await page.waitForSelector(`#gate-state[data-gate="${mode}"]`);
            if (mode !== "active") {
              await checked(post("backup/echo", "blocked by gate"), 503);
              if (mode === "paused") {
                await screenshot(page, "paused");
                const paused = await measure(page);
                stats.text = Math.min(stats.text, paused.text);
                stats.overflow = Math.max(stats.overflow, paused.overflow);
              }
            }
          }
          await page.locator("#safety-drawer > summary").press("Enter");
        }
      }
      results.push({width, locale, colorScheme, ...stats, errors});
      await page.close();
    }
  }
} finally {
  release();
  if (browser) await browser.close();
  if (gw && gw.exitCode === null && gw.signalCode === null) gw.kill();
  if (exited) await exited;
  mock.closeAllConnections();
  mock.close();
  if (AUDIT_OUTPUT) writeFileSync(join(AUDIT_OUTPUT, "metrics.json"), JSON.stringify(results, null, 2) + "\n");
}
assert.equal(results.length, 16);
console.table(results);
if (!baseline) for (const r of results) {
  assert(r.overflow === 0 && r.text >= 4.5 && r.control >= 4.5 && !r.small && !r.clipped && r.focus && !r.errors.length, JSON.stringify(r));
}

function measure(page) {
  return page.evaluate(() => {
    function rgb(color) { return color.match(/[\d.]+/g).map(Number); }
    function blend([r,g,b,a=1], back) { return back.map((x,i) => x*(1-a)+[r,g,b][i]*a); }
    function bg(el) {
      if (!el) return [255,255,255];
      const color = rgb(getComputedStyle(el).backgroundColor);
      return color.length === 3 ? color : blend(color,bg(el.parentElement));
    }
    const lum = color => color.reduce((sum,x,i) => sum + [0.2126,0.7152,0.0722][i] * (x/255 <= 0.04045 ? x/255/12.92 : ((x/255+0.055)/1.055)**2.4), 0.05);
    const ratio = (a,b) => Math.max(lum(a)/lum(b),lum(b)/lum(a));
    let text = 99, control = 99, small = 0, clipped = 0, minHit = Infinity;
    for (const el of document.body.querySelectorAll("*")) {
      const {width,height} = el.getBoundingClientRect();
      if (!width || !height || !el.checkVisibility({checkVisibilityCSS:true})) continue;
      const css = getComputedStyle(el), back = bg(el);
      if ([...el.childNodes].some(n => n.nodeType === Node.TEXT_NODE && n.textContent.trim())) {
        const fg = blend(rgb(css.color),back);
        text = Math.min(text, ratio(blend([...fg,Number(css.opacity)],back),back));
      }
      if (!el.matches("button,a,input,summary")) continue;
      const target = el.closest("label") || el;
      const hit = target.getBoundingClientRect();
      minHit = Math.min(minHit, hit.width, hit.height);
      if (hit.width < 44 || hit.height < 44) small++;
      if ((target.clientWidth && target.scrollWidth > target.clientWidth+1) || (target.clientHeight && target.scrollHeight > target.clientHeight+1)) clipped++;
      const rail = el.matches(".seg button:not(.on)") ? el.parentElement : el;
      const outside = bg(rail.parentElement), style = getComputedStyle(rail), inside = bg(rail);
      control = Math.min(control, Math.max(ratio(inside,outside), parseFloat(style.borderWidth) ? ratio(blend(rgb(style.borderColor),outside),outside) : 1));
    }
    const box = document.querySelector("#err-only");
    if (box.offsetWidth > 22 || box.offsetHeight > 22 || !box.closest("label")) small++;
    const tallestTrace = Math.max(0,...Array.from(document.querySelectorAll("#trace-body tr"), tr => tr.getBoundingClientRect().height));
    return {text, control, small, minHit, clipped, tallestTrace, overflow:Math.max(document.documentElement.scrollWidth, document.body.scrollWidth)-innerWidth};
  });
}
