//! Lightweight built-in local observability dashboard (`GET /dashboard`).
//! Pure HTML/CSS/JS — zero external assets, Apple-clean palette (#FFFFFF / #F8FAFC / #0A0A0A / #0B0B0E).

pub const DASHBOARD_HTML: &str = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Magpie-Rust · Live Observability</title>
<style>
:root{--bg:#FFFFFF;--panel:#FFFFFF;--panel2:#F8FAFC;--line:#E5E7EB;--line-strong:#CBD5E1;--text:#0A0A0A;--muted:#475569;--ink:#0A0A0A;--ink-fg:#FFFFFF;--blue:#1D4ED8;--blue-bg:#EFF6FF;--blue-line:rgba(29,78,216,.24);--ok:#047857;--ok-bg:#ECFDF5;--warn:#B45309;--warn-bg:#FFFBEB;--warn-line:rgba(180,83,9,.24);--err:#B91C1C;--err-bg:#FEF2F2;--err-line:rgba(185,28,28,.24);--track:#F1F5F9;--mono:"SF Mono",ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;color-scheme:light}
:root[data-theme="dark"]{--bg:#0B0B0E;--panel:#121217;--panel2:#17171E;--line:rgba(255,255,255,.09);--line-strong:rgba(255,255,255,.18);--text:#F4F5F8;--muted:#9CA3AF;--ink:#F8FAFC;--ink-fg:#0B0B0E;--blue:#60A5FA;--blue-bg:rgba(96,165,250,.14);--blue-line:rgba(96,165,250,.32);--ok:#34D399;--ok-bg:rgba(52,211,153,.14);--warn:#FBBF24;--warn-bg:rgba(251,191,36,.14);--warn-line:rgba(251,191,36,.32);--err:#FCA5A5;--err-bg:rgba(239,68,68,.16);--err-line:rgba(248,113,113,.34);--track:rgba(255,255,255,.08);color-scheme:dark}
@media (prefers-color-scheme:dark){:root:not([data-theme]){--bg:#0B0B0E;--panel:#121217;--panel2:#17171E;--line:rgba(255,255,255,.09);--line-strong:rgba(255,255,255,.18);--text:#F4F5F8;--muted:#9CA3AF;--ink:#F8FAFC;--ink-fg:#0B0B0E;--blue:#60A5FA;--blue-bg:rgba(96,165,250,.14);--blue-line:rgba(96,165,250,.32);--ok:#34D399;--ok-bg:rgba(52,211,153,.14);--warn:#FBBF24;--warn-bg:rgba(251,191,36,.14);--warn-line:rgba(251,191,36,.32);--err:#FCA5A5;--err-bg:rgba(239,68,68,.16);--err-line:rgba(248,113,113,.34);--track:rgba(255,255,255,.08);color-scheme:dark}}
*{box-sizing:border-box}html{overflow-x:clip}
body{margin:0;background:var(--bg);color:var(--text);font:14px/1.5 -apple-system,BlinkMacSystemFont,"SF Pro Text",Inter,"PingFang SC",sans-serif;-webkit-font-smoothing:antialiased;overflow-x:clip}
header{position:sticky;top:0;z-index:2;display:flex;flex-wrap:wrap;align-items:center;gap:.6rem .75rem;padding:.72rem 1.4rem;background:var(--panel);border-bottom:1px solid var(--line)}
.brand{font-weight:700;letter-spacing:-.025em;font-size:1rem}
.pill{font:600 .72rem var(--mono);padding:.22rem .62rem;border-radius:999px;background:var(--ok-bg);color:var(--ok);white-space:nowrap}
.pill.blue{background:var(--blue-bg);color:var(--blue)}
.seg{display:inline-flex;flex-wrap:wrap;padding:.18rem;border-radius:999px;background:var(--track);gap:.12rem;max-width:100%}
.seg button{border:0;background:transparent;color:var(--muted);padding:.24rem .68rem;border-radius:999px;cursor:pointer;font-weight:600;font-size:.78rem;white-space:nowrap}
.seg button.on{background:var(--panel);color:var(--text);box-shadow:0 1px 2px rgba(15,23,42,.08)}
.btn{border:1px solid var(--line);background:var(--panel);color:var(--text);padding:.3rem .78rem;border-radius:999px;cursor:pointer;font-weight:600;font-size:.78rem;text-decoration:none;white-space:nowrap}
.btn:hover{border-color:var(--line-strong)}
.btn.primary{background:var(--ink);color:var(--ink-fg);border-color:var(--ink)}
.right{margin-left:auto;display:flex;align-items:center;gap:.48rem;flex-wrap:wrap}
main{max-width:82rem;margin:0 auto;padding:1.2rem 1.4rem 2rem;display:grid;grid-template-columns:minmax(0,1fr);gap:1rem}
.alerts{display:grid;gap:.45rem}.alert{padding:.65rem .9rem;border-radius:12px;font-weight:600;font-size:.84rem;display:flex;justify-content:space-between;align-items:center;gap:.75rem}
.alert.warning{background:var(--warn-bg);color:var(--warn);border:1px solid var(--warn-line)}.alert.critical{background:var(--err-bg);color:var(--err);border:1px solid var(--err-line)}
.alert>.mono{flex:none;white-space:nowrap}
.kpis{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,13rem),1fr));gap:.75rem}
.kpi{background:var(--panel);border:1px solid var(--line);border-radius:14px;padding:.92rem 1rem}
.kpi .label{font-size:.72rem;font-weight:600;color:var(--muted);text-transform:uppercase;letter-spacing:.03em}
.kpi .val{font-size:1.35rem;font-weight:700;font-variant-numeric:tabular-nums;margin-top:.15rem;letter-spacing:-.02em}
.kpi .sub{font-size:.75rem;color:var(--muted);font-family:var(--mono);margin-top:.12rem;overflow-wrap:anywhere}
.grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,24rem),1fr));gap:1rem}
.card{background:var(--panel);border:1px solid var(--line);border-radius:14px;padding:1rem 1.15rem;min-width:0}
.card h2{margin:0 0 .75rem;font-size:.92rem;font-weight:680;display:flex;justify-content:space-between;align-items:center;gap:.5rem;flex-wrap:wrap;letter-spacing:-.015em}
.card-tools{display:flex;align-items:center;gap:.5rem;flex-wrap:wrap}
.bar-row{display:grid;grid-template-columns:minmax(0,9.5rem) minmax(4rem,1fr) auto;align-items:center;gap:.65rem;font-size:.8rem;margin:.5rem 0}
#windows .bar-row{grid-template-columns:minmax(0,max-content) minmax(6rem,1fr) auto}
#windows .bar-row>span:first-child{max-width:min(28rem,42vw)}
.meter{height:7px;background:var(--track);border-radius:999px;overflow:hidden}
.meter>span{display:block;height:100%;background:var(--blue);border-radius:999px}.meter>span.ok{background:var(--ok)}.meter>span.warn{background:var(--warn)}.meter>span.err{background:var(--err)}
.mono{font-family:var(--mono)}.muted{color:var(--muted)}.small{font-size:.75rem}
.scroll{overflow-x:auto}table{width:100%;border-collapse:collapse;font-size:.77rem}
th,td{padding:.44rem .48rem;border-bottom:1px solid var(--line);text-align:left;white-space:nowrap}
th{font-size:.7rem;color:var(--muted);font-weight:600}tr.err td{color:var(--err);background:var(--err-bg)}
td.route-cell,td:last-child{white-space:normal;overflow-wrap:anywhere;max-width:22rem}
.tag{display:inline-flex;align-items:center;padding:.1rem .44rem;border-radius:999px;font:600 .68rem var(--mono);background:var(--track);color:var(--muted);margin-right:.22rem;white-space:nowrap}
.tag.ok{background:var(--ok-bg);color:var(--ok)}.tag.warn{background:var(--warn-bg);color:var(--warn)}.tag.err{background:var(--err-bg);color:var(--err)}.tag.blue{background:var(--blue-bg);color:var(--blue)}
.bar-row>span{min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.alerts,.alert,.kpi{min-width:0;overflow-wrap:anywhere}
#cooldowns{display:flex;gap:.5rem;flex-wrap:wrap}
#cooldowns:empty,#alerts:empty,#serving-pill:empty{display:none}
.cooldown{display:flex;align-items:center;gap:.65rem;max-width:100%;padding:.45rem .75rem;background:var(--warn-bg);color:var(--warn);border:1px solid var(--warn-line);border-radius:10px;font-weight:600}
.cooldown .mono{min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.cooldown time{flex:none;font-variant-numeric:tabular-nums}
.prov-list{display:grid;gap:.5rem}
.prov-item{padding:.68rem .8rem;border-radius:12px;background:var(--panel2);border:1px solid var(--line);display:grid;gap:.28rem;min-width:0}
.prov-head{display:flex;align-items:center;flex-wrap:wrap;gap:.35rem .45rem}
.prov-meta{display:flex;align-items:center;flex-wrap:wrap;gap:.25rem .65rem;font-size:.74rem;color:var(--muted);overflow-wrap:anywhere}
.dot{width:.48rem;height:.48rem;border-radius:50%;background:var(--line-strong);flex:none}
.dot.ok{background:var(--ok)}.dot.warn{background:var(--warn)}.dot.err{background:var(--err)}
.push{margin-left:auto}
.group-list{display:grid;gap:.45rem;margin-top:.65rem}
.group-item{padding:.62rem .8rem;border-radius:12px;background:var(--panel2);border:1px solid var(--line);display:grid;gap:.4rem}
.chain{display:flex;flex-wrap:wrap;gap:.32rem;align-items:center;font-size:.75rem}
.chain .node{display:inline-flex;align-items:center;gap:.25rem;padding:.16rem .48rem;border-radius:7px;background:var(--panel);border:1px solid var(--line);font-family:var(--mono);max-width:100%;overflow-wrap:anywhere}
.chain .node.first{border-color:var(--blue-line);background:var(--blue-bg);color:var(--blue)}
.chain .node.first .tag:not(.ok){color:var(--text)}
.failover-list{list-style:none;margin:.65rem 0 0;padding:0;display:grid;gap:.32rem;font-size:.76rem}
.failover-list li{display:flex;flex-wrap:wrap;gap:.25rem .45rem;align-items:baseline;overflow-wrap:anywhere}
.task-list{display:grid;gap:.65rem}
.task-item{padding:.72rem .85rem;border-radius:12px;background:var(--panel2);border:1px solid var(--line);display:grid;gap:.42rem}
.task-head{display:flex;flex-wrap:wrap;justify-content:space-between;gap:.25rem .65rem;font-size:.8rem}
.hidden{display:none}
@media(max-width:600px){
 header{position:static;padding:.72rem;gap:.5rem}.right{margin:0;gap:.42rem}
 main{padding:.8rem .75rem 1.4rem}.card{padding:.88rem}
 .bar-row{grid-template-columns:minmax(0,1fr) auto;gap:.35rem .5rem;margin:.68rem 0}
 #windows .bar-row{grid-template-columns:minmax(0,1fr) auto}
 #windows .bar-row>span:first-child{max-width:none}
 .bar-row .meter{grid-row:2;grid-column:1/-1}
 .bar-row>span:last-child{max-width:10rem}
 .push{margin-left:0}
}
</style>
</head>
<body>
<header>
  <span class="brand">Magpie-Rust</span>
  <span class="pill" id="live-pill">LIVE</span>
  <span class="pill blue" id="serving-pill"></span>
  <div class="seg" id="win-seg">
    <button data-win="today" class="on" data-label="today"></button>
    <button data-win="7d">7d</button>
    <button data-win="30d">30d</button>
    <button data-win="all" data-label="all"></button>
  </div>
  <div class="right">
    <button class="btn" id="refresh-btn" type="button" data-label="refresh"></button>
    <button class="btn" id="theme" type="button"></button>
    <button class="btn" id="language" type="button"></button>
    <label class="small muted"><input type="checkbox" id="err-only"> <span data-label="errors"></span></label>
    <a class="btn primary" id="csv-link" href="/api/quota?window=today&format=csv" download="magpie-rust-quota.csv" data-label="export"></a>
  </div>
</header>
<main>
  <div class="alerts" id="alerts"></div>
  <div id="cooldowns"></div>
  <section class="kpis" id="kpis"></section>
  <div class="small muted" data-label="estimate"></div>
  <div class="grid">
    <section class="card"><h2><span data-label="provider"></span><span class="small muted mono" id="provider-sub"></span></h2><div id="by-provider"></div></section>
    <section class="card"><h2><span data-label="model"></span><span class="small muted mono" id="model-sub"></span></h2><div id="by-model"></div></section>
  </div>
  <div class="grid">
    <section class="card"><h2><span data-label="client"></span><span class="small muted mono" id="client-sub"></span></h2><div id="by-client"></div></section>
    <section class="card hidden" id="tasks-card">
      <h2><span data-label="tasks"></span><span class="small muted mono" id="tasks-sub"></span></h2>
      <div class="task-list" id="tasks"></div>
    </section>
  </div>
  <section class="card"><h2><span data-label="windows"></span><span class="small muted mono" data-label="thresholds"></span></h2><div id="windows"></div></section>
  <section class="card hidden" id="pool-card">
    <h2><span data-label="pool"></span><span class="small muted mono" id="pool-sub"></span></h2>
    <div class="prov-list" id="providers"></div>
    <div class="group-list" id="groups"></div>
    <ul class="failover-list" id="failovers"></ul>
  </section>
  <section class="card">
    <h2>
      <span data-label="stream"></span>
      <span class="card-tools">
        <span class="seg" id="trace-filter">
          <button type="button" data-filter="all" class="on" data-label="filterAll"></button>
          <button type="button" data-filter="errors" data-label="filterErrors"></button>
          <button type="button" data-filter="failover" data-label="filterFailover"></button>
          <button type="button" data-filter="blocked" data-label="filterBlocked"></button>
        </span>
        <span class="small muted mono" id="stream-state">SSE</span>
      </span>
    </h2>
    <div class="scroll"><table><thead><tr><th data-label="local"></th><th data-label="clientCol"></th><th data-label="route"></th><th data-label="status"></th><th data-label="duration"></th><th data-label="tokens"></th><th data-label="cost"></th><th data-label="flags"></th></tr></thead><tbody id="trace-body"></tbody></table></div>
  </section>
</main>
<script>
let win="today",errOnly=false,traceFilter="all",traces=[],quota={},statusData={},cooldowns=[],connected=false;
const $=id=>document.getElementById(id);
const labels={
  today:["Today","今天","今天"],all:["All","全部","全部"],errors:["Errors only","仅错误","僅錯誤"],export:["Export CSV","导出 CSV","匯出 CSV"],
  refresh:["Refresh","刷新","重新整理"],provider:["By Provider","按 Provider","按 Provider"],model:["By Model","按模型","按模型"],client:["By Client","按客户端","按用戶端"],
  pool:["Providers, OAuth & Failover","Provider、订阅 OAuth 与故障转移","Provider、訂閱 OAuth 與容錯移轉"],tasks:["Task budgets","单任务预算进度","單任務預算進度"],
  windows:["Upstream quotas & rate limits","上游配额与限流","上游額度與限流"],thresholds:["80% warn / 90% crit","80% 警告 / 90% 严重","80% 警告 / 90% 嚴重"],
  stream:["Live requests","实时请求","即時請求"],filterAll:["All","全部","全部"],filterErrors:["Errors","错误","錯誤"],
  filterFailover:["Failovers","故障转移","容錯移轉"],filterBlocked:["Blocked","拦截","攔截"],
  local:["Local time","本地时间","本地時間"],clientCol:["Client","客户端","用戶端"],route:["Route","路由","路由"],status:["Status","状态","狀態"],
  duration:["TTFB / Total","首字节 / 总耗时","首字節 / 總耗時"],tokens:["Tokens (In / Out / Cache)","Token（输入 / 输出 / 缓存）","Token（輸入 / 輸出 / 快取）"],
  cost:["Cost","费用","費用"],flags:["Flags","标记","標記"],empty:["No traffic in this window.","此时段暂无请求。","此時段暫無請求。"],
  noRequests:["No requests yet.","暂无请求。","暫無請求。"],noLimits:["No quota or rate-limit data yet.","暂无配额或限流数据。","暫無額度或限流資料。"],
  spend:["Estimated cost","估算费用","估算費用"],estimate:["Costs are estimates for reference only and may differ from actual billing.","费用仅供估算参考，不等同于实际账单扣款。","費用僅供估算參考，不等同於實際帳單扣款。"],
  unpriced:["Unpriced","未定价","未定價"],requests:["client requests","次客户端请求","次用戶端請求"],attempts:["upstream attempts","次上游尝试","次上游嘗試"],
  io:["Tokens (In / Out)","Token（输入 / 输出）","Token（輸入 / 輸出）"],total:["Total","总计","總計"],cache:["Cache savings","缓存节省","快取節省"],hit:["Hit rate","命中率","命中率"],
  burn:["Burn rate","消耗速率","消耗速率"],observed:["Observed","观察时长","觀察時間"],cooldown:["429 cooldown","429 冷却","429 冷卻"],
  resets:["Resets in","重置倒计时","重置倒數"],left:["left","剩余","剩餘"],connected:["SSE connected","SSE 已连接","SSE 已連線"],reconnecting:["Reconnecting…","正在重连…","正在重連…"],
  light:["Light","亮色","淺色"],dark:["Dark","暗色","深色"],read:["Read","读取","讀取"],write:["Write","写入","寫入"],
  serving:["Serving","当前服务","目前服務"],disabled:["Disabled","已停用","已停用"],hybrid:["Hybrid · Sub → API","混合 · 订阅→API","混合 · 訂閱→API"],
  valid:["Valid","有效","有效"],expiring:["Expiring soon","即将过期","即將過期"],expired:["Expired","已过期","已過期"],
  refreshReq:["Refresh needed","待刷新","待更新"],relogin:["Relogin required","需重新登录","需重新登入"],healthy:["Refresh ok","刷新健康","更新健康"],
  ready:["Auto-refresh ready","自动刷新就绪","自動更新就緒"],manual:["Re-import only","仅手动导入","僅手動匯入"],
  expIn:["expires in","过期倒计时","過期倒數"],expAgo:["expired","已过期","已過期"],src:["source","来源","來源"],
  reqBudget:["Requests","请求预算","請求預算"],bytesBudget:["Input bytes","输入字节","輸入位元組"]
};
const system=matchMedia("(prefers-color-scheme:dark)");
function stored(key){try{return localStorage.getItem("magpie.dashboard."+key)}catch{return null}}
function save(key,value){try{localStorage.setItem("magpie.dashboard."+key,value)}catch{}}
function detectLang(raw){
  const s=String(raw||"en").toLowerCase();
  if(s.startsWith("zh")){return /-(tw|hk|mo|hant)/.test(s)?"zh-TW":"zh-CN";}
  return "en";
}
const LANGS=["en","zh-CN","zh-TW"];
const LANG_NEXT={"en":"中文","zh-CN":"繁體","zh-TW":"English"};
let lang=detectLang(stored("lang")||navigator.language);
const langIdx=()=>lang==="zh-TW"?2:lang==="zh-CN"?1:0;
const t=key=>labels[key][langIdx()];
function theme(value){
  const dark=value?value==="dark":system.matches;
  document.documentElement.dataset.theme=dark?"dark":"light";
  $("theme").textContent=t(dark?"light":"dark");
}
function language(){
  document.documentElement.lang=lang;
  document.querySelectorAll("[data-label]").forEach(el=>el.textContent=t(el.dataset.label));
  $("language").textContent=LANG_NEXT[lang]||"English";
  theme(stored("theme"));
  renderQuota();
  renderStatusPanels();
  renderTraces();
  renderCooldowns();
  $("stream-state").textContent=t(connected?"connected":"reconnecting");
}
$("theme").onclick=()=>{const value=document.documentElement.dataset.theme==="dark"?"light":"dark";save("theme",value);theme(value);};
system.addEventListener("change",()=>theme(stored("theme")));
$("language").onclick=()=>{lang=LANGS[(LANGS.indexOf(lang)+1)%LANGS.length];save("lang",lang);language()};
$("refresh-btn").onclick=()=>refresh();
const esc=s=>String(s??"").replace(/[&<>"']/g,c=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"}[c]));
const fmtTok=n=>!Number.isFinite(n)?"0":n>=1e6?(n/1e6).toFixed(2)+"M":n>=1e3?(n/1e3).toFixed(1)+"k":String(n||0);
const fmtBytes=n=>!Number.isFinite(n)?"0 B":n>=1048576?(n/1048576).toFixed(1)+" MiB":n>=1024?(n/1024).toFixed(1)+" KiB":n+" B";
const fmtUsd=v=>!Number.isFinite(v)||v<=0?"$0.0000":v<0.01?"$"+v.toFixed(6):v<1?"$"+v.toFixed(4):"$"+v.toFixed(2);
const cost=b=>b.priced===false||b.unpriced_requests?(b.cost_usd?fmtUsd(b.cost_usd)+" + ":"")+t("unpriced"):fmtUsd(b.cost_usd);
const fmtSec=s=>s==null?"":s>=86400?Math.floor(s/86400)+"d "+Math.floor((s%86400)/3600)+"h":s>=3600?Math.floor(s/3600)+"h "+Math.floor((s%3600)/60)+"m":s>=60?Math.floor(s/60)+"m "+(s%60)+"s":s+"s";
const fmtTime=ms=>{const d=new Date(ms);return[d.getHours(),d.getMinutes(),d.getSeconds()].map(x=>String(x).padStart(2,"0")).join(":")};
function renderBars(el,map){
  const entries=Object.entries(map||{}).sort((a,b)=>((b[1].total_tokens??(b[1].input_tokens+b[1].output_tokens))-(a[1].total_tokens??(a[1].input_tokens+a[1].output_tokens))));
  if(!entries.length){el.innerHTML='<p class="muted small">'+t("empty")+'</p>';return;}
  const max=Math.max(1,...entries.map(([,b])=>b.total_tokens??(b.input_tokens+b.output_tokens)));
  el.innerHTML=entries.map(([name,b])=>{
    const tot=b.total_tokens??((b.input_tokens||0)+(b.output_tokens||0)),pct=Math.round((tot/max)*100);
    const tip=`in ${fmtTok(b.input_tokens||0)} · out ${fmtTok(b.output_tokens||0)} · cache rd ${fmtTok(b.cache_read_tokens||0)} / wr ${fmtTok(b.cache_write_tokens||0)}`;
    return `<div class="bar-row"><span class="mono" title="${esc(name+" — "+tip)}">${esc(name)}</span><div class="meter"><span style="width:${pct}%"></span></div><span class="mono small muted" title="${esc(tip)}">${fmtTok(tot)} · ${cost(b)}</span></div>`;
  }).join("");
}
function renderTraces(){
  const list=traces.filter(r=>{
    const isErr=r.status>=400||r.blocked||(r.flags||[]).includes("incomplete_stream");
    if(errOnly||traceFilter==="errors")return isErr;
    if(traceFilter==="failover")return (r.flags||[]).includes("failover")||Boolean(r.failover_from);
    if(traceFilter==="blocked")return Boolean(r.blocked);
    return true;
  }).slice().reverse().slice(0,80);
  $("trace-body").innerHTML=list.length?list.map(r=>{
    const isErr=r.status>=400||r.blocked||(r.flags||[]).includes("incomplete_stream");
    const target=r.provider?(r.routed_model?`${r.provider}/${r.routed_model}`:r.provider):r.path;
    const route=r.request_model&&r.request_model!==r.routed_model&&r.request_model!==target?`${r.request_model} → ${target}`:target;
    const flags=(r.flags||[]).map(f=>{
      const text=f==="failover"&&r.failover_from?`failover:${r.failover_from}${r.failover_reason?"("+r.failover_reason+")":""}`:f;
      return `<span class="tag ${f.includes("blocked")||f==="incomplete_stream"?"err":f==="failover"?"warn":"blue"}">${esc(text)}</span>`;
    }).join("");
    const result=isErr?`<span class="tag err">${esc(r.reason||r.status)}</span>${flags}`:flags||'<span class="muted">ok</span>';
    return `<tr class="${isErr?"err":""}"><td class="mono">${fmtTime(r.time_unix_ms)}</td><td>${esc(r.client||r.agent||"Generic")}</td><td class="mono route-cell">${esc(route)}${r.account?` <span class="muted">(${esc(r.account)})</span>`:""}</td><td class="mono">${esc(r.status)}</td><td class="mono">${r.ttfb_ms!=null?Math.round(r.ttfb_ms)+"ms / ":""}${Math.round(r.duration_ms||0)}ms</td><td class="mono">${fmtTok(r.input_tokens)} / ${fmtTok(r.output_tokens)} / ${fmtTok(r.cache_read_tokens)}</td><td class="mono">${cost(r)}</td><td>${result}</td></tr>`;
  }).join(""):'<tr><td colspan="8" class="muted">'+t("noRequests")+'</td></tr>';
}
function providerCooldownUntil(name,now){
  let until=0;
  for(const cd of cooldowns){
    if(cd.until_unix_ms>now&&(cd.provider===name||cd.key===name||String(cd.key||"").startsWith(name+"#"))){
      if(cd.until_unix_ms>until)until=cd.until_unix_ms;
    }
  }
  return until||null;
}
function renderCooldowns(){
  const now=Date.now();
  $("cooldowns").innerHTML=cooldowns.filter(cd=>cd.until_unix_ms>now).map(cd=>
    `<div class="cooldown"><span>${t("cooldown")}</span><span class="mono" title="${esc(cd.key)}">${esc(cd.key||cd.provider)}</span><time>${fmtSec(Math.ceil((cd.until_unix_ms-now)/1000))}</time></div>`
  ).join("");
  let expired=false;
  for(const el of document.querySelectorAll(".prov-cd[data-until]")){
    const rem=Math.ceil((Number(el.dataset.until)-now)/1000);
    if(rem<=0){expired=true;break;}
    const tm=el.querySelector("time");
    if(tm)tm.textContent=fmtSec(rem);
  }
  if(expired)renderStatusPanels();
}
function oauthBadgeParts(p){
  if(p.auth!=="oauth")return null;
  const o=p.oauth||{};
  const st=o.status||(o.configured?"valid":"missing");
  const stMap={valid:["ok",t("valid")],expiring_soon:["warn",t("expiring")],refresh_required:["warn",t("refreshReq")],expired:["err",t("expired")],missing:["err",t("disabled")]}[st]||["",st];
  const h=o.refresh_health||{};
  const hState=h.state||(o.has_refresh_token?"ready":"manual");
  const hLabel={healthy:t("healthy"),ready:t("ready"),relogin_required:t("relogin"),degraded:h.last_error_code||"degraded",expiring_soon:t("expiring"),manual:t("manual")}[hState]||hState;
  const expSecs=o.expires_in_seconds!=null?Number(o.expires_in_seconds):(o.expires_at_unix_s!=null?Math.round(Number(o.expires_at_unix_s)-Date.now()/1000):null);
  const expText=expSecs!=null?(expSecs>=0?`${t("expIn")} ${fmtSec(expSecs)}`:`${t("expAgo")} ${fmtSec(Math.abs(expSecs))}`):"";
  return {stCls:stMap[0],stLabel:stMap[1],kind:o.provider||"oauth",src:o.import_source||"",plan:o.plan||"",hState,hLabel,expText};
}
function renderStatusPanels(){
  const st=statusData||{};
  $("serving-pill").textContent=st.current_provider?`${t("serving")}: ${st.current_provider}`:"";
  const providers=st.providers||[],groups=st.groups||[],failovers=st.failovers||[];
  const hasPool=providers.length||groups.length||failovers.length;
  $("pool-card").classList.toggle("hidden",!hasPool);
  if(hasPool){
    const now=Date.now();
    const byProv=(quota.by_provider)||(st.usage_ledger&&st.usage_ledger.by_provider)||{};
    const pMap=new Map(providers.map(p=>[p.name,p]));
    const hasCurrentProv=Boolean(st.current_provider);
    const fallbackMatches=!hasCurrentProv&&st.current_upstream
      ?providers.filter(p=>p.enabled&&!providerCooldownUntil(p.name,now)&&p.base_url&&String(st.current_upstream).startsWith(p.base_url))
      :[];
    const fallbackName=fallbackMatches.length===1?fallbackMatches[0].name:null;
    $("pool-sub").textContent=`${providers.length} · ${t("filterFailover")}: ${st.failover_count||0}`;
    $("providers").innerHTML=providers.map(p=>{
      const u=byProv[p.name]||{};
      const oa=oauthBadgeParts(p);
      const cdUntil=p.enabled?providerCooldownUntil(p.name,now):null;
      const cdSec=cdUntil?Math.max(1,Math.ceil((cdUntil-now)/1000)):0;
      const isServing=Boolean(p.enabled&&(hasCurrentProv?st.current_provider===p.name:fallbackName===p.name));
      const dotCls=!p.enabled?"":cdUntil?"warn":oa?(oa.hState==="relogin_required"?"err":oa.hState==="degraded"?"warn":oa.stCls==="ok"?"ok":oa.stCls==="warn"?"warn":"err"):p.api_key_configured?"ok":"warn";
      const totTok=u.total_tokens??((u.input_tokens||0)+(u.output_tokens||0));
      const meta=[];
      if(oa){
        if(oa.src)meta.push(`${t("src")}: ${oa.src}`);
        if(oa.expText)meta.push(oa.expText);
        meta.push(oa.hLabel);
      }
      if(totTok>0||u.requests>0){
        meta.push(`${t("total")} ${fmtTok(totTok)} (in ${fmtTok(u.input_tokens||0)} / out ${fmtTok(u.output_tokens||0)} / rd ${fmtTok(u.cache_read_tokens||0)}) · ${cost(u)}`);
      }
      return `<div class="prov-item" data-provider="${esc(p.name)}"><div class="prov-head"><span class="dot ${dotCls}"></span><strong class="mono">${esc(p.name)}</strong><span class="small muted mono">${esc(p.protocol)}</span>${oa?`<span class="tag">OAuth · ${esc(oa.kind)}</span>${oa.plan?`<span class="tag">${esc(oa.plan)}</span>`:""}<span class="tag ${oa.stCls}">${esc(oa.stLabel)}</span>`:""}${!p.enabled?`<span class="tag">${t("disabled")}</span>`:`${cdUntil?`<span class="tag warn prov-cd" data-until="${cdUntil}">${t("cooldown")} <time>${fmtSec(cdSec)}</time></span>`:""}${isServing?`<span class="tag blue prov-serving">${t("serving")}</span>`:""}`}<span class="small muted mono push">${u.requests||0} req${u.status_429||u.status_503?` · <span class="tag err">${u.status_429||0}×429 ${u.status_503||0}×503</span>`:""}</span></div>${meta.length?`<div class="prov-meta mono">${meta.map(m=>`<span>${esc(m)}</span>`).join(" · ")}</div>`:""}</div>`;
    }).join("");
    $("groups").innerHTML=groups.map(g=>{
      const hasOAuth=(g.targets||[]).some(x=>pMap.get(x.provider)?.auth==="oauth");
      const hasApi=(g.targets||[]).some(x=>pMap.get(x.provider)&&pMap.get(x.provider).auth!=="oauth");
      const hybrid=hasOAuth&&hasApi;
      const chain=(g.targets||[]).map((x,i)=>{
        const isSub=pMap.get(x.provider)?.auth==="oauth";
        return `${i>0?'<span class="muted">→</span>':""}<span class="node ${i===0?"first":""}">${hybrid?`<span class="tag ${isSub?"ok":""}">${isSub?"SUB":"API"}</span>`:""}${esc(x.spec)}</span>`;
      }).join("");
      return `<div class="group-item"><div class="prov-head"><strong class="mono">group/${esc(g.name)}</strong><span class="tag">${esc(g.strategy)}</span>${hybrid?`<span class="tag blue">${t("hybrid")}</span>`:""}</div><div class="chain">${chain}</div></div>`;
    }).join("");
    $("failovers").innerHTML=failovers.slice(-4).reverse().map(e=>{
      const from=e.provider_from||String(e.from||"").replace(/^https?:\/\//,"");
      const to=e.provider_to||String(e.to||"").replace(/^https?:\/\//,"");
      return `<li><span class="mono muted">${fmtTime(e.time_unix_ms)}</span><span class="tag err">${esc(e.reason)}</span><span class="mono">${esc(from)} → ${esc(to)}${e.group?` [group/${esc(e.group)}]`:""}</span></li>`;
    }).join("");
  }
  const tasks=st.tasks||[];
  $("tasks-card").classList.toggle("hidden",!tasks.length);
  if(tasks.length){
    $("tasks-sub").textContent=`${tasks.length}`;
    $("tasks").innerHTML=tasks.map(tk=>{
      const rp=tk.requests_used_percent??(tk.requests?.limit?Math.min(100,Math.round(tk.requests.used/tk.requests.limit*100)):0);
      const bp=tk.input_bytes_used_percent??(tk.input_bytes?.limit?Math.min(100,Math.round(tk.input_bytes.used/tk.input_bytes.limit*100)):0);
      const rCls=rp>=100?"err":rp>=80?"warn":"ok",bCls=bp>=100?"err":bp>=80?"warn":"ok";
      const totTok=tk.total_tokens??((tk.model_tokens?.input||0)+(tk.model_tokens?.output||0));
      return `<div class="task-item"><div class="task-head"><strong class="mono">${esc(tk.id)}</strong><span class="mono small muted">${totTok?`${fmtTok(totTok)} tok · ${fmtUsd(tk.cost_usd||0)}`:""}</span></div>
        <div class="bar-row"><span class="small muted">${t("reqBudget")}</span><div class="meter"><span class="${rCls}" style="width:${Math.min(100,rp)}%"></span></div><span class="mono small">${tk.requests?.used||0}/${tk.requests?.limit||0} (${Math.round(rp)}%)</span></div>
        <div class="bar-row"><span class="small muted">${t("bytesBudget")}</span><div class="meter"><span class="${bCls}" style="width:${Math.min(100,bp)}%"></span></div><span class="mono small">${fmtBytes(tk.input_bytes?.used||0)}/${fmtBytes(tk.input_bytes?.limit||0)}</span></div></div>`;
    }).join("");
  }
}
async function loadStatus(){
  const response=await fetch("/api/status");
  if(!response.ok)return;
  statusData=await response.json();
  cooldowns=(statusData.cooldowns||[]).map(cd=>({...cd,until_unix_ms:cd.until_unix_ms??Date.now()+1000*cd.remaining_seconds}));
  renderCooldowns();
  renderStatusPanels();
}
async function load(){
  const selected=win;
  $("csv-link").href=`/api/quota?window=${encodeURIComponent(win)}&format=csv`;
  const r=await fetch(`/api/quota?window=${encodeURIComponent(win)}&offline=false`);
  if(!r.ok)return;
  const data=await r.json();
  if(win!==selected)return;
  quota=data;
  renderQuota();
}
function renderQuota(){
  const q=quota,tot=q.totals||{},c=q.cache||{},b=q.burn_rate||{};
  const attempts=tot.upstream_attempts??tot.requests??0;
  const requests=tot.client_requests??Math.max(0,attempts-(tot.failovers||0));
  const totalTok=tot.total_tokens??((tot.input_tokens||0)+(tot.output_tokens||0));
  const count=(n,key)=>n+" "+(n===1&&lang==="en"?t(key).slice(0,-1):t(key));
  const rateAvailable=b.samples==null||b.samples>=2||b.observed_seconds>=60;
  const rateCost=b.unpriced_requests&&!b.usd_per_hour?t("unpriced"):fmtUsd(b.usd_per_hour)+"/hr"+(b.unpriced_requests?" + "+t("unpriced"):"");
  const observation=fmtSec(b.observed_seconds??(b.window_minutes||0)*60);
  $("alerts").innerHTML=(q.alerts||[]).map(a=>`<div class="alert ${esc(a.severity)}"><span>${esc(a.message)}</span><span class="mono">${Number(a.used_percent||0).toFixed(1)}%</span></div>`).join("");
  $("kpis").innerHTML=[
    [t("spend")+" · "+(labels[win]?t(win):win),cost(tot),`${count(requests,"requests")} · ${count(attempts,"attempts")}`],
    [t("io"),`${fmtTok(tot.input_tokens)} / ${fmtTok(tot.output_tokens)}`,`${t("total")} ${fmtTok(totalTok)} · ${t("read")} ${fmtTok(tot.cache_read_tokens)} · ${t("write")} ${fmtTok(tot.cache_write_tokens)}`],
    [t("cache"),fmtUsd(c.saved_usd||tot.cache_saved_usd),`${t("hit")} ${(c.hit_rate_pct||0).toFixed(1)}%`],
    [t("burn")+" · "+t("observed")+" "+observation,rateAvailable?rateCost:"—",rateAvailable?`${(b.tokens_per_minute||0).toFixed(1)} tok/min${b.estimated_daily_limit_eta_seconds!=null?" · ETA "+fmtSec(b.estimated_daily_limit_eta_seconds):""}`:"—"],
  ].map(([l,v,s])=>`<div class="kpi"><div class="label">${esc(l)}</div><div class="val">${esc(v)}</div><div class="sub">${esc(s)}</div></div>`).join("");
  renderBars($("by-provider"),q.by_provider);
  renderBars($("by-model"),q.by_model);
  renderBars($("by-client"),q.by_client);
  const wRows=[];
  for(const uq of(q.upstream_quotas||[])){
    if(!uq.ok)continue;
    const pct=uq.used_percent||0,cls=pct>=90?"err":pct>=80?"warn":"ok";
    wRows.push(`<div class="bar-row"><span class="mono" title="${esc(uq.provider+"/"+uq.group)}">${esc(uq.provider)}/${esc(uq.group)}</span><div class="meter"><span class="${cls}" style="width:${Math.min(100,pct)}%"></span></div><span class="mono small">${pct.toFixed(1)}% (${uq.remaining!=null?uq.remaining.toFixed(2):"-"} ${esc(uq.unit||"")} ${t("left")})</span></div>`);
  }
  for(const rl of(q.rate_limits||[])){
    const pct=rl.used_percent||0,cls=pct>=90?"err":pct>=80?"warn":"ok";
    const remTxt=rl.remaining!=null&&rl.limit!=null&&rl.unit!=="%"?`${fmtTok(rl.remaining)}/${fmtTok(rl.limit)} ${t("left")} · `:"";
    wRows.push(`<div class="bar-row"><span class="mono" title="${esc(rl.provider+" · "+rl.window)}">${esc(rl.provider)} · ${esc(rl.window)}</span><div class="meter"><span class="${cls}" style="width:${Math.min(100,pct)}%"></span></div><span class="mono small">${remTxt}${pct.toFixed(1)}%${rl.reset_in_seconds!=null?" · "+t("resets")+" "+fmtSec(rl.reset_in_seconds):""}</span></div>`);
  }
  $("windows").innerHTML=wRows.length?wRows.join(""):'<p class="muted small">'+t("noLimits")+'</p>';
}
function connectSse(){
  const es=new EventSource("/api/events?stream=true&limit=50");
  es.addEventListener("request",ev=>{
    try{
      const row=JSON.parse(ev.data);
      const idx=traces.findIndex(x=>x.seq===row.seq);
      if(idx>=0)traces[idx]=row;else{traces.push(row);if(traces.length>200)traces.shift();}
      renderTraces();
    }catch{}
  });
  es.onopen=()=>{connected=true;$("stream-state").textContent=t("connected");};
  es.onerror=()=>{connected=false;$("stream-state").textContent=t("reconnecting");};
}
$("win-seg").addEventListener("click",e=>{
  const b=e.target.closest("button[data-win]");if(!b)return;
  win=b.dataset.win;
  for(const x of $("win-seg").querySelectorAll("button"))x.classList.toggle("on",x===b);
  load();
});
$("trace-filter").addEventListener("click",e=>{
  const b=e.target.closest("button[data-filter]");if(!b)return;
  traceFilter=b.dataset.filter;
  errOnly=traceFilter==="errors";
  $("err-only").checked=errOnly;
  for(const x of $("trace-filter").querySelectorAll("button"))x.classList.toggle("on",x===b);
  renderTraces();
});
$("err-only").addEventListener("change",e=>{
  errOnly=e.target.checked;
  traceFilter=errOnly?"errors":"all";
  for(const x of $("trace-filter").querySelectorAll("button"))x.classList.toggle("on",x.dataset.filter===traceFilter);
  renderTraces();
});
language();
function refresh(){Promise.allSettled([load(),loadStatus()])}
refresh();
setInterval(refresh,2500);
setInterval(renderCooldowns,1000);
connectSse();
</script>
</body>
</html>
"##;
