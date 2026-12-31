//! Lightweight built-in local observability dashboard (`GET /dashboard`).
//! Pure HTML/CSS/JS — zero external assets, Apple-clean palette (#FFFFFF / #F8FAFC / #0A0A0A / #0B0B0E).

pub const DASHBOARD_HTML: &str = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Magpie-Rust · Live Observability</title>
<style>
:root{--bg:#FFFFFF;--panel:#FFFFFF;--panel2:#F8FAFC;--line:#E5E7EB;--line-strong:#CBD5E1;--text:#0A0A0A;--muted:#475569;--ink:#0A0A0A;--ink-fg:#FFFFFF;--blue:#1D4ED8;--blue-bg:#EFF6FF;--blue-line:rgba(29,78,216,.24);--ok:#047857;--ok-bg:#ECFDF5;--ok-line:rgba(4,120,87,.24);--warn:#C2410C;--warn-bg:#F8FAFC;--warn-line:rgba(194,65,12,.38);--warn-solid:#C2410C;--err-solid:#B91C1C;--solid-fg:#FFFFFF;--err:#B91C1C;--err-bg:#FEF2F2;--err-line:rgba(185,28,28,.26);--track:#F1F5F9;--mono:"SF Mono",ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;color-scheme:light}
:root[data-theme="dark"]{--bg:#0B0B0E;--warn-solid:#FBBF24;--err-solid:#F87171;--solid-fg:#0B0B0E;--panel:#121217;--panel2:#17171E;--line:rgba(255,255,255,.09);--line-strong:rgba(255,255,255,.18);--text:#F4F5F8;--muted:#9CA3AF;--ink:#FFFFFF;--ink-fg:#0B0B0E;--blue:#60A5FA;--blue-bg:rgba(96,165,250,.14);--blue-line:rgba(96,165,250,.32);--ok:#34D399;--ok-bg:rgba(52,211,153,.14);--ok-line:rgba(52,211,153,.32);--warn:#FBBF24;--warn-bg:rgba(251,191,36,.14);--warn-line:rgba(251,191,36,.32);--err:#FCA5A5;--err-bg:rgba(239,68,68,.16);--err-line:rgba(248,113,113,.34);--track:rgba(255,255,255,.08);color-scheme:dark}
@media (prefers-color-scheme:dark){:root:not([data-theme]){--bg:#0B0B0E;--warn-solid:#FBBF24;--err-solid:#F87171;--solid-fg:#0B0B0E;--panel:#121217;--panel2:#17171E;--line:rgba(255,255,255,.09);--line-strong:rgba(255,255,255,.18);--text:#F4F5F8;--muted:#9CA3AF;--ink:#FFFFFF;--ink-fg:#0B0B0E;--blue:#60A5FA;--blue-bg:rgba(96,165,250,.14);--blue-line:rgba(96,165,250,.32);--ok:#34D399;--ok-bg:rgba(52,211,153,.14);--ok-line:rgba(52,211,153,.32);--warn:#FBBF24;--warn-bg:rgba(251,191,36,.14);--warn-line:rgba(251,191,36,.32);--err:#FCA5A5;--err-bg:rgba(239,68,68,.16);--err-line:rgba(248,113,113,.34);--track:rgba(255,255,255,.08);color-scheme:dark}}
*{box-sizing:border-box}
body{margin:0;background:var(--bg);color:var(--text);font:14px/1.5 -apple-system,BlinkMacSystemFont,"SF Pro Text",Inter,"PingFang SC",sans-serif;-webkit-font-smoothing:antialiased}
:focus-visible{outline:2px solid var(--blue);outline-offset:2px;border-radius:6px}
header{position:sticky;top:0;z-index:2;display:flex;flex-wrap:wrap;align-items:center;gap:.6rem .75rem;padding:.72rem 1.4rem;background:var(--panel);border-bottom:1px solid var(--line)}
.brand{font-weight:700;letter-spacing:-.025em;font-size:1rem}
.pill{font:600 .72rem var(--mono);padding:.22rem .62rem;border-radius:999px;background:var(--ok-bg);color:var(--ok);white-space:nowrap}
.pill.blue{background:var(--blue-bg);color:var(--blue)}
.pill.warn{background:var(--warn-bg);color:var(--warn);border:1px solid var(--warn-line)}
.pill.err{background:var(--err-bg);color:var(--err);border:1px solid var(--err-line)}
.seg{display:inline-flex;flex-wrap:wrap;padding:3px;border:1px solid var(--muted);border-radius:999px;background:var(--track);gap:3px;max-width:100%}
.seg button{min-height:44px;min-width:44px;border:0;background:transparent;color:var(--muted);padding:.24rem .68rem;border-radius:999px;cursor:pointer;font-weight:600;font-size:.78rem;white-space:nowrap;transition:background .12s,color .12s}
.seg button:hover{background:var(--line-strong);color:var(--text)}
.seg button.on{background:var(--ink);color:var(--ink-fg)}
.btn{min-height:44px;min-width:44px;display:inline-flex;align-items:center;justify-content:center;border:1px solid var(--line);background:var(--panel);color:var(--text);padding:.3rem .78rem;border-radius:999px;cursor:pointer;font-weight:600;font-size:.78rem;text-decoration:none;white-space:nowrap;transition:border-color .14s,opacity .14s}
.btn:hover{border-color:var(--line-strong)}
.btn.primary,.btn.primary:hover{background:var(--ink);color:var(--ink-fg);border-color:var(--ink)}
.btn.primary:hover{opacity:.88}
.right{margin-left:auto;display:flex;align-items:center;gap:.48rem;flex-wrap:wrap}
main{max-width:82rem;margin:0 auto;padding:1.2rem 1.4rem 2rem;display:grid;grid-template-columns:minmax(0,1fr);gap:1rem}
.gate-banner{padding:.75rem 1rem;border-radius:12px;display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:.45rem .85rem;font-size:.84rem;font-weight:600;min-width:0;overflow-wrap:anywhere}
.gate-banner.open{background:var(--err-solid);color:var(--solid-fg)}
.gate-banner.paused{background:var(--warn-solid);color:var(--solid-fg)}
.gate-banner strong{display:block;font-size:1rem;letter-spacing:-.01em}
.gate-banner .hint{display:block;font-weight:500;opacity:.92;margin-top:.15rem}
.gate-banner .mono{font-size:.75rem;flex:none;white-space:nowrap}
.alerts{display:grid;gap:.45rem}.alert{padding:.65rem .9rem;border-radius:12px;font-weight:600;font-size:.84rem;display:flex;justify-content:space-between;align-items:center;gap:.75rem}
.alert.warning{background:var(--warn-bg);color:var(--warn);border:1px solid var(--warn-line)}.alert.critical{background:var(--err-bg);color:var(--err);border:1px solid var(--err-line)}
.alert>.mono{flex:none;white-space:nowrap}
.kpis{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,13rem),1fr));gap:.75rem}
.kpi{background:var(--panel);border:1px solid var(--line);border-radius:14px;padding:.92rem 1rem}
.kpi .label{font-size:.72rem;font-weight:600;color:var(--muted);text-transform:uppercase;letter-spacing:.03em}
.kpi .val{font-size:1.35rem;font-weight:700;font-variant-numeric:tabular-nums;margin-top:.15rem;letter-spacing:-.02em}
.kpi .sub{font-size:.75rem;color:var(--muted);font-family:var(--mono);margin-top:.12rem;overflow-wrap:anywhere}
#safety-kpis{grid-template-columns:repeat(auto-fit,minmax(min(100%,10rem),1fr));gap:.6rem}
#safety-kpis .kpi{background:var(--panel2);padding:.75rem .85rem;border-left:3px solid var(--line-strong)}
#safety-kpis .kpi.ok{border-left-color:var(--ok)}#safety-kpis .kpi.warn{border-left-color:var(--warn)}#safety-kpis .kpi.err{border-left-color:var(--err)}
#safety-kpis .val{font-size:1.02rem;line-height:1.3}
#safety-kpis .kpi.ok .val{color:var(--ok)}#safety-kpis .kpi.warn .val{color:var(--warn)}#safety-kpis .kpi.err .val{color:var(--err)}
.gate-cmds{margin-top:.8rem;display:grid;gap:.5rem}
.gate-cmds p{margin:0}
.cmd-row{display:grid;grid-template-columns:6.5rem minmax(0,1fr) auto;align-items:center;gap:.5rem .65rem}
.cmd-label{font-size:.78rem;font-weight:650}
.cmd{display:block;min-width:0;padding:.45rem .6rem;border-radius:8px;background:var(--panel2);border:1px solid var(--line);font:500 .72rem/1.45 var(--mono);color:var(--text);overflow-wrap:anywhere;white-space:pre-wrap}
#gate-cmds summary{display:flex;align-items:center;cursor:pointer;min-height:44px;width:fit-content;padding:0 .65rem;border:1px solid var(--muted);border-radius:8px}
#gate-cmds summary::before{content:"+";margin-right:.5rem}#gate-cmds[open] summary::before{content:"−"}
#copy-status:empty{display:none}
.grid{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,24rem),1fr));gap:1rem}
.card{background:var(--panel);border:1px solid var(--line);border-radius:14px;padding:1rem 1.15rem;min-width:0}
.card h2{margin:0 0 .75rem;font-size:.92rem;font-weight:680;display:flex;justify-content:space-between;align-items:center;gap:.5rem;flex-wrap:wrap;letter-spacing:-.015em}
.card-tools{display:flex;align-items:center;gap:.5rem;flex-wrap:wrap}
.bar-row{display:grid;grid-template-columns:minmax(0,9.5rem) minmax(4rem,1fr) auto;align-items:center;gap:.65rem;font-size:.8rem;margin:.5rem 0}
#windows .bar-row{grid-template-columns:minmax(0,max-content) minmax(6rem,1fr) auto}
#budgets .bar-row{grid-template-columns:minmax(0,max-content) minmax(6rem,1fr) auto}
#windows .bar-row>span:first-child{max-width:min(28rem,42vw)}
#budgets .bar-row>span:first-child{max-width:min(28rem,42vw)}
#by-auth .bar-row{grid-template-columns:minmax(0,10.5rem) minmax(4rem,1fr) auto}
.meter{height:7px;background:var(--track);border-radius:999px;overflow:hidden}
.meter>span{display:block;height:100%;background:var(--blue);border-radius:999px}.meter>span.ok{background:var(--ok)}.meter>span.warn{background:var(--warn)}.meter>span.err{background:var(--err)}
.mono{font-family:var(--mono)}.muted{color:var(--muted)}.small{font-size:.75rem}
.scroll{overflow-x:auto;-webkit-overflow-scrolling:touch}table{width:100%;border-collapse:collapse;font-size:.77rem}
th,td{padding:.44rem .48rem;border-bottom:1px solid var(--line);text-align:left;white-space:nowrap}
th{font-size:.7rem;color:var(--muted);font-weight:600}tr.err td{color:var(--err);background:var(--err-bg)}
td.route-cell,td:last-child{white-space:normal;overflow-wrap:anywhere;max-width:22rem}
.tag{display:inline-block;max-width:100%;overflow-wrap:anywhere;align-items:center;padding:.1rem .44rem;border-radius:999px;font:600 .68rem var(--mono);background:var(--track);color:var(--muted);margin-right:.22rem}
.tag.ok{background:var(--ok-bg);color:var(--ok)}.tag.warn{background:var(--warn-bg);color:var(--warn)}.tag.err{background:var(--err-bg);color:var(--err)}.tag.blue{background:var(--blue-bg);color:var(--blue)}
.bar-row>span{min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.account-row>span:last-child{white-space:normal;overflow-wrap:anywhere;min-width:0}
.account-label{display:flex;align-items:baseline;gap:.35rem;min-width:0;flex-wrap:wrap}.account-provider{min-width:0;white-space:normal;overflow-wrap:anywhere}.account-slot{white-space:nowrap;flex:none;color:var(--text)}
@media(max-width:768px){.account-row{grid-template-columns:minmax(0,1fr);gap:.26rem;margin:.72rem 0}.account-row>span:first-child,.account-row>span:last-child{max-width:none;white-space:normal;overflow-wrap:anywhere}.account-row .meter{grid-row:2;grid-column:1/-1}}
.alerts,.alert,.kpi{min-width:0;overflow-wrap:anywhere}
#cooldowns{display:flex;gap:.5rem;flex-wrap:wrap}
#cooldowns:empty,#alerts:empty,#serving-pill:empty,#gate-pill:empty,#gate-banner:empty{display:none}
.cooldown{display:flex;flex-wrap:wrap;align-items:center;gap:.65rem;max-width:100%;padding:.45rem .75rem;background:var(--warn-bg);color:var(--warn);border:1px solid var(--warn-line);border-radius:10px;font-weight:600}
.cooldown .mono,.prov-head>strong,.prov-head>.mono{min-width:0;overflow-wrap:anywhere}
.cooldown time{flex:none;font-variant-numeric:tabular-nums}
.prov-list{display:grid;gap:.5rem}
.prov-item{padding:.68rem .8rem;border-radius:12px;background:var(--panel2);border:1px solid var(--line);display:grid;gap:.28rem;min-width:0}
.prov-head{display:flex;align-items:center;flex-wrap:wrap;gap:.35rem .45rem}
.prov-meta{display:flex;align-items:center;flex-wrap:wrap;gap:.25rem .65rem;font-size:.74rem;color:var(--muted);overflow-wrap:anywhere}
.prov-cmd{display:inline-block;padding:.1rem .42rem;border-radius:6px;background:var(--track);color:var(--text);font:600 .7rem var(--mono);overflow-wrap:anywhere}
.dot{width:.48rem;height:.48rem;border-radius:50%;background:var(--line-strong);flex:none}
.dot.ok{background:var(--ok)}.dot.warn{background:var(--warn)}.dot.err{background:var(--err)}
.push{margin-left:auto}
.group-list{display:grid;gap:.45rem;margin-top:.65rem}
.group-item{padding:.62rem .8rem;border-radius:12px;background:var(--panel2);border:1px solid var(--line);display:grid;gap:.4rem}
.chain{display:flex;flex-wrap:wrap;gap:.32rem;align-items:center;font-size:.75rem}
.chain .node{display:inline-flex;align-items:center;gap:.25rem;padding:.16rem .48rem;border-radius:7px;background:var(--panel);border:1px solid var(--line);font-family:var(--mono);max-width:100%;overflow-wrap:anywhere}
.chain .node.first{border-color:var(--blue-line);background:var(--blue-bg);color:var(--blue)}
.chain .node.first .tag:not(.ok){color:var(--text)}
.chain .node.is-err{border-color:var(--err-line);background:var(--err-bg);color:var(--err)}
.chain .node.is-err .tag{background:var(--panel);color:var(--err)}
.chain .node.is-warn{border-color:var(--warn-line);background:var(--warn-bg);color:var(--warn)}
.chain .node.is-warn .tag{background:var(--panel);color:var(--warn)}
.failover-list{list-style:none;margin:.65rem 0 0;padding:0;display:grid;gap:.32rem;font-size:.76rem}
.failover-list li{display:flex;flex-wrap:wrap;gap:.25rem .45rem;align-items:baseline;overflow-wrap:anywhere}
.task-list,.ext-list{display:grid;gap:.55rem}
.task-item,.ext-item{padding:.68rem .82rem;border-radius:12px;background:var(--panel2);border:1px solid var(--line);display:grid;gap:.34rem;min-width:0}
.task-head{display:flex;flex-wrap:wrap;justify-content:space-between;gap:.25rem .65rem;font-size:.8rem}
.ext-toolbar{display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:.5rem;margin-bottom:.65rem}
.ext-sub{margin:.75rem 0 .45rem;font-size:.78rem;font-weight:650;color:var(--muted);text-transform:uppercase;letter-spacing:.03em}
.hidden{display:none}
@media(max-width:640px){
 td.route-cell{min-width:10.5rem}
 td:last-child{min-width:12rem}
}
@media(max-width:600px){
 header{position:static;padding:.72rem;gap:.5rem}.right{margin:0;gap:.42rem}
 main{padding:.8rem .75rem 1.4rem}.card{padding:.88rem}
 .bar-row,#by-auth .bar-row,#windows .bar-row,#budgets .bar-row{grid-template-columns:minmax(0,1fr);gap:.26rem;margin:.72rem 0}
 .bar-row>span:first-child,.bar-row>span:last-child{max-width:none!important;white-space:normal;overflow-wrap:anywhere}
 .bar-row .meter{grid-row:3;grid-column:1/-1}
 .gate-banner{font-size:.9rem}
 .cmd-row{grid-template-columns:minmax(0,1fr) auto}.cmd-row .cmd{grid-column:1/-1;grid-row:2}
 .push{margin-left:0}
}
#storage-health{display:flex;align-items:center;flex-wrap:wrap;gap:.5rem .85rem;overflow-wrap:anywhere}
#storage-health:empty{display:none}
#storage-health .pill{white-space:normal;max-width:100%}
#storage-health code{white-space:normal;user-select:all}
#activity,#flight-detail{display:flex;align-items:center;flex-wrap:wrap;gap:.45rem .8rem}
#activity{background:var(--panel2);border-radius:12px;padding:.7rem 1rem;font-weight:600}
#flight-count{font:700 1.1rem var(--mono)}
#flight-detail span{font:500 .8rem var(--mono);overflow-wrap:anywhere;color:var(--ok)}
#retry{color:var(--err);margin-left:auto}
[hidden],#retry:empty,#flight-detail:empty{display:none}
#serving-pill{white-space:normal;overflow-wrap:anywhere;max-width:100%}
.btn:not(.primary),.btn:not(.primary):hover{border:1px solid var(--muted)}
input[type=checkbox]{appearance:none;border:2px solid var(--muted);border-radius:6px;width:18px;height:18px;flex:none;margin:0;cursor:pointer}
input:checked{background:var(--ink);border-color:var(--ink)}
input:checked::before{content:"✓";display:block;text-align:center;font:700 13px/14px sans-serif;color:var(--ink-fg)}
.right label{display:inline-flex;align-items:center;gap:8px;min-height:44px;min-width:44px;padding:0 12px;cursor:pointer}
@media(max-width:600px){
 .kpis{grid-template-columns:repeat(2,minmax(0,1fr))}
 .seg{border-radius:14px;gap:4px;padding:4px}
 #trace-filter{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));width:100%}
 #trace-filter button{padding-inline:.25rem}
 .card-tools{min-width:0;max-width:100%}
 .cmd-row .cmd{min-height:44px}
 .cmd-row{min-width:0}
 .kpi,#safety-kpis .kpi{padding:.6rem}
 .kpi .val{font-size:1.08rem}
}
@media(prefers-reduced-motion:reduce){*{transition:none!important;animation:none!important}}
</style>
</head>
<body>
<header>
  <span class="brand">Magpie-Rust</span>
  <span class="pill" id="live-pill">LIVE</span>
  <span class="pill" id="gate-pill"></span>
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
  <section id="activity">
    <span data-label="flight"></span><strong id="flight-count">—</strong>
    <div id="flight-detail"></div>
    <span id="retry" role="status" aria-live="polite"></span>
  </section>
  <div id="gate-banner" role="alert" aria-live="polite"></div>
  <section class="card" id="safety-card" aria-labelledby="safety-title">
    <h2 id="safety-title"><span data-label="safety"></span><span class="small muted mono" id="safety-sub"></span></h2>
    <div class="kpis" id="safety-kpis"></div>
    <details class="gate-cmds hidden" id="gate-cmds">
      <summary data-label="gateCommands"></summary>
      <div class="gate-cmds">
      <p class="small muted"><span data-label="gateReadOnly"></span> <code class="prov-cmd">CTRL</code> <span data-label="gateCtrlHint"></span></p>
      <div class="cmd-row"><span class="cmd-label" id="pause-label" data-label="pauseCmd"></span><code class="cmd" tabindex="0" id="gate-pause-cmd"></code><button class="btn" type="button" aria-labelledby="pause-label pause-copy" id="pause-copy" data-copy="gate-pause-cmd" data-label="copy"></button></div>
      <div class="cmd-row"><span class="cmd-label" id="resume-label" data-label="resumeCmd"></span><code class="cmd" tabindex="0" id="gate-resume-cmd"></code><button class="btn" type="button" aria-labelledby="resume-label resume-copy" id="resume-copy" data-copy="gate-resume-cmd" data-label="copy"></button></div>
      <p class="small muted" id="copy-status" role="status" aria-live="polite"></p>
      </div>
    </details>
  </section>
  <div class="alerts" id="alerts"></div>
  <div id="cooldowns"></div>
  <section class="card hidden" id="pool-card">
    <h2><span data-label="pool"></span><span class="small muted mono" id="pool-sub"></span></h2>
    <div class="prov-list" id="providers"></div>
    <div class="group-list" id="groups"></div>
    <ul class="failover-list" id="failovers"></ul>
  </section>
  <section class="kpis" id="kpis"></section>
  <div class="small muted" data-label="estimate"></div>
  <section id="storage-health" class="card small" role="status" aria-live="polite"></section>
  <section class="card hidden" id="by-auth-card" data-section="by-auth">
    <h2><span data-label="byAuth"></span><span class="small muted mono" id="by-auth-sub"></span></h2>
    <div id="by-auth"></div>
  </section>
  <section class="card hidden" id="by-account-card" data-section="by-account">
    <h2><span data-label="byAccount"></span><span class="small muted mono" id="by-account-sub"></span></h2>
    <div id="by-account"></div>
  </section>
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
  <section class="card hidden" id="budgets-card">
    <h2><span data-label="budgets"></span><span class="small muted mono" id="budgets-sub"></span></h2>
    <div id="budgets"></div>
  </section>
  <section class="card"><h2><span data-label="windows"></span><span class="small muted mono" data-label="thresholds"></span></h2><div id="windows"></div></section>
  <section class="card hidden" id="extensions-card">
    <h2><span data-label="extensions"></span><span class="small muted mono" id="ext-sub"></span></h2>
    <div class="ext-toolbar" id="ext-toolbar"></div>
    <div class="ext-list" id="mcp-list"></div>
    <div id="plugin-list"></div>
  </section>
  <section class="card">
    <h2>
      <span id="trace-title" data-label="stream"></span>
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
    <div class="scroll" tabindex="0"><table aria-labelledby="trace-title"><thead><tr><th data-label="local"></th><th data-label="clientCol"></th><th data-label="route"></th><th data-label="status"></th><th data-label="duration"></th><th data-label="tokens"></th><th data-label="cost"></th><th data-label="flags"></th></tr></thead><tbody id="trace-body"></tbody></table></div>
  </section>
</main>
<script>
let win="today",errOnly=false,traceFilter="all",extClient="all",traces=[],quota={},statusData={},cooldowns=[],connected=false;
const $=id=>document.getElementById(id);
const MCP_CLIENTS=[["all","All"],["claude","Claude"],["codex","Codex"],["opencode","OpenCode"],["gemini","Gemini"],["cursor","Cursor"],["openwork","OpenWork"]];
const labels={
  flight:["In flight","进行中","進行中"],providerSlots:["Provider","供应商","供應商"],clientSlots:["Client","客户端","用戶端"],
  retry:["Update failed · Retrying…","更新失败 · 正在重试…","更新失敗 · 正在重試…"],
  storage:["Ledger Storage Health","账本存储健康","帳本儲存健康"],
  activeFile:["Active","活跃文件","使用中檔案"],archive:["Archive","压缩归档","壓縮封存"],
  coldDays:["days","天","天"],storageOk:["Healthy","正常","正常"],
  backupDegraded:["Backup missing or damaged","备份缺失或损坏","備份遺失或損壞"],
  backupUsed:["Using backup","已启用备份","已啟用備份"],
  pending:["Rotation pending","等待轮转","等待輪替"],
  unreadable:["Read failed","读取失败","讀取失敗"],
  skippedRows:["Skipped lines","跳过行数","略過行數"],
  today:["Today","今天","今天"],all:["All","全部","全部"],errors:["Errors only","仅错误","僅錯誤"],export:["Export CSV","导出 CSV","匯出 CSV"],
  refresh:["Refresh","刷新","重新整理"],byAuth:["Subscription vs API Key","订阅 OAuth vs API Key","訂閱 OAuth vs API Key"],
  authSub:["Subscription (OAuth)","订阅 OAuth","訂閱 OAuth"],authApi:["API Key","API Key","API Key"],authPass:["Passthrough","透传认证","透傳認證"],byAccount:["By Account / Key Slot","按账号 / Key 槽位","按帳號 / Key 槽位"],accountSlot:["Account slot","账号槽位","帳號槽位"],keySlot:["Key slot","Key 槽位","Key 槽位"],unslottedAccount:["Unslotted account","未分槽账号","未分槽帳號"],inShort:["in","输入","輸入"],outShort:["out","输出","輸出"],cacheReadShort:["cache rd","缓存读","快取讀"],cacheWriteShort:["cache wr","缓存写","快取寫"],
  provider:["By Provider","按 Provider","按 Provider"],model:["By Model","按模型","按模型"],client:["By Client","按客户端","按用戶端"],
  budgets:["USD & Token Budgets","USD 与 Token 预算","USD 與 Token 預算"],
  pool:["Providers, OAuth & Failover","Provider、订阅 OAuth 与故障转移","Provider、訂閱 OAuth 與容錯移轉"],
  extensions:["MCP & Plugins","MCP 与本地插件","MCP 與本地外掛"],
  extMcp:["MCP servers","MCP 服务","MCP 服務"],extPlugins:["Local plugins","本地插件","本地外掛"],extRoutes:["Plugin routes","插件模型路由","外掛模型路由"],
  extAllClients:["All clients","全部客户端","全部用戶端"],extVisible:["Visible","可见","可見"],extHidden:["Hidden","隐藏","隱藏"],
  extEnabled:["Enabled","已启用","已啟用"],extDisabled:["Disabled","已停用","已停用"],extKeyReq:["Key required","需密钥","需金鑰"],
  tasks:["Task budgets","单任务预算进度","單任務預算進度"],
  windows:["Upstream quotas & rate limits","上游配额与限流","上游額度與限流"],thresholds:["80% warn / 90% crit","80% 警告 / 90% 嚴重","80% 警告 / 90% 嚴重"],
  stream:["Live requests","实时请求","即時請求"],filterAll:["All","全部","全部"],filterErrors:["Errors","错误","錯誤"],
  filterFailover:["Failovers","故障转移","容錯移轉"],filterBlocked:["Blocked","拦截","攔截"],
  local:["Local time","本地时间","本地時間"],clientCol:["Client","客户端","用戶端"],route:["Route","路由","路由"],status:["Status","状态","狀態"],
  duration:["TTFB / Total","首字节 / 总耗时","首字節 / 總耗時"],tokens:["Tokens (In / Out / Cache)","Token（输入 / 输出 / 缓存）","Token（輸入 / 輸出 / 快取）"],
  cost:["Cost","费用","費用"],flags:["Flags","标记","標記"],empty:["No traffic in this window.","此时段暂无请求。","此時段暫無請求。"],
  noRequests:["No requests yet.","暂无请求。","暫無請求。"],noLimits:["No quota or rate-limit data yet.","暂无配额或限流数据。","暫無額度或限流資料。"],
  spend:["Estimated cost","估算费用","估算費用"],estimate:["Costs are estimates for reference only and may differ from actual billing.","费用仅供估算参考，不等同于实际账单扣款。","費用僅供估算參考，不等同於實際帳單扣款。"],
  unpriced:["Unpriced","未定价","未定價"],requests:["client requests","次客户端请求","次用戶端請求"],attempts:["upstream attempts","次上游尝试","次上游嘗試"],
  io:["Tokens (In / Out)","Token（输入 / 输出）","Token（輸入 / 輸出）"],total:["Total","总计","總計"],cache:["Cache savings","缓存节省","快取節省"],hit:["Hit rate","命中率","命中率"],
  burn:["Burn rate","消耗速率","消耗速率"],observed:["Observed","观察时长","觀察時間"],cooldown:["Cooling down","冷却中","冷卻中"],
  partialCooldown:["Partial cooldown","部分冷却","部分冷卻"],
  cooldown429:["Rate limit (429)","限流 (429)","限流 (429)"],
  cooldownQuota:["Quota exhausted","额度耗尽","額度耗盡"],
  cooldownAuth:["Sign-in required","需重新登录","需重新登入"],
  cooldownDisabled:["Upstream account disabled","上游账户已停用","上游帳戶已停用"],
  cooldownTemporary:["Upstream failure","上游故障","上游故障"],
  modelScope:["Model","模型","模型"],keyScope:["Key slot","密钥槽位","金鑰槽位"],
  subscription:["Subscription OAuth","订阅 OAuth","訂閱 OAuth"],
  apiKey:["API key","API 密钥","API 金鑰"],
  keyConfigured:["Key configured","密钥已配置","金鑰已設定"],
  keyMissing:["Key missing","未配置密钥","未設定金鑰"],
  credentialsMissing:["Credentials missing","缺少凭据","缺少憑證"],
  passthroughAuth:["Client credentials","透传客户端凭据","透傳用戶端憑證"],
  gateCommands:["Show terminal commands","终端操作命令","終端操作指令"],
  privacyGuard:["Privacy redaction","隐私脱敏","隱私脫敏"],
  guardOn:["Enabled","已启用","已啟用"],guardOff:["Off","已关闭","已關閉"],
  redacted:["redacted","次脱敏","次脫敏"],restored:["restored","次还原","次還原"],
  resets:["Resets in","重置倒计时","重置倒數"],left:["left","剩余","剩餘"],connected:["SSE connected","SSE 已连接","SSE 已連線"],reconnecting:["Reconnecting…","正在重连…","正在重連…"],
  light:["Light","亮色","淺色"],dark:["Dark","暗色","深色"],read:["Read","读取","讀取"],write:["Write","写入","寫入"],
  serving:["Serving","当前服务","目前服務"],disabled:["Disabled","已停用","已停用"],hybrid:["Hybrid · Sub → API","混合 · 订阅→API","混合 · 訂閱→API"],
  valid:["Valid","有效","有效"],expiring:["Expiring soon","即将过期","即將過期"],expired:["Expired","已过期","已過期"],
  refreshReq:["Refresh needed","待刷新","待更新"],relogin:["Relogin required","需重新登录","需重新登入"],
  degraded:["Degraded","刷新异常","更新異常"],healthy:["Refresh ok","刷新健康","更新健康"],
  ready:["Auto-refresh ready","自动刷新就绪","自動更新就緒"],manual:["Re-import only","仅手动导入","僅手動匯入"],
  expIn:["expires in","过期倒计时","過期倒數"],expAgo:["expired","已过期","已過期"],src:["source","来源","來源"],
  reqBudget:["Requests","请求预算","請求預算"],bytesBudget:["Input bytes","输入字节","輸入位元組"],
  gateArmed:["Gate armed","急停已就绪","急停已就緒"],
  gateStoppedPill:["STOPPED · 503","已急停 · 503","已急停 · 503"],
  gatePausedPill:["PAUSED · 503","已暂停 · 503","已暫停 · 503"],
  gateOpenBanner:["Emergency stop — every new request returns HTTP 503 and in-flight streams were aborted.","紧急停止 — 所有新请求返回 HTTP 503，进行中的流已中止。","緊急停止 — 所有新請求回傳 HTTP 503，進行中的串流已中止。"],
  gatePausedBanner:["Gateway paused — new requests return HTTP 503. Requests already running finish normally.","网关已暂停 — 新请求返回 HTTP 503，已在进行的请求会正常完成。","閘道已暫停 — 新請求回傳 HTTP 503，已在進行的請求會正常完成。"],
  gateResumeHint:["This page is read-only. Resume with the command under Safety controls or the paired Android companion.","本页面只读。请使用“安全控制”下的命令或已配对的 Android 伴侣应用恢复。","本頁面唯讀。請使用「安全控制」下的指令或已配對的 Android 夥伴應用恢復。"],
  gateReadOnly:["This dashboard is read-only and cannot change the gate. In a terminal, set","此面板只读，无法修改闸门。请在终端中将","此面板唯讀，無法修改閘門。請在終端機中將"],
  gateCtrlHint:["to the directory passed to --control-dir, then run:","设为启动时 --control-dir 指定的目录，然后运行：","設為啟動時 --control-dir 指定的目錄，然後執行："],
  pauseCmd:["Pause","暂停","暫停"],resumeCmd:["Resume","恢复","恢復"],
  copy:["Copy","复制","複製"],copied:["Copied to clipboard.","已复制到剪贴板。","已複製到剪貼簿。"],
  copyFailed:["Copy blocked by the browser. The command is selected; press Ctrl+C / ⌘C.","浏览器阻止了复制。命令已选中，请按 Ctrl+C / ⌘C。","瀏覽器阻擋了複製。指令已選取，請按 Ctrl+C / ⌘C。"],
  safety:["Safety controls","安全控制","安全控制"],
  safetySub:["Live guard configuration","实时保护配置","即時保護設定"],
  gateState:["Pause gate","暂停开关","暫停開關"],
  perTaskBytes:["input per task","每个任务的输入量","每個任務的輸入量"],
  loopGuard:["Loop guard","防循环","防迴圈"],
  requestBudget:["Per-task request cap","单任务请求上限","單任務請求上限"],
  maxAttempts:["Attempts per request","每请求尝试次数","每請求嘗試次數"],
  active:["Running","运行中","執行中"],
  paused:["Paused","已暂停","已暫停"],
  open:["Stopped","已急停","已急停"],
  activeSub:["New requests allowed","允许新请求","允許新請求"],
  blockedSub:["New requests get HTTP 503","新请求返回 HTTP 503","新請求回傳 HTTP 503"],
  noGate:["Not configured","未配置","未設定"],
  noGateSub:["Start with --control-dir to enable","使用 --control-dir 启动以启用","使用 --control-dir 啟動以啟用"],
  identical:["identical requests","次相同请求","次相同請求"],
  within:["within","时间窗","時間窗"],
  dupOff:["Duplicate blocking off","已关闭重复拦截","已關閉重複攔截"],
  perTask:["requests per X-Magpie-Task-Id","次/每个 X-Magpie-Task-Id","次/每個 X-Magpie-Task-Id"],
  attemptsUnit:["attempts","次","次"],
  oneAttempt:["attempt","次","次"],
  retriesUnit:["retries on connect failure","次连接失败重试","次連線失敗重試"],
  used:["used","已用","已用"],
  of:["of","/","/"],
  unavailable:["Unavailable","不可用","不可用"]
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
function syncButtons(){
  for(const button of document.querySelectorAll(".seg button")){
    button.setAttribute("aria-pressed",String(button.classList.contains("on")));
  }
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
// API values are untrusted: coerce before any arithmetic, .toFixed or CSS width.
// fin() -> finite number or null; num() -> finite number or 0; arr()/obj() -> safe containers.
const fin=v=>{if(v==null||typeof v==="boolean"||typeof v==="object"||(typeof v==="string"&&!v.trim()))return null;const n=Number(v);return Number.isFinite(n)?n:null};
const num=v=>fin(v)??0;
const arr=v=>Array.isArray(v)?v.filter(x=>x&&typeof x==="object"):[];
const obj=v=>v&&typeof v==="object"&&!Array.isArray(v)?v:{};
// Display strings: only strings and finite numbers render; objects/arrays/NaN become "".
const str=v=>typeof v==="string"?v:typeof v==="number"&&Number.isFinite(v)?String(v):"";
const tokOf=b=>{b=obj(b);return fin(b.total_tokens)??(num(b.input_tokens)+num(b.output_tokens))};
// Percent from the API, else used/limit when both are finite and limit > 0, else null.
const pctOf=(p,used,limit)=>{let x=fin(p);if(x==null){const u=fin(used),l=fin(limit);x=u!=null&&l!=null&&l>0?u/l*100:null}return x==null?null:Math.max(0,x)};
const pctTxt=(x,d=1)=>x==null?"—":x.toFixed(d)+"%";
const pctW=x=>Math.min(100,Math.max(0,x||0));
const pctCls=x=>x==null?"":x>=90?"err":x>=80?"warn":"ok";
const fmtTok=v=>{const n=Math.max(0,num(v));return n>=1e6?(n/1e6).toFixed(2)+"M":n>=1e3?(n/1e3).toFixed(1)+"k":String(Math.round(n))};
const fmtBytes=v=>{const n=Math.max(0,num(v));return n>=1048576?(n/1048576).toFixed(1)+" MiB":n>=1024?(n/1024).toFixed(1)+" KiB":Math.round(n)+" B"};
const fmtUsd=v=>{const n=num(v);return n<=0?"$0.0000":n<0.01?"$"+n.toFixed(6):n<1?"$"+n.toFixed(4):"$"+n.toFixed(2)};
const cost=b=>{b=obj(b);return b.priced===false||b.unpriced_requests?(num(b.cost_usd)>0?fmtUsd(b.cost_usd)+" + ":"")+t("unpriced"):fmtUsd(b.cost_usd)};
const fmtSec=v=>{const f=fin(v);if(f==null)return "";const s=Math.max(0,Math.round(f));return s>=86400?Math.floor(s/86400)+"d "+Math.floor((s%86400)/3600)+"h":s>=3600?Math.floor(s/3600)+"h "+Math.floor((s%3600)/60)+"m":s>=60?Math.floor(s/60)+"m "+(s%60)+"s":s+"s"};
const fmtTime=v=>{const ms=fin(v);if(ms==null)return "—";const d=new Date(ms);if(Number.isNaN(d.getTime()))return "—";return[d.getHours(),d.getMinutes(),d.getSeconds()].map(x=>String(x).padStart(2,"0")).join(":")};
function renderBars(el,map){
  const entries=Object.entries(obj(map)).map(([k,b])=>[k,obj(b)]).sort((a,b)=>tokOf(b[1])-tokOf(a[1]));
  if(!entries.length){el.innerHTML='<p class="muted small">'+t("empty")+'</p>';return;}
  const max=Math.max(1,...entries.map(([,b])=>tokOf(b)));
  el.innerHTML=entries.map(([name,b])=>{
    const tot=tokOf(b),pct=pctW(Math.round((tot/max)*100));
    const tip=`in ${fmtTok(b.input_tokens)} · out ${fmtTok(b.output_tokens)} · cache rd ${fmtTok(b.cache_read_tokens)} / wr ${fmtTok(b.cache_write_tokens)}`;
    return `<div class="bar-row"><span class="mono" title="${esc(name+" — "+tip)}">${esc(name)}</span><div class="meter"><span style="width:${pct}%"></span></div><span class="mono small muted" title="${esc(tip)}">${fmtTok(tot)} · ${cost(b)}</span></div>`;
  }).join("");
}
function renderByAuth(map){
  const entries=Object.entries(obj(map)).map(([k,b])=>[k,obj(b)]).filter(([,b])=>num(b.requests)>0||tokOf(b)>0);
  $("by-auth-card").classList.toggle("hidden",!entries.length);
  if(!entries.length)return;
  const max=Math.max(1,...entries.map(([,b])=>tokOf(b)));
  const totalTok=entries.reduce((s,[,b])=>s+tokOf(b),0);
  $("by-auth-sub").textContent=`${fmtTok(totalTok)} tok`;
  $("by-auth").innerHTML=entries.map(([k,b])=>{
    const label=k==="subscription"?t("authSub"):k==="api_key"?t("authApi"):k==="passthrough"?t("authPass"):k;
    const cls=k==="subscription"?"ok":"";
    const tot=tokOf(b),pct=pctW(Math.round((tot/max)*100));
    const reqs=Math.round(fin(b.client_requests)??num(b.requests));
    const fo=num(b.failovers)>0?` · ${Math.round(num(b.failovers))} fo`:"";
    return `<div class="bar-row"><span title="${esc(label)}"><span class="tag ${k==="subscription"?"ok":"blue"}">${esc(k==="subscription"?"SUB":k==="api_key"?"API":k)}</span>${esc(label)}</span><div class="meter"><span class="${cls}" style="width:${pct}%"></span></div><span class="mono small muted">${fmtTok(tot)} · ${reqs} req${fo} · ${cost(b)}</span></div>`;
  }).join("");
}
function renderByAccount(map,providers){
  const entries=Object.entries(obj(map)).map(([k,b])=>[k,obj(b)]).filter(([,b])=>num(b.requests)>0||tokOf(b)>0);
  $("by-account-card").classList.toggle("hidden",!entries.length);
  if(!entries.length){
    $("by-account").innerHTML="";
    $("by-account-sub").textContent="";
    return;
  }
  const max=Math.max(1,...entries.map(([,b])=>tokOf(b)));
  const totalTok=entries.reduce((s,[,b])=>s+tokOf(b),0);
  $("by-account-sub").textContent=`${fmtTok(totalTok)} tok`;
  $("by-account").innerHTML=entries.map(([key,b])=>{
    // Keep account attribution useful without exposing phone numbers, emails or keys.
    // K1/K2 are trusted slot metadata from the ledger. Never infer a slot from row order.
    const raw=str(key), match=/^(.*?) \(([^()]*)\)$/.exec(raw);
    const candidate=match?match[1]:"", providerMap=obj(providers);
    const provider=Object.prototype.hasOwnProperty.call(providerMap,candidate)?candidate:null;
    const account=match?match[2].trim():"";
    const keyFormat=/^key([1-9][0-9]*)\/([1-9][0-9]*)$/i.exec(account);
    const shortFormat=/^K([1-9][0-9]*)$/.exec(account);
    const trustedSlot=keyFormat && Number(keyFormat[1])<=Number(keyFormat[2])
      ? t("keySlot")+" "+Number(keyFormat[1])+"/"+Number(keyFormat[2])
      : shortFormat ? t("keySlot")+" "+Number(shortFormat[1]) : null;
    const tot=tokOf(b),pct=pctW(Math.round((tot/max)*100));
    const attempts=Math.round(fin(b.upstream_attempts)??num(b.requests));
    const failoverCount=Math.round(num(b.failovers));
    const clientRequests=fin(b.client_requests);
    const reqs=Math.round(clientRequests==null?Math.max(0,attempts-failoverCount):clientRequests);
    const fo=failoverCount>0?` · ${failoverCount} fo`:"";
    const detail=`${reqs} req · ${attempts} ${t("attempts")} · ${t("inShort")} ${fmtTok(b.input_tokens)} / ${t("outShort")} ${fmtTok(b.output_tokens)} · ${t("cacheReadShort")} ${fmtTok(b.cache_read_tokens)} / ${t("cacheWriteShort")} ${fmtTok(b.cache_write_tokens)}${fo} · ${cost(b)}`;
    return `<div class="bar-row account-row"><span class="account-label"><span class="account-provider">${esc(provider||"")}</span><span class="account-slot">${esc(provider&&trustedSlot?trustedSlot:t("unslottedAccount"))}</span></span><div class="meter"><span style="width:${pct}%"></span></div><span class="mono small muted" title="${esc(detail)}">${esc(detail)}</span></div>`;
  }).join("");
}
function renderBudgets(list){
  const budgets=arr(list);
  $("budgets-card").classList.toggle("hidden",!budgets.length);
  if(!budgets.length)return;
  $("budgets-sub").textContent=`${budgets.length}`;
  $("budgets").innerHTML=budgets.map(b=>{
    const pct=pctOf(b.used_percent,b.used,b.limit),cls=pctCls(pct);
    const isUsd=b.unit==="USD";
    const usedStr=isUsd?fmtUsd(b.used):fmtTok(b.used);
    const limStr=fin(b.limit)==null?"—":isUsd?fmtUsd(b.limit):fmtTok(b.limit);
    const resetStr=b.reset_in_seconds!=null?` · ${t("resets")} ${fmtSec(b.reset_in_seconds)}`:"";
    return `<div class="bar-row"><span class="mono" title="${esc(str(b.name)+" · "+str(b.scope))}">${esc(str(b.name))} · ${esc(str(b.scope))}</span><div class="meter"><span class="${cls}" style="width:${pctW(pct)}%"></span></div><span class="mono small">${usedStr} ${t("of")} ${limStr}${isUsd?"":" tok"} · ${pctTxt(pct)} ${t("used")}${resetStr}</span></div>`;
  }).join("");
}
function renderTraces(){
  const flagsOf=r=>Array.isArray(r.flags)?r.flags.map(str).filter(Boolean):[];
  const list=traces.filter(r=>{
    const isErr=num(r.status)>=400||r.blocked||flagsOf(r).includes("incomplete_stream");
    if(errOnly||traceFilter==="errors")return isErr;
    if(traceFilter==="failover")return flagsOf(r).includes("failover")||Boolean(r.failover_from);
    if(traceFilter==="blocked")return Boolean(r.blocked);
    return true;
  }).slice().reverse().slice(0,80);
  $("trace-body").innerHTML=list.length?list.map(r=>{
    const isErr=num(r.status)>=400||r.blocked||flagsOf(r).includes("incomplete_stream");
    const prov=str(r.provider),routed=str(r.routed_model),reqModel=str(r.request_model);
    const target=prov?(routed?`${prov}/${routed}`:prov):str(r.path);
    const route=reqModel&&reqModel!==routed&&reqModel!==target?`${reqModel} → ${target}`:target;
    const flags=flagsOf(r).map(f=>{
      const text=f==="failover"&&str(r.failover_from)?`failover:${str(r.failover_from)}${str(r.failover_reason)?"("+str(r.failover_reason)+")":""}`:f;
      return `<span class="tag ${f.includes("blocked")||f==="incomplete_stream"?"err":f==="failover"?"warn":"blue"}">${esc(text)}</span>`;
    }).join("");
    const result=isErr?`<span class="tag err">${esc(str(r.reason)||str(r.status)||"error")}</span>${flags}`:flags||'<span class="muted">ok</span>';
    return `<tr class="${isErr?"err":""}"><td class="mono">${fmtTime(r.time_unix_ms)}</td><td>${esc(str(r.client)||str(r.agent)||"Generic")}</td><td class="mono route-cell">${esc(route)}${str(r.account)?` <span class="muted">(${esc(str(r.account))})</span>`:""}</td><td class="mono">${esc(str(r.status)||"—")}</td><td class="mono">${fin(r.ttfb_ms)!=null?Math.round(fin(r.ttfb_ms))+"ms / ":""}${Math.round(num(r.duration_ms))}ms</td><td class="mono">${fmtTok(r.input_tokens)} / ${fmtTok(r.output_tokens)} / ${fmtTok(r.cache_read_tokens)}</td><td class="mono">${cost(r)}</td><td>${result}</td></tr>`;
  }).join(""):'<tr><td colspan="8" class="muted">'+t("noRequests")+'</td></tr>';
}
function activeCooldowns(now){
  return cooldowns.filter(cd=>num(cd.until_unix_ms)>now&&str(cd.provider));
}
function cooldownReason(cd){
  switch(str(cd.reason)){
    case "http_429": return t("cooldown429");
    case "quota_exhausted": return t("cooldownQuota");
    case "http_401": case "http_403": case "oauth_refresh_failed": return t("cooldownAuth");
    case "account_disabled": return t("cooldownDisabled");
    default: return t("cooldownTemporary");
  }
}
function cooldownSlot(cd){
  return /#key(\d+\/\d+)$/.exec(str(cd.key))?.[1]||"";
}
function renderCooldowns(){
  const now=Date.now();
  $("cooldowns").innerHTML=activeCooldowns(now).map(cd=>{
    const scopes=[str(cd.model)?`${t("modelScope")}: ${str(cd.model)}`:"",cooldownSlot(cd)?`${t("keyScope")}: ${cooldownSlot(cd)}`:""].filter(Boolean);
    return `<div class="cooldown"><strong class="mono">${esc(cd.provider)}</strong><span>${esc([cooldownReason(cd),...scopes].join(" · "))}</span><time>${fmtSec(Math.ceil((cd.until_unix_ms-now)/1000))}</time></div>`;
  }).join("");
  let expired=false;
  for(const el of document.querySelectorAll(".prov-cd[data-until]")){
    const rem=Number(el.dataset.until)-now;
    if(rem<=0)expired=true;
    else{const tm=el.querySelector("time");if(tm)tm.textContent=fmtSec(Math.ceil(rem/1000));}
  }
  if(expired)renderStatusPanels();
}
function oauthBadgeParts(p){
  if(p.auth!=="oauth")return null;
  const o=obj(p.oauth);
  const st=o.status||(o.configured?"valid":"missing");
  const stKey=str(st);
  const stMap={valid:["ok",t("valid")],expiring_soon:["warn",t("expiring")],refresh_required:["warn",t("refreshReq")],expired:["err",t("expired")],missing:["err",t("credentialsMissing")]}[stKey]||["",stKey];
  const h=obj(o.refresh_health);
  const hState=h.state||(o.has_refresh_token?"ready":"manual");
  const errCode=str(h.last_error_code);
  const hLabel={healthy:t("healthy"),ready:t("ready"),relogin_required:t("relogin"),degraded:errCode?`${t("degraded")} · ${errCode}`:t("degraded"),expiring_soon:t("expiring"),manual:t("manual")}[hState]||hState;
  const expSecs=fin(o.expires_in_seconds)??(fin(o.expires_at_unix_s)!=null?Math.round(fin(o.expires_at_unix_s)-Date.now()/1000):null);
  const expText=expSecs!=null?(expSecs>=0?`${t("expIn")} ${fmtSec(expSecs)}`:`${t("expAgo")} ${fmtSec(Math.abs(expSecs))}`):"";
  const oProv=str(o.provider)||"codex";
  const cmdHint=hState==="relogin_required"?`magpie-rust auth import ${oProv}`:(hState==="degraded"||st==="expired"||st==="refresh_required")?(o.has_refresh_token&&str(p.name)?`magpie-rust auth refresh ${str(p.name)}`:`magpie-rust auth import ${oProv}`):"";
  return {st,stCls:stMap[0],stLabel:str(stMap[1]),kind:str(o.provider)||"oauth",src:str(o.import_source),plan:str(o.plan),hState,hLabel,errCode,expText,cmdHint};
}
function renderGate(gate){
  const live=$("live-pill"),gp=$("gate-pill"),gb=$("gate-banner");
  if(gate==="open"){
    live.className="pill err";live.textContent=t("gateStoppedPill");
    gp.textContent="";gp.className="pill";
    gb.className="gate-banner open";
    gb.innerHTML=`<span><strong>${esc(t("open"))} · HTTP 503</strong>${esc(t("gateOpenBanner"))}<span class="hint">${esc(t("gateResumeHint"))}</span></span>`;
  }else if(gate==="paused"){
    live.className="pill warn";live.textContent=t("gatePausedPill");
    gp.textContent="";gp.className="pill";
    gb.className="gate-banner paused";
    gb.innerHTML=`<span><strong>${esc(t("paused"))} · HTTP 503</strong>${esc(t("gatePausedBanner"))}<span class="hint">${esc(t("gateResumeHint"))}</span></span>`;
  }else{
    live.className="pill";live.textContent="LIVE";
    gp.className="pill";gp.textContent=gate==="active"?t("gateArmed"):"";
    gb.className="";gb.innerHTML="";
  }
}
// The gateway exposes no write route (src/gate.rs: "No administrative routes on the proxy").
// These commands do what mobile/companion.py does: keep the epoch, replace the file atomically.
const GATE_PAUSE_CMD=`G="$CTRL/magpie-rust.gate"; e=$(awk '{print $2; exit}' "$G") && [ -n "$e" ] && printf 'paused %s\\n' "$e" > "$G.tmp" && mv -f "$G.tmp" "$G"`;
const GATE_RESUME_CMD=`G="$CTRL/magpie-rust.gate"; e=$(awk '{print $2; exit}' "$G") && [ -n "$e" ] && printf 'active %s\\n' "$e" > "$G.tmp" && mv -f "$G.tmp" "$G"`;
function renderGateCmds(gate){
  $("gate-cmds").classList.toggle("hidden",!gate);
  $("gate-pause-cmd").textContent=GATE_PAUSE_CMD;
  $("gate-resume-cmd").textContent=GATE_RESUME_CMD;
}
document.addEventListener("click",async e=>{
  const b=e.target.closest("button[data-copy]");if(!b)return;
  const code=$(b.dataset.copy),out=$("copy-status");
  try{await navigator.clipboard.writeText(code.textContent);out.textContent=t("copied");}
  catch{const r=document.createRange();r.selectNodeContents(code);const sel=getSelection();sel.removeAllRanges();sel.addRange(r);out.textContent=t("copyFailed");}
  clearTimeout(b._t);b._t=setTimeout(()=>{out.textContent=""},2400);
});
function renderSafety(st){
  const cfg=obj(obj(st).config);
  const gate=["active","paused","open"].includes(obj(st).gate)?st.gate:null;
  const pos=v=>Math.max(0,Math.round(num(v)));
  const guard=pos(cfg.max_identical_requests),win=pos(cfg.duplicate_window_ms),budget=pos(cfg.max_task_requests),attempts=pos(cfg.max_attempts),retries=pos(cfg.retries);
  const bytes=pos(cfg.max_task_input_bytes),privacy=obj(st.privacy);
  const privacyKnown=typeof privacy.enabled==="boolean";
  const privacyCounts=privacyKnown?`${pos(privacy.redacted_count)} ${t("redacted")} · ${pos(privacy.restored_count)} ${t("restored")}`:"";
  const gateRow=gate==="active"?["ok",t("active"),t("activeSub")]:gate==="paused"?["warn",t("paused"),t("blockedSub")]:gate==="open"?["err",t("open"),t("blockedSub")]:["",t("noGate"),t("noGateSub")];
  const rows=[
    [gateRow[0],t("gateState"),gateRow[1],gateRow[2]],
    [privacy.enabled===true?"ok":"",t("privacyGuard"),privacyKnown?t(privacy.enabled?"guardOn":"guardOff"):t("unavailable"),privacyCounts],
    ["",t("loopGuard"),guard&&win?`≤ ${guard} ${t("identical")}`:t("dupOff"),guard&&win?`${t("within")} ${win>=1000?(win/1000)+"s":win+"ms"}`:""],
    ["",t("requestBudget"),budget?String(budget):t("unavailable"),[budget?t("perTask"):"",bytes?`${fmtBytes(bytes)} ${t("perTaskBytes")}`:""].filter(Boolean).join(" · ")],
    ["",t("maxAttempts"),attempts?`${attempts} ${t(attempts===1?"oneAttempt":"attemptsUnit")}`:t("unavailable"),`${retries} ${t("retriesUnit")}`]
  ];
  $("safety-sub").textContent=t("safetySub");
  renderGateCmds(gate);
  $("safety-kpis").innerHTML=rows.map(([cls,label,value,sub])=>`<div class="kpi ${cls}"${label===t("gateState")?' id="gate-state" data-gate="'+esc(gate||"none")+'"':""}><div class="label">${esc(label)}</div><div class="val">${esc(value)}</div><div class="sub">${esc(sub)}</div></div>`).join("");
}
function renderExtensions(ext){
  ext=obj(ext);
  const mcp=arr(ext.mcp_servers),plugins=arr(ext.plugins),routes=arr(ext.plugin_routes);
  const hasExt=mcp.length||plugins.length||routes.length;
  $("extensions-card").classList.toggle("hidden",!hasExt);
  if(!hasExt)return;
  const enabledMcp=mcp.filter(s=>s.enabled).length;
  $("ext-sub").textContent=`${enabledMcp}/${mcp.length} MCP · ${plugins.length} ${t("extPlugins")} · ${routes.length} ${t("extRoutes")}`;
  if(mcp.length){
    const toolbar=`<span class="small muted">${t("extMcp")}</span><div class="seg" id="ext-client-seg">${MCP_CLIENTS.map(([id,lbl])=>`<button type="button" data-ext-client="${id}" class="${extClient===id?"on":""}" aria-pressed="${extClient===id}">${esc(id==="all"?t("all"):lbl)}</button>`).join("")}</div>`;
    const tools=$("ext-toolbar");
    // Do not replace focused buttons on the status polling interval.
    if(tools.dataset.rendered!==toolbar){
      const focused=document.activeElement?.dataset?.extClient;
      tools.innerHTML=toolbar;
      tools.dataset.rendered=toolbar;
      if(focused)for(const button of tools.querySelectorAll("button")){
        if(button.dataset.extClient===focused)button.focus();
      }
    }
    $("mcp-list").innerHTML=mcp.map(s=>{
      const vis=extClient==="all"?s.enabled:(Array.isArray(s.visible_clients)?s.visible_clients:[]).includes(extClient);
      const scopeTags=s.all_clients?`<span class="tag">${t("extAllClients")}</span>`:(Array.isArray(s.clients)?s.clients:[]).map(str).filter(Boolean).map(c=>`<span class="tag ${extClient===c?"blue":""}">${esc(c)}</span>`).join("");
      const visTag=extClient!=="all"?`<span class="tag ${vis?"ok":""}">${t(vis?"extVisible":"extHidden")}</span>`:"";
      return `<div class="ext-item"><div class="prov-head"><span class="dot ${s.enabled?"ok":""}"></span><strong class="mono">${esc(str(s.name))}</strong><span class="tag">${esc(str(s.transport))}</span><span class="tag ${s.enabled?"ok":""}">${t(s.enabled?"extEnabled":"extDisabled")}</span>${visTag}</div><div class="prov-meta">${scopeTags}</div></div>`;
    }).join("");
  }else{
    $("ext-toolbar").innerHTML="";
    delete $("ext-toolbar").dataset.rendered;
    $("mcp-list").innerHTML="";
  }
  const extra=[];
  if(plugins.length){
    extra.push(`<div class="ext-sub">${t("extPlugins")}</div><div class="ext-list">${plugins.map(p=>`<div class="ext-item"><div class="prov-head"><span class="dot ${p.status==="enabled"?"ok":""}"></span><strong class="mono">${esc(str(p.name))}</strong><span class="tag ${p.status==="enabled"?"ok":""}">${t(p.status==="enabled"?"extEnabled":"extDisabled")}</span>${str(p.package)?`<span class="small muted mono">${esc(str(p.package))}${str(p.version)?"@"+esc(str(p.version)):""}</span>`:""}</div></div>`).join("")}</div>`);
  }
  if(routes.length){
    extra.push(`<div class="ext-sub">${t("extRoutes")}</div><div class="ext-list">${routes.map(r=>`<div class="ext-item"><div class="prov-head"><strong class="mono">${esc(str(r.model))}</strong><span class="small muted mono">${esc(str(r.gateway))}</span>${r.key_required?`<span class="tag">${t("extKeyReq")}</span>`:""}</div></div>`).join("")}</div>`);
  }
  $("plugin-list").innerHTML=extra.join("");
}
function renderStorage(value){
  const el=$("storage-health"),s=obj(value);
  if(!Object.keys(s).length){el.textContent="";return}
  const warnings=[];
  if(s.unreadable===true)warnings.push(t("unreadable"));
  if(s.backup_degraded===true)warnings.push(t("backupDegraded"));
  if(s.backup_used===true)warnings.push(t("backupUsed"));
  if(s.rotation_pending===true)warnings.push(t("pending"));
  if(num(s.skipped_lines)>0)warnings.push(t("skippedRows")+" "+num(s.skipped_lines));
  const bytes=n=>n>=1048576?(n/1048576).toFixed(1)+" MiB":n>=1024?(n/1024).toFixed(1)+" KiB":n+" B";
  const metrics=s.unreadable===true?"":`<span>${t("activeFile")} · ${bytes(num(s.active_bytes))}</span><span>${t("archive")} · ${bytes(num(s.rollup_bytes))}</span><span>${num(s.rollup_days)} ${t("coldDays")}</span>`;
  const content=`<strong>${t("storage")}</strong><span class="pill ${warnings.length?"warn":""}">${warnings.join(" · ")||t("storageOk")}</span>${metrics}${warnings.length?"<code>magpie-rust quota --offline --json</code>":""}`;
  if(el.innerHTML!==content)el.innerHTML=content;
}
function renderFlight(snapshot){
  const count=fin(snapshot.in_flight);
  if(count==null)return;
  const total=$("flight-count");
  total.textContent=String(count);
  total.dataset.count=String(count);
  const groups=obj(snapshot.in_flight_breakdown);
  const detail=$("flight-detail");
  detail.textContent="";
  if(count<=0)return;
  for(const [key,label] of [["by_provider","providerSlots"],["by_client","clientSlots"]]){
    for(const [name,n] of Object.entries(obj(groups[key]))){
      if(num(n)<=0)continue;
      const slot=document.createElement("span");
      slot.textContent=t(label)+" · "+name+" × "+num(n);
      detail.append(slot);
    }
  }
}
function renderStatusPanels(){
  const st=obj(statusData);
  renderFlight(st);
  renderStorage(st.ledger_storage);
  renderSafety(st);
  renderGate(st.gate);
  $("serving-pill").textContent=str(st.current_provider)?`${t("serving")}: ${str(st.current_provider)}`:"";
  if(!Object.keys(obj(quota.by_auth)).length&&obj(st.usage_ledger).by_auth){
    renderByAuth(obj(st.usage_ledger).by_auth);
  }
  if(!arr(quota.budgets).length&&arr(st.budgets).length){
    renderBudgets(st.budgets);
  }
  renderExtensions(st.extensions);
  const providers=arr(st.providers),groups=arr(st.groups),failovers=arr(st.failovers);
  const hasPool=providers.length||groups.length||failovers.length;
  $("pool-card").classList.toggle("hidden",!hasPool);
  if(hasPool){
    const now=Date.now();
    const byProv=obj(quota.by_provider&&typeof quota.by_provider==="object"?quota.by_provider:obj(st.usage_ledger).by_provider);
    const pMap=new Map(providers.map(p=>[p.name,p]));
    const active=activeCooldowns(now);
    const providerBlocked=name=>active.some(cd=>cd.provider===name&&cd.key===name&&!cd.model);
    const hasCurrentProv=Boolean(st.current_provider);
    const fallbackMatches=!hasCurrentProv&&st.current_upstream
      ?providers.filter(p=>p.enabled&&!providerBlocked(p.name)&&p.base_url&&st.current_upstream===p.base_url)
      :[];
    const fallbackName=fallbackMatches.length===1?fallbackMatches[0].name:null;
    $("pool-sub").textContent=`${providers.length} · ${t("filterFailover")}: ${Math.round(num(st.failover_count))}`;
    $("providers").innerHTML=providers.map(p=>{
      const u=obj(byProv[p.name]);
      const oa=oauthBadgeParts(p);
      const cooling=p.enabled?active.filter(cd=>cd.provider===p.name):[];
      const blocked=providerBlocked(p.name);
      const cdUntil=cooling.length?Math.min(...cooling.map(cd=>num(cd.until_unix_ms))):0;
      const cdSec=cdUntil?Math.max(1,Math.ceil((cdUntil-now)/1000)):0;
      const authLabel=oa?t("subscription"):p.auth==="passthrough"?t("passthroughAuth"):t("apiKey");
      const apiHealth=p.auth==="api-key"?(p.api_key_configured?["ok",t("keyConfigured")]:["warn",t("keyMissing")]):null;
      const isServing=Boolean(p.enabled&&(hasCurrentProv?st.current_provider===p.name:fallbackName===p.name));
      const dotCls=!p.enabled?"":cdUntil?"warn":oa?(oa.hState==="relogin_required"?"err":oa.hState==="degraded"?"warn":oa.stCls==="ok"?"ok":oa.stCls==="warn"?"warn":"err"):apiHealth?.[0]||"";
      const healthTag=oa?(oa.hState==="relogin_required"?`<span class="tag err">${esc(t("relogin"))}</span>`:oa.hState==="degraded"?`<span class="tag warn">${esc(oa.hLabel)}</span>`:""):"";
      const totTok=tokOf(u);
      const meta=[];
      if(oa){
        if(oa.src)meta.push(`${t("src")}: ${oa.src}`);
        if(oa.expText)meta.push(oa.expText);
        if(oa.hState!=="relogin_required"&&oa.hState!=="degraded")meta.push(oa.hLabel);
      }
      if(totTok>0||num(u.requests)>0){
        meta.push(`${t("total")} ${fmtTok(totTok)} (in ${fmtTok(u.input_tokens)} / out ${fmtTok(u.output_tokens)} / rd ${fmtTok(u.cache_read_tokens)}) · ${cost(u)}`);
      }
      const cmdHtml=oa&&oa.cmdHint?`<code class="prov-cmd">${esc(oa.cmdHint)}</code>`:"";
      return `<div class="prov-item" data-provider="${esc(str(p.name))}"><div class="prov-head"><span class="dot ${dotCls}"></span><strong class="mono">${esc(str(p.name))}</strong><span class="small muted mono">${esc(str(p.protocol))}</span><span class="tag">${esc(authLabel)}${oa?` · ${esc(oa.kind)}`:""}</span>${oa?.plan?`<span class="tag">${esc(oa.plan)}</span>`:""}${!p.enabled?`<span class="tag">${t("disabled")}</span>`:`${oa?`<span class="tag ${oa.stCls}">${esc(oa.stLabel)}</span>${healthTag}`:apiHealth?`<span class="tag ${apiHealth[0]}">${esc(apiHealth[1])}</span>`:""}${cdUntil?`<span class="tag warn prov-cd" data-until="${cdUntil}">${t(blocked?"cooldown":"partialCooldown")} · <time>${fmtSec(cdSec)}</time></span>`:""}${isServing?`<span class="tag blue prov-serving">${t("serving")}</span>`:""}`}<span class="small muted mono push">${Math.round(num(u.requests))} req${num(u.status_429)||num(u.status_503)?` · <span class="tag err">${Math.round(num(u.status_429))}×429 ${Math.round(num(u.status_503))}×503</span>`:""}</span></div>${(meta.length||cmdHtml)?`<div class="prov-meta mono">${meta.map(m=>`<span>${esc(m)}</span>`).join(" · ")}${cmdHtml}</div>`:""}</div>`;
    }).join("");
    $("groups").innerHTML=groups.map(g=>{
      const targets=arr(g.targets);
      const hasOAuth=targets.some(x=>pMap.get(x.provider)?.auth==="oauth");
      const hasApi=targets.some(x=>pMap.get(x.provider)?.auth==="api-key");
      const hybrid=hasOAuth&&hasApi;
      const chain=targets.map((x,i)=>{
        const prov=pMap.get(x.provider);
        const isSub=prov?.auth==="oauth";
        const oSt=prov?.oauth?.status;
        const rhSt=prov?.oauth?.refresh_health?.state;
        const nodeErr=isSub&&(oSt==="expired"||rhSt==="relogin_required");
        const nodeWarn=!nodeErr&&isSub&&rhSt==="degraded";
        const cls=nodeErr?"is-err":nodeWarn?"is-warn":i===0?"first":"";
        return `${i>0?'<span class="muted">→</span>':""}<span class="node ${cls}">${hybrid?`<span class="tag ${isSub?"ok":""}">${isSub?"SUB":prov?.auth==="api-key"?"API":"—"}</span>`:""}${esc(str(x.spec)||[str(x.provider),str(x.model)].filter(Boolean).join("/"))}</span>`;
      }).join("");
      return `<div class="group-item"><div class="prov-head"><strong class="mono">group/${esc(str(g.name))}</strong><span class="tag">${esc(str(g.strategy))}</span>${hybrid?`<span class="tag blue">${t("hybrid")}</span>`:""}</div><div class="chain">${chain}</div></div>`;
    }).join("");
    $("failovers").innerHTML=failovers.slice(-4).reverse().map(e=>{
      const from=str(e.provider_from)||str(e.from).replace(/^https?:\/\//,"")||"—";
      const to=str(e.provider_to)||str(e.to).replace(/^https?:\/\//,"")||"—";
      return `<li><span class="mono muted">${fmtTime(e.time_unix_ms)}</span><span class="tag err">${esc(str(e.reason))}</span><span class="mono">${esc(from)} → ${esc(to)}${str(e.group)?` [group/${esc(str(e.group))}]`:""}</span></li>`;
    }).join("");
  }
  const tasks=arr(st.tasks);
  $("tasks-card").classList.toggle("hidden",!tasks.length);
  if(tasks.length){
    $("tasks-sub").textContent=`${tasks.length}`;
    $("tasks").innerHTML=tasks.map(tk=>{
      const rq=obj(tk.requests),ib=obj(tk.input_bytes),mt=obj(tk.model_tokens);
      const rp=pctOf(tk.requests_used_percent,rq.used,rq.limit),bp=pctOf(tk.input_bytes_used_percent,ib.used,ib.limit);
      const tCls=x=>x==null?"":x>=100?"err":x>=80?"warn":"ok",rCls=tCls(rp),bCls=tCls(bp);
      const totTok=fin(tk.total_tokens)??(num(mt.input)+num(mt.output));
      return `<div class="task-item"><div class="task-head"><strong class="mono">${esc(str(tk.id))}</strong><span class="mono small muted">${totTok>0?`${fmtTok(totTok)} tok · ${fmtUsd(tk.cost_usd)}`:""}</span></div>
        <div class="bar-row"><span class="small muted">${t("reqBudget")}</span><div class="meter"><span class="${rCls}" style="width:${pctW(rp)}%"></span></div><span class="mono small">${Math.round(num(rq.used))} ${t("of")} ${fin(rq.limit)==null?"—":Math.round(num(rq.limit))} · ${pctTxt(rp,0)} ${t("used")}</span></div>
        <div class="bar-row"><span class="small muted">${t("bytesBudget")}</span><div class="meter"><span class="${bCls}" style="width:${pctW(bp)}%"></span></div><span class="mono small">${fmtBytes(ib.used)} ${t("of")} ${fin(ib.limit)==null?"—":fmtBytes(ib.limit)}</span></div></div>`;
    }).join("");
  }
}
async function snapshot(path){
  const response=await fetch(path,{signal:AbortSignal.timeout(8000)});
  if(!response.ok)throw Error();
  const data=obj(await response.json());
  if(!Object.keys(data).length)throw Error();
  return data;
}
async function loadStatus(){
  statusData=await snapshot("/api/status");
  cooldowns=arr(statusData.cooldowns).map(cd=>({...cd,until_unix_ms:fin(cd.until_unix_ms)??(fin(cd.remaining_seconds)!=null?Date.now()+1000*fin(cd.remaining_seconds):0)}));
  renderCooldowns();
  renderStatusPanels();
}
async function load(){
  const selected=win;
  $("csv-link").href=`/api/quota?window=${encodeURIComponent(win)}&format=csv`;
  const data=await snapshot(`/api/quota?window=${encodeURIComponent(win)}&offline=false`);

  if(win!==selected)return;
  quota=data;
  renderQuota();
}
function renderQuota(){
  const q=obj(quota),tot=obj(q.totals),c=obj(q.cache),b=obj(q.burn_rate);
  const attempts=Math.round(fin(tot.upstream_attempts)??num(tot.requests));
  const requests=Math.round(fin(tot.client_requests)??Math.max(0,attempts-num(tot.failovers)));
  const totalTok=tokOf(tot);
  const count=(n,key)=>n+" "+(n===1&&lang==="en"?t(key).slice(0,-1):t(key));
  const rateAvailable=fin(b.samples)==null||num(b.samples)>=2||num(b.observed_seconds)>=60;
  const rateCost=b.unpriced_requests&&!num(b.usd_per_hour)?t("unpriced"):fmtUsd(b.usd_per_hour)+"/hr"+(b.unpriced_requests?" + "+t("unpriced"):"");
  const observation=fmtSec(fin(b.observed_seconds)??num(b.window_minutes)*60);
  $("alerts").innerHTML=arr(q.alerts).map(a=>`<div class="alert ${a.severity==="critical"?"critical":"warning"}"><span>${esc(str(a.message))}</span><span class="mono">${pctTxt(pctOf(a.used_percent))}</span></div>`).join("");
  $("kpis").innerHTML=[
    [t("spend")+" · "+(labels[win]?t(win):win),cost(tot),`${count(requests,"requests")} · ${count(attempts,"attempts")}`],
    [t("io"),`${fmtTok(tot.input_tokens)} / ${fmtTok(tot.output_tokens)}`,`${t("total")} ${fmtTok(totalTok)} · ${t("read")} ${fmtTok(tot.cache_read_tokens)} · ${t("write")} ${fmtTok(tot.cache_write_tokens)}`],
    [t("cache"),fmtUsd(c.saved_usd||tot.cache_saved_usd),`${t("hit")} ${pctTxt(pctOf(c.hit_rate_pct))}`],
    [t("burn")+" · "+t("observed")+" "+observation,rateAvailable?rateCost:"—",rateAvailable?`${num(b.tokens_per_minute).toFixed(1)} tok/min${fin(b.estimated_daily_limit_eta_seconds)!=null?" · ETA "+fmtSec(b.estimated_daily_limit_eta_seconds):""}`:"—"],
  ].map(([l,v,s])=>`<div class="kpi"><div class="label">${esc(l)}</div><div class="val">${esc(v)}</div><div class="sub">${esc(s)}</div></div>`).join("");
  renderByAuth(q.by_auth&&typeof q.by_auth==="object"?q.by_auth:obj(obj(statusData).usage_ledger).by_auth);
  renderByAccount(q.by_account&&typeof q.by_account==="object"?q.by_account:{},q.by_provider);
  renderBudgets(Array.isArray(q.budgets)?q.budgets:obj(statusData).budgets);
  renderBars($("by-provider"),q.by_provider);
  renderBars($("by-model"),q.by_model);
  renderBars($("by-client"),q.by_client);
  const wRows=[];
  for(const uq of arr(q.upstream_quotas)){
    if(!uq.ok)continue;
    const pct=pctOf(uq.used_percent,uq.used,uq.limit),cls=pctCls(pct);
    const rem=fin(uq.remaining);
    wRows.push(`<div class="bar-row"><span class="mono" title="${esc(str(uq.provider)+"/"+str(uq.group))}">${esc(str(uq.provider))}/${esc(str(uq.group))}</span><div class="meter"><span class="${cls}" style="width:${pctW(pct)}%"></span></div><span class="mono small">${pctTxt(pct)} ${t("used")}${rem!=null?` · ${rem.toFixed(2)} ${esc(str(uq.unit))} ${t("left")}`:""}</span></div>`);
  }
  for(const rl of arr(q.rate_limits)){
    const pct=pctOf(rl.used_percent,fin(rl.limit)!=null&&fin(rl.remaining)!=null?fin(rl.limit)-fin(rl.remaining):null,rl.limit),cls=pctCls(pct);
    const remTxt=fin(rl.remaining)!=null&&fin(rl.limit)!=null&&rl.unit!=="%"?`${fmtTok(rl.remaining)} ${t("of")} ${fmtTok(rl.limit)} ${t("left")} · `:"";
    wRows.push(`<div class="bar-row"><span class="mono" title="${esc(str(rl.provider)+" · "+str(rl.window))}">${esc(str(rl.provider))} · ${esc(str(rl.window))}</span><div class="meter"><span class="${cls}" style="width:${pctW(pct)}%"></span></div><span class="mono small">${remTxt}${pctTxt(pct)} ${t("used")}${fin(rl.reset_in_seconds)!=null?" · "+t("resets")+" "+fmtSec(rl.reset_in_seconds):""}</span></div>`);
  }
  $("windows").innerHTML=wRows.length?wRows.join(""):'<p class="muted small">'+t("noLimits")+'</p>';
}
function connectSse(){
  const es=new EventSource("/api/events?stream=true&limit=50");
  es.addEventListener("request",ev=>{
    try{
      const row=JSON.parse(ev.data);
      if(!row||typeof row!=="object"||Array.isArray(row))return;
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
  refresh();
});
$("extensions-card").addEventListener("click",e=>{
  const b=e.target.closest("button[data-ext-client]");if(!b)return;
  extClient=b.dataset.extClient;
  renderExtensions(statusData.extensions);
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
document.addEventListener("click",()=>syncButtons());
language();
syncButtons();
let polling=false;
async function refresh(){
  if(polling)return;
  polling=true;
  const selected=win;
  try{
    const [usage,state]=await Promise.allSettled([load(),loadStatus()]);
    syncButtons();
    const failed=state.status==="rejected"||usage.status==="rejected";
    if(state.status==="rejected"&&usage.status==="fulfilled")renderFlight(quota);
    const message=failed?t("retry"):"";
    if($("retry").textContent!==message)$("retry").textContent=message;
    $("live-pill").hidden=failed;
  }finally{
    polling=false;
    if(selected!==win)refresh();
  }
}
refresh();
setInterval(refresh,1500);
setInterval(renderCooldowns,1000);
connectSse();
</script>
</body>
</html>
"##;
