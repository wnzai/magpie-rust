// Loaded inside an opaque-origin frame. No parent RPC, network or live store.
const theme = { lang: snapshot.lang || (navigator.language.toLowerCase().startsWith("zh") ? "zh" : "en"), dark: false };
let options = snapshot.options || {};
window.magpie = Object.freeze({
  ready: Promise.resolve(theme),
  onTheme(fn) { fn(theme); return () => {}; },
  options: {
    async get() { return structuredClone(options); },
    async set(value) { options = structuredClone(value); return structuredClone(options); }
  },
  async read(scope, params = {}) {
    const period = params.period || "today";
    if (scope !== "usage:summary" || !snapshot.usage || !["today", "7d", "30d"].includes(period)) {
      throw new Error("Read unavailable. For usage:summary export with --allow-usage-summary.");
    }
    return structuredClone(snapshot.usage[period]);
  }
});
