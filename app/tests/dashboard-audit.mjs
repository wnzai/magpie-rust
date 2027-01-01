// Run the same live gateway audit as CI, resolving Playwright from app/.
import { mkdtempSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const target = process.env.CARGO_TARGET_DIR || resolve("../target");
const binary = process.platform === "win32" ? "magpie-rust.exe" : "magpie-rust";
process.env.MAGPIE_BIN ||= join(target, process.env.CARGO_BUILD_TARGET || "", "debug", binary);
process.env.PLAYWRIGHT_MODULE ||= createRequire(import.meta.url).resolve("playwright");
const home = mkdtempSync(join(tmpdir(), "magpie-dashboard-"));
try {
  process.env.AUDIT_HOME = home;
  await import("../../site/tests/dashboard_audit.pw.mjs");
} finally {
  rmSync(home, { recursive: true, force: true });
}
