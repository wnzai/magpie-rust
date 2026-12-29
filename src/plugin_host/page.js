// Loaded inside an opaque-origin frame. No parent RPC, network or live store.
const theme = { lang: snapshot.lang || (navigator.language.toLowerCase().startsWith("zh") ? "zh" : "en"), dark: false, tokens: {} };
let options = snapshot.options || {};
window.magpie = Object.freeze({
  snapshotDay: snapshot.usage?.today,
  theme,
  ready: Promise.resolve(theme),
  onTheme(fn) { fn(theme); return () => {}; },
  options: {
    async get() { return structuredClone(options); },
    async set(value) { options = structuredClone(value); return structuredClone(options); }
  },
  async read(scope, params = {}) {
    if (scope === "usage:day" && snapshot.usage?.daily) return readDay(params);
    const period = params.period || "today";
    if (scope !== "usage:summary" || !snapshot.usage || snapshot.usage.daily || !["today", "7d", "30d"].includes(period)) {
      throw new Error(theme.lang === "zh" ? "无法读取用量。请使用 --allow-usage-summary 重新导出。" : "Read unavailable. For usage:summary export with --allow-usage-summary.");
    }
    return structuredClone(snapshot.usage[period]);
  }
});

// Only day buckets are embedded. No individual events or account identifiers.
function readDay(params) {
  const {daily, today, offset} = snapshot.usage;
  const date = params.date || today, from = params.from || "";
  const valid = s => typeof s === "string" && /^\d{4}-\d{2}-\d{2}$/.test(s) &&
    Number.isFinite(Date.parse(s)) && new Date(s).toISOString().slice(0,10) === s;
  if (!valid(date) || date > today || (from && from !== "all" && (!valid(from) || from > date))) throw Error("Invalid date range");
  const empty = () => ({calls:0,errors:0,input:0,output:0,cacheRead:0,cacheWrite:0,cost:0,unpriced:0,reasoning:0,cacheUnknown:0});
  const fields = Object.keys(empty());
  const add = (to, row) => { for(const field of fields) to[field] += row[field] || 0; };
  const tokens = r => r.input+r.output+r.cacheRead+r.cacheWrite;
  const top = map => [...map.values()].sort((a,b)=>tokens(b)-tokens(a)).slice(0,12);
  const days = new Map(), agents = new Map(), totals=empty();
  for(const r of daily) {
    if(r.date > date) continue;
    if(!days.has(r.date)) days.set(r.date,{date:r.date,...empty(),tokens:0});
    const d=days.get(r.date);
    add(d,r);d.tokens+=tokens(r);
    if(from!=="all" && r.date<(from||date)) continue;
    if(!agents.has(r.agent)) agents.set(r.agent,{...empty(),id:r.agent,name:r.agent,models:new Map()});
    const a=agents.get(r.agent), key=JSON.stringify([r.provider,r.model]);
    if(!a.models.has(key)) a.models.set(key,{...empty(),model:r.model,provider:r.provider,providerName:r.provider});
    add(a.models.get(key),r);add(a,r);add(totals,r);
  }
  const selected=top(agents).map(a=>({...a,models:top(a.models),moreModels:Math.max(0,a.models.size-12)}));
  return {...totals,from,date,today,days:[...days.values()],agents:selected,moreAgents:Math.max(0,agents.size-12),icons:{},currency:"usd",rate:1,zone:offset===0?"UTC":undefined};
}
