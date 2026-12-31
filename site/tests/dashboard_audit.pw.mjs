// NODE_PATH must resolve Playwright. Supply MAGPIE_BIN and an empty AUDIT_HOME.
import { createRequire } from "node:module";
import { spawn, execFileSync } from "node:child_process";
import { createServer } from "node:http";
import { mkdirSync, writeFileSync } from "node:fs";
import assert from "node:assert/strict";
import { once } from "node:events";
const { chromium } = createRequire(import.meta.url)("playwright");
const phase = process.argv[2] || "after";
assert(["before", "after"].includes(phase));
const dir = "reports/2026-12-31-magpie-dashboard/" + phase;
mkdirSync(dir, { recursive: true });
const { MAGPIE_BIN: bin, AUDIT_HOME: home } = process.env;
assert(home && home !== process.env.HOME && bin);
const env = { HOME: home, PATH: process.env.PATH };
const args = ["--home", home];
const paths = JSON.parse(
  execFileSync(bin, [...args, "doctor", "--clients-only", "--json"], { env }),
).client_paths;
assert(
  Object.keys(paths).length &&
    Object.values(paths).every((p) => p.startsWith(home + "/")),
);
writeFileSync(home + "/magpie-rust.gate", "active 1");
const browser = await chromium.launch();
// Keep the upstream busy until the dashboard has painted both breakdowns.
const { promise: released, resolve: release } = Promise.withResolvers();
const mock = createServer(async (req, res) => {
  await released;
  res.writeHead(200, { "Content-Type": "application/json" });
  res.end('{"id":"x","object":"chat.completion"}');
});
mock.listen(0, "127.0.0.1");
await once(mock, "listening");
const gw = spawn(
  bin,
  [
    ...args,
    "serve",
    "--listen",
    "127.0.0.1:0",
    "--control-dir",
    home,
    "--upstream",
    "http://127.0.0.1:" + mock.address().port,
    "--openai-api-key",
    "sk-test",
  ],
  { env },
);
try {
  const url =
    "http://" +
    JSON.parse(String((await once(gw.stderr, "data"))[0]).split("\n")[0])
      .address;
  gw.stderr.resume();
  const results = [];
  const sizes = [
    [1440, 900],
    [1024, 768],
    [390, 844],
    [320, 660],
  ];
  for (const [width, height, locale] of sizes.flatMap(([w, h]) => [
    [w, h, "en-US"],
    [w, h, "zh-CN"],
  ]))
    for (const colorScheme of ["light", "dark"]) {
      const page = await browser.newPage({
        viewport: { width, height },
        colorScheme,
        locale,
      });
      const errors = [];
      page.on("console", (m) => {
        if (m.type() === "error") errors.push(m.text());
      });
      page.on("pageerror", (e) => errors.push(e.message));
      await page.goto(url + "/dashboard", { waitUntil: "domcontentloaded" });

      await page.waitForFunction(
        () => document.querySelector("#gate-state")?.dataset.gate === "active",
      );
      const prefix = locale === "en-US" ? "" : "zh-";
      assert.equal(
        await page.locator("html").getAttribute("lang"),
        locale === "en-US" ? "en" : "zh-CN",
      );
      await page.screenshot({
        path: dir + "/" + prefix + width + "-" + colorScheme + ".png",
        fullPage: true,
      });
      const stats = await page.evaluate((verify) => {
        function rgb(s) {
          return s.match(/[\d.]+/g).map(Number);
        }
        function bg(e) {
          if (!e) return [255, 255, 255];
          const [r, g, b, a = 1] = rgb(getComputedStyle(e).backgroundColor);
          return a === 1
            ? [r, g, b]
            : bg(e.parentElement).map((x, i) => x * (1 - a) + [r, g, b][i] * a);
        }
        function lum(c) {
          return c.slice(0, 3).reduce((s, x, i) => {
            x /= 255;
            return (
              s +
              [0.2126, 0.7152, 0.0722][i] *
                (x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4)
            );
          }, 0.05);
        }
        function ratio(a, b) {
          return Math.max(lum(a) / lum(b), lum(b) / lum(a));
        }
        let text = 99,
          control = 99,
          small = 0,
          warm = 0;
        for (const e of document.body.querySelectorAll("*")) {
          const { width, height } = e.getBoundingClientRect();
          if (!width || !height) continue;
          const s = getComputedStyle(e),
            back = bg(e),
            outside = bg(e.parentElement);
          if (
            back[0] > back[2] + 4 &&
            back[0] > back[1] &&
            (back[2] > 220 || back[0] < 35)
          )
            warm++;
          if (
            [...e.childNodes].some(
              (n) => n.nodeType === 3 && n.textContent.trim(),
            )
          )
            text = Math.min(text, ratio(rgb(s.color), back));
          if (e.matches("button,a,input")) {
            const target = e.closest("label") || e;
            const hit = target.getBoundingClientRect();
            if (
              verify &&
              e.id === "err-only" &&
              (width > 22 || height > 22 || target === e)
            )
              throw Error("Errors checkbox should be compact and labelled");
            if (
              target.scrollWidth > target.clientWidth + 1 ||
              target.scrollHeight > target.clientHeight + 1
            )
              throw Error("Clipped control: " + target.outerHTML);
            // Segment labels identify choices within one shared perimeter.
            if (verify && e.matches(".seg button:not(.on)")) {
              const rail = getComputedStyle(e.parentElement);
              if (
                parseFloat(s.borderWidth) ||
                rgb(s.backgroundColor)[3] !== 0 ||
                !parseFloat(rail.borderWidth)
              )
                throw Error("Segment needs one shared border");
              control = Math.min(
                control,
                ratio(rgb(rail.borderColor), bg(e.parentElement.parentElement)),
                ratio(rgb(s.color), back),
              );
            } else
              control = Math.min(
                control,
                Math.max(
                  ratio(back, outside),
                  parseFloat(s.borderWidth)
                    ? ratio(rgb(s.borderColor), outside)
                    : 1,
                ),
              );
            if (innerWidth <= 390 && (hit.width < 44 || hit.height < 44))
              small++;
          }
        }
        const box = document.querySelector("#err-only");
        const label = box.closest("label");
        return {
          checkbox: [box.offsetWidth, box.offsetHeight],
          hitArea: [label.offsetWidth, label.offsetHeight],
          overflow: document.documentElement.scrollWidth > innerWidth,
          text,
          control,
          small,
          warm,
        };
      }, phase === "after");
      results.push({ width, colorScheme, locale, ...stats, errors });
      const checkbox = page.locator("#err-only");
      await page.locator("label:has(#err-only) span").click();
      assert(await checkbox.isChecked());
      await checkbox.press("Space");
      assert(!(await checkbox.isChecked()));

      if (width === 320 && colorScheme === "dark" && locale === "en-US") {
        const request = fetch(url + "/v1/chat/completions", {
          method: "POST",
          headers: { "user-agent": "Codex" },
          body: "{}",
        });
        if (phase === "after") {
          await page.waitForSelector('#flight-count[data-count="1"]', {
            timeout: 10000,
          });
          assert.equal(await page.locator("#flight-detail span").count(), 2);
          const status = await (await fetch(url + "/api/status")).json();
          for (const group of ["by_provider", "by_client"]) {
            const [name] = Object.keys(status.in_flight_breakdown[group]);
            assert(
              (await page.locator("#flight-detail").textContent()).includes(
                name,
              ),
            );
          }
          await page.screenshot({ path: dir + "/active.png" });
        }
        release();
        assert((await request).ok);
        if (phase === "after")
          await page.waitForSelector('#flight-count[data-count="0"]');
        const attack =
          "<img src=x onerror=window.pwn=1><script>window.pwn=1</script>";
        await page.evaluate((name) => {
          renderStatusPanels();
          statusData.current_provider = name;
          statusData.in_flight = 1;
          statusData.in_flight_breakdown = {
            by_provider: { [name]: 1 },
            by_client: { [name]: 1 },
          };
          renderStatusPanels();
        }, attack);
        assert(
          (await page.locator("#serving-pill").textContent()).includes(attack),
        );
        if (phase === "after")
          assert.equal(
            (await page.getByText(attack, { exact: false }).count()) >= 3,
            true,
          );
        assert.equal(
          await page.evaluate(
            () => !!window.pwn || !!document.querySelector("img"),
          ),
          false,
        );
        await page.evaluate(() => {
          window.originalFetch = window.fetch;
          window.fetch = async () => {
            throw Error("offline");
          };
        });
        await page.click("#refresh-btn");
        if (phase === "after") {
          await page.waitForSelector("#retry:visible");
          assert((await page.locator("#kpis").textContent()).trim());
          await page.screenshot({ path: dir + "/offline.png" });
          await page.evaluate(() => {
            window.fetch = window.originalFetch;
          });
          await page.waitForSelector("#retry:visible", { state: "hidden" });
          for (const gate of ["paused", "active"]) {
            writeFileSync(home + "/magpie-rust.gate", gate + " 1");
            await page.waitForSelector('#gate-state[data-gate="' + gate + '"]');
          }
        }
      }
      if (phase === "after") {
        await page.keyboard.press("Tab");
        assert(
          await page.evaluate(() =>
            document.activeElement.matches(":focus-visible"),
          ),
        );
      }
      await page.close();
    }
  writeFileSync(dir + "/metrics.json", JSON.stringify(results, null, 2));
  if (phase === "after")
    assert(
      results.every(
        (r) =>
          !r.overflow &&
          r.text >= 4.5 &&
          r.control >= 3 &&
          !r.small &&
          !r.warm &&
          !r.errors.length,
      ),
    );
} finally {
  release();
  if (gw.exitCode === null && gw.kill()) await once(gw, "exit");
  mock.close();
  await browser.close();
}
