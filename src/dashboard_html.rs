//! Lightweight built-in local observability dashboard (`GET /dashboard`).
//! Pure HTML/CSS/JS — zero external assets, Apple-clean monochrome palette
//! shared with `app/ui/src/tokens.css` (#FFFFFF / #F8FAFC / #0A0A0A / #0B0B0E).

pub const DASHBOARD_HTML: &str = r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Magpie-Rust · Live Observability</title>
<style>
:root{--bg:#FFFFFF;--surface:#F8FAFC;--panel:#FFFFFF;--panel2:#F8FAFC;--line:#E5E7EB;--line-strong:#D1D5DB;--control-line:#64748B;--text:#0A0A0A;--text-2:#4B5563;--text-3:#59636E;--muted:#4B5563;--primary:#0A0A0A;--primary-fg:#FFFFFF;--ink:#0A0A0A;--ink-fg:#FFFFFF;--live:#10B981;--ok:#047857;--ok-bg:#ECFDF5;--ok-line:rgba(4,120,87,.22);--warn:#D97706;--warn-text:#B45309;--warn-bg:#FFFBEB;--warn-line:rgba(217,119,6,.26);--warn-solid:#B45309;--err:#B91C1C;--err-bg:#FEF2F2;--err-line:rgba(185,28,28,.26);--err-solid:#B91C1C;--solid-fg:#FFFFFF;--track:#F1F5F9;--bar-fill:rgba(10,10,10,.22);--code:#F8FAFC;--radius:12px;--radius-sm:8px;--shadow:0 1px 2px rgba(15,23,42,.04),0 0 0 1px var(--line);--shadow-float:0 1px 3px rgba(15,23,42,.08),0 1px 2px rgba(15,23,42,.04);--font:-apple-system,BlinkMacSystemFont,"SF Pro Text","PingFang SC",Inter,sans-serif;--mono:"SF Mono",ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;color-scheme:light}
:root[data-theme="dark"]{--bg:#0B0B0E;--surface:#121216;--panel:#121216;--panel2:#17171D;--line:rgba(255,255,255,.08);--line-strong:rgba(255,255,255,.16);--control-line:#7B8190;--text:#F5F6F8;--text-2:#A1A1AA;--text-3:#9499A6;--muted:#A1A1AA;--primary:#F5F6F8;--primary-fg:#0B0B0E;--ink:#F5F6F8;--ink-fg:#0B0B0E;--live:#34D399;--ok:#34D399;--ok-bg:rgba(52,211,153,.13);--ok-line:rgba(52,211,153,.28);--warn:#FBBF24;--warn-text:#FBBF24;--warn-bg:rgba(251,191,36,.13);--warn-line:rgba(251,191,36,.28);--warn-solid:#FBBF24;--err:#F87171;--err-bg:rgba(248,113,113,.13);--err-line:rgba(248,113,113,.28);--err-solid:#F87171;--solid-fg:#0B0B0E;--track:rgba(255,255,255,.07);--bar-fill:rgba(245,246,248,.24);--code:rgba(255,255,255,.04);--shadow:0 0 0 1px var(--line);--shadow-float:0 1px 2px rgba(0,0,0,.45);color-scheme:dark}
@media (prefers-color-scheme:dark){:root:not([data-theme]){--bg:#0B0B0E;--surface:#121216;--panel:#121216;--panel2:#17171D;--line:rgba(255,255,255,.08);--line-strong:rgba(255,255,255,.16);--control-line:#7B8190;--text:#F5F6F8;--text-2:#A1A1AA;--text-3:#9499A6;--muted:#A1A1AA;--primary:#F5F6F8;--primary-fg:#0B0B0E;--ink:#F5F6F8;--ink-fg:#0B0B0E;--live:#34D399;--ok:#34D399;--ok-bg:rgba(52,211,153,.13);--ok-line:rgba(52,211,153,.28);--warn:#FBBF24;--warn-text:#FBBF24;--warn-bg:rgba(251,191,36,.13);--warn-line:rgba(251,191,36,.28);--warn-solid:#FBBF24;--err:#F87171;--err-bg:rgba(248,113,113,.13);--err-line:rgba(248,113,113,.28);--err-solid:#F87171;--solid-fg:#0B0B0E;--track:rgba(255,255,255,.07);--bar-fill:rgba(245,246,248,.24);--code:rgba(255,255,255,.04);--shadow:0 0 0 1px var(--line);--shadow-float:0 1px 2px rgba(0,0,0,.45);color-scheme:dark}}
*{box-sizing:border-box}
html{overflow-x:clip}
body{margin:0;background:var(--bg);color:var(--text);font:14px/1.5 var(--font);-webkit-font-smoothing:antialiased;overflow-x:clip}
:focus-visible{outline:2px solid var(--text);outline-offset:2px;border-radius:6px}
header{position:sticky;top:0;z-index:20;display:flex;align-items:center;gap:.55rem .75rem;padding:.58rem 1.4rem;background:var(--bg);border-bottom:1px solid var(--line);flex-wrap:wrap}
.brand{font-weight:700;letter-spacing:-.025em;font-size:.96rem;display:inline-flex;align-items:center;gap:.45rem}
.brand-dot{width:8px;height:8px;border-radius:50%;background:var(--live);flex:none}
.pill{display:inline-flex;align-items:center;gap:.35rem;font:600 .72rem var(--mono);padding:.2rem .58rem;border-radius:999px;background:var(--ok-bg);color:var(--ok);white-space:nowrap}
.pill.neutral{background:var(--surface);color:var(--text-2);border:1px solid var(--line)}
.pill.warn{background:var(--warn-bg);color:var(--warn-text);border:1px solid var(--warn-line)}
.pill.err{background:var(--err-bg);color:var(--err);border:1px solid var(--err-line)}
.seg{display:inline-flex;flex-wrap:wrap;align-items:center;padding:3px;border:1px solid var(--control-line);border-radius:999px;background:var(--surface);gap:2px;max-width:100%}
.seg button{min-height:44px;min-width:44px;border:0;background:transparent;color:var(--text-2);padding:.2rem .68rem;border-radius:999px;cursor:pointer;font-weight:560;font-size:.76rem;white-space:nowrap;transition:background .14s,color .14s,box-shadow .14s}
.seg button:hover{color:var(--text)}
.seg button.on{background:var(--primary);color:var(--primary-fg);font-weight:620;box-shadow:var(--shadow-float)}
.btn,button.btn{min-height:44px;min-width:44px;display:inline-flex;align-items:center;justify-content:center;gap:.35rem;border:1px solid var(--control-line);background:var(--bg);color:var(--text);padding:.26rem .72rem;border-radius:999px;cursor:pointer;font:560 .76rem var(--font);text-decoration:none;white-space:nowrap;transition:border-color .14s,background .14s,opacity .14s}
.btn:hover{border-color:var(--text);background:var(--surface)}
.btn.primary,button.primary{background:var(--primary);color:var(--primary-fg);border:1px solid var(--primary);font-weight:620}
.btn.primary:hover,button.primary:hover{opacity:.88;background:var(--primary)}
.btn.ghost{border-color:var(--control-line);background:var(--bg);color:var(--text)}
.btn.ghost:hover{background:var(--surface);border-color:var(--text)}
.lang-select{min-height:44px;min-width:44px;border:1px solid var(--control-line);background:var(--bg);color:var(--text);border-radius:999px;padding:.2rem .65rem;font:560 .76rem var(--font);cursor:pointer}
.lang-select:hover{border-color:var(--text)}
.right{margin-left:auto;display:flex;align-items:center;gap:.4rem;flex-wrap:wrap}
.menu-wrap{position:relative}
.menu-pop{position:absolute;right:0;top:calc(100% + 6px);min-width:12.5rem;padding:.4rem;border-radius:var(--radius);background:var(--panel);border:1px solid var(--line);box-shadow:0 12px 32px rgba(0,0,0,.12);display:grid;gap:.2rem;z-index:30}
.menu-pop[hidden]{display:none}
.menu-item{min-height:44px;display:flex;align-items:center;justify-content:space-between;gap:.6rem;padding:.48rem .65rem;border-radius:var(--radius-sm);font-size:.8rem;font-weight:550;color:var(--text);text-decoration:none;cursor:pointer;border:1px solid var(--control-line);background:var(--bg);text-align:left;width:100%}
.menu-item:hover{background:var(--surface)}
main{max-width:78rem;margin:0 auto;padding:1rem 1.4rem 2.4rem;display:grid;grid-template-columns:minmax(0,1fr);gap:.9rem}

/* 3-step onboarding bar */
.step-bar{display:flex;align-items:center;flex-wrap:wrap;gap:.5rem 1.2rem;padding:.65rem 1rem;border-radius:var(--radius);background:var(--surface);border:1px solid var(--line);font-size:.8rem}
.step-bar.compact{min-height:28px;padding:.28rem .85rem;font-size:.74rem;gap:.35rem 1rem;background:var(--surface);color:var(--text-2)}
.step-item{display:inline-flex;align-items:center;gap:.42rem;font-weight:560;color:var(--text-2)}
.step-item.done{color:var(--text)}
.step-item.active{color:var(--text);font-weight:620}
.step-num{width:18px;height:18px;border-radius:50%;display:inline-flex;align-items:center;justify-content:center;font:650 .68rem var(--mono);border:1px solid var(--line-strong);color:var(--text-2);flex:none}
.step-item.done .step-num{background:var(--ok-bg);border-color:var(--ok-line);color:var(--ok)}
.step-item.active .step-num{background:var(--text);border-color:var(--text);color:var(--bg)}
.step-arrow{color:var(--text-3);font-size:.72rem}

/* Empty onboarding hero */
.onboard-card{background:var(--panel);border:1px solid var(--line);border-radius:16px;padding:1.6rem 1.7rem;display:grid;gap:1.1rem}
.onboard-card h1{margin:0;font-size:1.35rem;font-weight:700;letter-spacing:-.025em}
.onboard-card p{margin:0;color:var(--text-2);font-size:.88rem;max-width:46rem}
.preset-grid{display:grid;grid-template-columns:repeat(auto-fill,minmax(min(100%,9rem),1fr));gap:.5rem}
.preset-chip{min-width:0;overflow-wrap:anywhere;min-height:44px;display:flex;align-items:center;gap:.45rem;padding:.55rem .75rem;border-radius:var(--radius-sm);border:1px solid var(--control-line);background:var(--bg);color:var(--text);font:580 .8rem var(--font);cursor:pointer;text-align:left;transition:border-color .14s,background .14s}
.preset-chip:hover,.preset-chip.on{border-color:var(--text);background:var(--surface)}
.preset-badge{width:22px;height:22px;border-radius:6px;background:var(--surface);border:1px solid var(--line);display:inline-flex;align-items:center;justify-content:center;font:700 .7rem var(--mono);flex:none}
.onboard-actions{display:flex;flex-wrap:wrap;align-items:center;gap:.65rem}
.onboard-cmd{padding:.7rem .85rem;border-radius:var(--radius-sm);background:var(--surface);border:1px solid var(--line);display:grid;gap:.45rem}
.onboard-cmd[hidden]{display:none}

/* Live streaming pulse */
.live-card{background:var(--panel);border:1px solid var(--line);border-radius:var(--radius);padding:.95rem 1.15rem;display:grid;gap:.65rem}
.live-head{display:flex;align-items:center;flex-wrap:wrap;gap:.45rem .65rem}
.live-head h2{margin:0;font-size:.9rem;font-weight:660;letter-spacing:-.015em}
#flight-count{font:700 .86rem var(--mono);padding:.1rem .48rem;border-radius:999px;background:var(--surface);border:1px solid var(--line);font-variant-numeric:tabular-nums}
#flight-detail{display:none}
#flight-detail span{font:500 .72rem var(--mono);color:var(--text-2);background:var(--surface);padding:.1rem .45rem;border-radius:6px}
#retry{color:var(--err);font-size:.76rem;font-weight:600;margin-left:auto}
.live-list{display:grid;border-top:1px solid var(--line)}
.live-row{display:grid;gap:.32rem;padding:.62rem 0;border-bottom:1px solid var(--line)}
.live-row:last-child{border-bottom:0;padding-bottom:0}
.live-row-head{display:flex;align-items:center;flex-wrap:wrap;gap:.38rem .5rem;font-size:.84rem}
.live-row-meta{display:grid;grid-template-columns:11.5rem minmax(0,1fr);align-items:center;gap:.35rem .6rem;padding-left:1.1rem;font-size:.76rem;color:var(--text-2);font-variant-numeric:tabular-nums}
.live-pulse-bar{display:inline-flex;align-items:center;gap:.45rem;height:22px;min-width:0;white-space:nowrap}
.live-status-slot{display:inline-flex;align-items:center;height:20px;line-height:1;white-space:nowrap;flex:none;margin-right:0}
.live-metrics{display:flex;align-items:center;flex-wrap:wrap;gap:.3rem .45rem;font-variant-numeric:tabular-nums}
.live-metrics .sep{color:var(--text-3)}
.live-dot{position:relative;width:8px;height:8px;border-radius:50%;background:var(--live);flex:none;animation:live-pulse 1.2s ease-out infinite}
.live-dot::after{content:"";position:absolute;inset:-4px;border-radius:50%;border:2px solid var(--live);opacity:.5;animation:live-ring 1.2s ease-out infinite}
.live-dot.silent{background:var(--warn);animation:none}
.live-dot.silent::after{border-color:var(--warn);animation:none;opacity:.35}
@keyframes live-pulse{0%,100%{opacity:1}50%{opacity:.65}}
@keyframes live-ring{0%{transform:scale(.85);opacity:.55}100%{transform:scale(1.65);opacity:0}}
.spark{flex:none;display:block}
.spark rect{fill:var(--live)}
.spark.silent rect{fill:var(--warn)}
.live-idle{display:flex;align-items:center;flex-wrap:wrap;gap:.45rem .65rem;font-size:.8rem;color:var(--text-2);padding:.15rem 0}

/* Cards & layout */
.card{background:var(--panel);border:1px solid var(--line);border-radius:var(--radius);padding:1rem 1.15rem;min-width:0}
.card h2{margin:0 0 .7rem;font-size:.9rem;font-weight:660;display:flex;justify-content:space-between;align-items:center;gap:.5rem;flex-wrap:wrap;letter-spacing:-.015em}
.card-tools{display:flex;align-items:center;gap:.45rem;flex-wrap:wrap}
.cli-wrap{position:relative}
.cli-pop{position:absolute;right:0;top:calc(100% + 6px);width:min(28rem,86vw);padding:.75rem;border-radius:var(--radius);background:var(--panel);border:1px solid var(--line);box-shadow:0 12px 32px rgba(0,0,0,.14);display:grid;gap:.45rem;z-index:25}
.cli-pop[hidden]{display:none}
.cli-pop pre{margin:0;padding:.55rem .7rem;border-radius:var(--radius-sm);background:var(--surface);border:1px solid var(--line);font:500 .72rem/1.45 var(--mono);overflow-x:auto;white-space:pre-wrap;overflow-wrap:anywhere}

/* Agent routing section */
.agent-list{display:grid}
.agent-row{display:grid;grid-template-columns:minmax(7.5rem,9.5rem) auto minmax(0,1fr);align-items:center;gap:.45rem .85rem;padding:.65rem 0;border-bottom:1px solid var(--line)}
.agent-row:last-child{border-bottom:0;padding-bottom:0}
.agent-row:first-child{padding-top:0}
.agent-name{display:flex;align-items:center;gap:.45rem;font-weight:600;font-size:.84rem}
.mode-pill{display:inline-flex;padding:2px;border-radius:999px;background:var(--surface);font-size:.7rem;font-weight:600;gap:2px}
.mode-pill span{padding:.14rem .52rem;border-radius:999px;color:var(--text-3)}
.mode-pill span.on{background:var(--bg);color:var(--text);box-shadow:var(--shadow-float)}
.agent-target{display:flex;flex-wrap:wrap;align-items:center;gap:.35rem .55rem;min-width:0}
.agent-sub{font-size:.74rem;color:var(--text-2)}
.hop-chain{display:flex;flex-wrap:wrap;align-items:center;gap:.28rem;font-size:.74rem}
.hop{display:inline-flex;align-items:center;gap:.3rem;padding:.16rem .5rem;border-radius:7px;background:var(--surface);border:1px solid var(--line);font-family:var(--mono);max-width:100%;overflow-wrap:anywhere}
.hop.is-current{border-color:var(--text);background:var(--bg);font-weight:620;box-shadow:0 0 0 1px var(--text)}
.hop.is-warn{border-color:var(--warn-line);background:var(--warn-bg);color:var(--warn-text)}
.hop.is-err{border-color:var(--err-line);background:var(--err-bg);color:var(--err)}
.hop-arrow{color:var(--text-3);font-size:.7rem}

/* Today KPI strip */
.kpis{display:grid;grid-template-columns:repeat(4,minmax(0,1fr));gap:1px;background:var(--line);border:1px solid var(--line);border-radius:var(--radius);overflow:hidden}
.kpi{background:var(--panel);padding:.82rem 1rem;min-width:0}
.kpi .label{font-size:.72rem;font-weight:560;color:var(--text-2)}
.kpi .val{font-size:1.35rem;font-weight:700;font-variant-numeric:tabular-nums;margin-top:.12rem;letter-spacing:-.025em;color:var(--text)}
.kpi .val.ok{color:var(--ok)}
.kpi .sub{font-size:.74rem;color:var(--text-2);margin-top:.14rem;overflow-wrap:anywhere}

/* Protection one-line strip + drawer */
.guard-bar{display:flex;flex-wrap:wrap;align-items:center;gap:.5rem .9rem;font-size:.8rem}
.guard-pill{display:inline-flex;align-items:center;gap:.38rem;font-weight:560;color:var(--text)}
.guard-pill .muted{font-weight:450}
.guard-drawer{margin-top:.65rem;border-top:1px solid var(--line);padding-top:.6rem}
.guard-drawer>summary{cursor:pointer;font-size:.76rem;font-weight:580;color:var(--text);list-style:none;display:inline-flex;align-items:center;gap:.35rem;min-height:44px;min-width:44px;padding:0 .72rem;border:1px solid var(--control-line);border-radius:var(--radius-sm);background:var(--bg)}
.guard-drawer>summary::-webkit-details-marker{display:none}
#safety-kpis{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,11rem),1fr));gap:.55rem;margin-top:.65rem;background:transparent;border:0}
#safety-kpis .kpi{background:var(--surface);border:1px solid var(--line);border-radius:var(--radius-sm);padding:.65rem .8rem;border-left:3px solid var(--line-strong)}
#safety-kpis .kpi.ok{border-left-color:var(--ok)}#safety-kpis .kpi.warn{border-left-color:var(--warn)}#safety-kpis .kpi.err{border-left-color:var(--err)}
#safety-kpis .val{font-size:.96rem}

/* Gate banner & alerts */
.gate-banner{padding:.75rem 1rem;border-radius:var(--radius);display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:.45rem .85rem;font-size:.84rem;font-weight:600;min-width:0;overflow-wrap:anywhere}
.gate-banner.open{background:var(--err-solid);color:var(--solid-fg)}
.gate-banner.paused{background:var(--warn-solid);color:var(--solid-fg)}
.gate-banner strong{display:block;font-size:.98rem}
.gate-banner .hint{display:block;font-weight:500;opacity:.92;margin-top:.15rem}
.alerts{display:grid;gap:.45rem}
.alert{padding:.6rem .9rem;border-radius:var(--radius);font-weight:580;font-size:.82rem;display:flex;justify-content:space-between;align-items:center;gap:.75rem}
.alert.warning{background:var(--warn-bg);color:var(--warn-text);border:1px solid var(--warn-line)}
.alert.critical{background:var(--err-bg);color:var(--err);border:1px solid var(--err-line)}
.alert>.mono{flex:none;white-space:nowrap}

/* Usage unified card */
.usage-pane{display:none}
.usage-pane.active{display:block}
.bar-row{display:grid;grid-template-columns:minmax(0,11rem) minmax(4rem,1fr) auto;align-items:center;gap:.65rem;font-size:.8rem;margin:.48rem 0}
#windows .bar-row{grid-template-columns:minmax(0,max-content) minmax(6rem,1fr) auto}
#budgets .bar-row{grid-template-columns:minmax(0,max-content) minmax(6rem,1fr) auto}
#windows .bar-row>span:first-child,#budgets .bar-row>span:first-child{max-width:min(28rem,42vw)}
#by-auth .bar-row{grid-template-columns:minmax(0,11rem) minmax(4rem,1fr) auto}
.meter{height:6px;background:var(--track);border-radius:999px;overflow:hidden}
.meter>span{display:block;height:100%;background:var(--bar-fill);border-radius:999px}
.meter>span.ok{background:var(--ok)}.meter>span.warn{background:var(--warn)}.meter>span.err{background:var(--err)}
.bar-row>span{min-width:0;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.account-row>span:last-child{white-space:normal;overflow-wrap:anywhere;min-width:0}
.account-label{display:flex;align-items:baseline;gap:.35rem;min-width:0;flex-wrap:wrap}
.account-provider{min-width:0;white-space:normal;overflow-wrap:anywhere}
.account-slot{white-space:nowrap;flex:none;color:var(--text-2);font-size:.74rem}

/* Lists: Providers, Groups, Tasks, Extensions (flat hairline dividers, no card-in-card) */
.prov-list,.task-list,.ext-list{display:grid}
.prov-item,.task-item,.ext-item{padding:.62rem 0;border-bottom:1px solid var(--line);display:grid;gap:.26rem;min-width:0}
.prov-item:last-child,.task-item:last-child,.ext-item:last-child{border-bottom:0;padding-bottom:0}
.prov-item:first-child,.task-item:first-child,.ext-item:first-child{padding-top:0}
.prov-head,.task-head{display:flex;align-items:center;flex-wrap:wrap;gap:.35rem .48rem}
.prov-meta{display:flex;align-items:center;flex-wrap:wrap;gap:.22rem .6rem;padding-left:.95rem;font-size:.74rem;color:var(--text-2);overflow-wrap:anywhere}
.prov-cmd{display:inline-block;padding:.1rem .42rem;border-radius:6px;background:var(--surface);border:1px solid var(--line);color:var(--text);font:600 .7rem var(--mono);overflow-wrap:anywhere}
.group-list{display:grid;margin-top:.7rem;border-top:1px solid var(--line);padding-top:.55rem}
.group-item{padding:.55rem 0;border-bottom:1px solid var(--line);display:grid;gap:.38rem}
.group-item:last-child{border-bottom:0;padding-bottom:0}
.chain{display:flex;flex-wrap:wrap;gap:.3rem;align-items:center;font-size:.74rem}
.chain .node{display:inline-flex;align-items:center;gap:.26rem;padding:.15rem .48rem;border-radius:7px;background:var(--surface);border:1px solid var(--line);font-family:var(--mono);max-width:100%;overflow-wrap:anywhere}
.chain .node.current{border-color:var(--text);background:var(--bg);font-weight:620}
.chain .node.is-err{border-color:var(--err-line);background:var(--err-bg);color:var(--err)}
.chain .node.is-warn{border-color:var(--warn-line);background:var(--warn-bg);color:var(--warn-text)}
.failover-list{list-style:none;margin:.6rem 0 0;padding:.55rem 0 0;border-top:1px solid var(--line);display:grid;gap:.3rem;font-size:.75rem}
.failover-list li{display:flex;flex-wrap:wrap;gap:.25rem .45rem;align-items:baseline;overflow-wrap:anywhere}

/* Search & pagination */
.search-input{min-height:44px;padding:.24rem .65rem;border:1px solid var(--control-line);border-radius:999px;background:var(--bg);color:var(--text);font:450 .76rem var(--font);width:min(14rem,100%)}
.search-input:focus{outline:none;border-color:var(--text);background:var(--bg)}
input[type=checkbox]{appearance:none;border:2px solid var(--control-line);border-radius:6px;width:18px;height:18px;flex:none;margin:0;cursor:pointer;background:var(--bg)}
input[type=checkbox]:checked{background:var(--primary);border-color:var(--primary)}
input[type=checkbox]:checked::before{content:"✓";display:block;text-align:center;font:700 13px/14px sans-serif;color:var(--primary-fg)}
.err-toggle{display:inline-flex;align-items:center;gap:8px;min-height:44px;min-width:44px;padding:0 8px;cursor:pointer;font-size:.76rem;font-weight:560;color:var(--text-2);white-space:nowrap}
.list-more{margin-top:.6rem;display:flex;justify-content:center}

/* Table (restrained error accent bar, zero red wash) */
.scroll{overflow-x:auto;-webkit-overflow-scrolling:touch}
table{width:100%;border-collapse:collapse;font-size:.78rem}
th,td{padding:.48rem .5rem;border-bottom:1px solid var(--line);text-align:left;white-space:nowrap;font-variant-numeric:tabular-nums}
th{font-size:.7rem;color:var(--text-2);font-weight:600}
tbody tr:last-child td{border-bottom:0}
tbody tr.trace-row{cursor:pointer}
tbody tr.trace-row:hover td{background:var(--surface)}
tr.err td:first-child{box-shadow:inset 3px 0 0 var(--err)}
tr.shield td:first-child{box-shadow:inset 3px 0 0 var(--line-strong)}
tr.detail-row td{background:var(--surface);white-space:normal;font-size:.74rem;color:var(--text-2);padding:.5rem .7rem}
td.route-cell,td:last-child{white-space:normal;overflow-wrap:anywhere;max-width:22rem}
td.route-cell{min-width:10.5rem}
td:last-child{min-width:12rem}

/* Chips & dots */
.mono{font-family:var(--mono)}.muted{color:var(--text-2)}.small{font-size:.75rem}
.tag{display:inline-flex;align-items:center;gap:.22rem;max-width:100%;overflow-wrap:anywhere;padding:.1rem .46rem;border-radius:999px;font:580 .68rem var(--mono);background:var(--surface);color:var(--text-2);border:1px solid var(--line);margin-right:.2rem}
.tag.ok{background:var(--ok-bg);color:var(--ok);border-color:var(--ok-line)}
.tag.warn{background:var(--warn-bg);color:var(--warn-text);border-color:var(--warn-line)}
.tag.err{background:var(--err-bg);color:var(--err);border-color:var(--err-line)}
.tag.shield{background:var(--surface);color:var(--text);border-color:var(--line-strong)}
.dot{width:7px;height:7px;border-radius:50%;background:var(--line-strong);flex:none}
.dot.ok{background:var(--live)}.dot.warn{background:var(--warn)}.dot.err{background:var(--err)}
.push{margin-left:auto}
.hidden,[hidden],#retry:empty,#flight-detail:empty,#cooldowns:empty,#alerts:empty,#serving-pill:empty,#gate-pill:empty,#gate-banner:empty,#storage-health:empty,#storage-health.hidden{display:none!important}
#cooldowns{display:flex;gap:.45rem;flex-wrap:wrap}
.cooldown{display:flex;flex-wrap:wrap;align-items:center;gap:.55rem;max-width:100%;padding:.4rem .72rem;background:var(--warn-bg);color:var(--warn-text);border:1px solid var(--warn-line);border-radius:var(--radius-sm);font-weight:580;font-size:.78rem}
.cooldown time{flex:none;font-variant-numeric:tabular-nums}
.gate-cmds{margin-top:.7rem;display:grid;gap:.45rem}
.gate-cmds p{margin:0}
.cmd-row{display:grid;grid-template-columns:5.5rem minmax(0,1fr) auto;align-items:center;gap:.45rem .6rem}
.cmd-label{font-size:.76rem;font-weight:620}
.cmd{display:block;min-width:0;padding:.42rem .6rem;border-radius:var(--radius-sm);background:var(--surface);border:1px solid var(--line);font:500 .72rem/1.45 var(--mono);color:var(--text);overflow-wrap:anywhere;white-space:pre-wrap}
#gate-cmds summary{display:inline-flex;align-items:center;cursor:pointer;min-height:44px;min-width:44px;padding:0 .72rem;border:1px solid var(--control-line);border-radius:var(--radius-sm);font-size:.76rem;font-weight:580;color:var(--text);background:var(--bg)}
#copy-status:empty{display:none}
#storage-health{display:flex;align-items:center;flex-wrap:wrap;gap:.45rem .8rem;overflow-wrap:anywhere}
#storage-health code{white-space:normal;user-select:all}
.ext-toolbar{display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:.45rem;margin-bottom:.6rem}
.ext-sub{margin:.7rem 0 .4rem;font-size:.74rem;font-weight:620;color:var(--text-2);text-transform:uppercase;letter-spacing:.03em}
.grid-2{display:grid;grid-template-columns:repeat(auto-fit,minmax(min(100%,24rem),1fr));gap:.9rem}
footer{max-width:78rem;margin:0 auto;padding:.4rem 1.4rem 2rem;display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:.4rem .8rem;font-size:.74rem;color:var(--text-3);border-top:1px solid var(--line)}

@media(max-width:768px){
  .live-row-meta{grid-template-columns:minmax(0,1fr);gap:.26rem;padding-left:0}
  .kpis{grid-template-columns:repeat(2,minmax(0,1fr))}
  .agent-row{grid-template-columns:minmax(0,1fr);gap:.32rem}
  .account-row{grid-template-columns:minmax(0,1fr);gap:.26rem;margin:.65rem 0}
  .account-row>span:first-child,.account-row>span:last-child{max-width:none;white-space:normal;overflow-wrap:anywhere}
  .account-row .meter{grid-row:2;grid-column:1/-1}
}
@media(max-width:600px){
  header{position:static;padding:.46rem .75rem;gap:.32rem .42rem}
  .brand{font-size:.86rem}
  #serving-pill{display:none}
  #win-seg{order:3;width:100%;justify-content:space-between;border-radius:14px}
  #win-seg button{flex:1;padding:.18rem .35rem;font-size:.72rem}
  .seg{border-radius:14px}
  #usage-dim-seg,#ext-client-seg{flex-wrap:nowrap;overflow-x:auto;-webkit-overflow-scrolling:touch;max-width:100%}
  #usage-dim-seg button,#ext-client-seg button{flex:0 0 auto}
  #trace-filter{display:grid;grid-template-columns:repeat(2,minmax(0,1fr));width:100%}
  #trace-filter button{padding-inline:.25rem}
  .card-tools{min-width:0;max-width:100%}
  .right{margin-left:auto;gap:.24rem}
  .right .btn,.right .lang-select{padding:.18rem .52rem;font-size:.72rem}
  main{padding:.65rem .75rem 1.5rem;gap:.7rem}
  .card,.live-card{padding:.8rem .85rem}
  .step-bar{padding:.48rem .7rem;font-size:.74rem;gap:.3rem .65rem}
  .live-row-meta{padding-left:0}
  .bar-row,#by-auth .bar-row,#windows .bar-row,#budgets .bar-row{grid-template-columns:minmax(0,1fr);gap:.24rem;margin:.62rem 0}
  .bar-row>span:first-child,.bar-row>span:last-child{max-width:none!important;white-space:normal;overflow-wrap:anywhere}
  .bar-row .meter{grid-row:3;grid-column:1/-1}
  .cmd-row{grid-template-columns:minmax(0,1fr) auto}.cmd-row .cmd{grid-column:1/-1;grid-row:2}
  .push{margin-left:0}
  #trace-card .scroll{overflow-x:visible}
  #trace-card table,#trace-card tbody{display:grid;gap:.45rem;width:100%}
  #trace-card thead{display:none}
  #trace-card tbody tr.trace-row{display:flex;flex-wrap:wrap;gap:.2rem .4rem;align-items:center;padding:.46rem .6rem;border:1px solid var(--line);border-radius:var(--radius-sm);background:var(--surface);line-height:1.3}
  #trace-card tbody tr.trace-row.err{border-left:3px solid var(--err)}
  #trace-card tbody tr.trace-row.shield{border-left:3px solid var(--line-strong)}
  #trace-card tbody tr.trace-row td{border:0;padding:0;min-width:0;max-width:100%;white-space:normal;box-shadow:none!important}
  #trace-card tbody tr.trace-row td:nth-child(1){order:1;flex:0 0 auto;font-size:.7rem;color:var(--text-2);white-space:nowrap}
  #trace-card tbody tr.trace-row td:nth-child(2){order:2;flex:0 1 auto;font-weight:600;font-size:.74rem;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
  #trace-card tbody tr.trace-row td:nth-child(8){order:3;margin-left:auto;flex:0 1 auto;font-size:.68rem;display:flex;flex-wrap:wrap;gap:.16rem;justify-content:flex-end}
  #trace-card tbody tr.trace-row td:nth-child(8) .tag{margin-right:0;font-size:.64rem;padding:.05rem .36rem}
  #trace-card tbody tr.trace-row td:nth-child(3){order:4;flex:1 1 55%;font-size:.71rem;color:var(--text-2);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
  #trace-card tbody tr.trace-row td:nth-child(6){order:5;flex:0 0 auto;font-size:.68rem;color:var(--text-2);white-space:nowrap}
  #trace-card tbody tr.trace-row td:nth-child(5){order:6;flex:0 0 auto;font-size:.68rem;color:var(--text-3);white-space:nowrap}
  #trace-card tbody tr.trace-row td:nth-child(4),#trace-card tbody tr.trace-row td:nth-child(7){display:none}
  #trace-card tbody tr.detail-row{display:block;padding:.45rem .65rem;border:1px solid var(--line);border-radius:var(--radius-sm);background:var(--surface)}
  #trace-card tbody tr.detail-row td{display:block;border:0;padding:0;min-width:0;max-width:none}
  footer{padding:.5rem .75rem 1.5rem}
}
@media(prefers-reduced-motion:reduce){*,*::before,*::after,.live-dot,.live-dot::after{transition:none!important;animation:none!important;animation-name:none!important}}
</style>
</head>
<body>
<header>
  <span class="brand"><span class="brand-dot" aria-hidden="true"></span>Magpie-Rust</span>
  <span class="pill" id="live-pill">LIVE</span>
  <span class="pill" id="gate-pill"></span>
  <span class="pill neutral" id="serving-pill"></span>
  <div class="seg" id="win-seg" role="group">
    <button type="button" data-win="today" class="on" data-label="today"></button>
    <button type="button" data-win="7d">7d</button>
    <button type="button" data-win="30d">30d</button>
    <button type="button" data-win="all" data-label="all"></button>
  </div>
  <div class="right">
    <button class="btn ghost" id="refresh-btn" type="button" data-label="refresh"></button>
    <button class="btn ghost" id="theme" type="button"></button>
    <select class="lang-select" id="language" aria-label="Language">
      <option value="en">English</option>
      <option value="zh-CN">简体中文</option>
      <option value="zh-TW">繁體中文</option>
      <option value="ja">日本語</option>
    </select>
    <div class="menu-wrap">
      <button class="btn" id="more-btn" type="button" aria-expanded="false" aria-controls="more-pop">⋯</button>
      <div class="menu-pop" id="more-pop" hidden>
        <a class="menu-item" id="csv-link" href="/api/quota?window=today&format=csv" download="magpie-rust-quota.csv" data-label="export"></a>
      </div>
    </div>
  </div>
</header>
<main>
  <div id="gate-banner" role="alert" aria-live="polite"></div>
  <section class="step-bar" id="step-bar" data-testid="step-bar" aria-label="Setup progress"></section>
  <section class="onboard-card hidden" id="empty-onboarding" data-testid="empty-onboarding"></section>

  <section class="live-card" id="activity" data-testid="live-pulse">
    <div class="live-head">
      <h2 data-label="liveTitle"></h2>
      <strong id="flight-count">0</strong>
      <div id="flight-detail"></div>
      <span id="retry" role="status" aria-live="polite"></span>
      <span class="small muted mono push" id="stream-state">SSE</span>
    </div>
    <div id="live-pulse-list"></div>
    <div class="small muted" id="probe-state" hidden></div>
  </section>

  <section class="card" id="agent-routing-card" data-testid="agent-routing">
    <h2>
      <span data-label="agentRouting"></span>
      <span class="card-tools cli-wrap">
        <button type="button" class="btn" id="agent-cli-btn">⌘ CLI</button>
        <div class="cli-pop" id="agent-cli-pop" hidden>
          <span class="small muted" data-label="agentCliDesc"></span>
          <pre id="agent-cli-code"></pre>
          <button type="button" class="btn" data-copy="agent-cli-code" data-label="copy"></button>
        </div>
      </span>
    </h2>
    <div class="agent-list" id="agent-routing-list"></div>
  </section>

  <div class="alerts" id="alerts"></div>
  <div id="cooldowns"></div>

  <section class="kpis" id="kpis"></section>

  <section class="card" id="safety-card" aria-labelledby="safety-title">
    <h2 id="safety-title"><span data-label="safety"></span><span class="small muted" id="safety-sub"></span></h2>
    <div class="guard-bar" id="guard-bar"></div>
    <details class="guard-drawer" id="safety-drawer">
      <summary data-label="guardDetails"></summary>
      <div class="kpis" id="safety-kpis"></div>
      <details class="gate-cmds hidden" id="gate-cmds">
        <summary data-label="gateCommands"></summary>
        <div class="gate-cmds">
          <p class="small muted"><span data-label="gateReadOnly"></span> <code class="prov-cmd">CTRL</code> <span data-label="gateCtrlHint"></span></p>
          <div class="cmd-row"><span class="cmd-label" id="pause-label" data-label="pauseCmd"></span><code class="cmd" tabindex="0" id="gate-pause-cmd"></code><button class="btn" type="button" aria-labelledby="pause-label pause-copy" id="pause-copy" data-copy="gate-pause-cmd" data-label="copy"></button></div>
          <div class="cmd-row"><span class="cmd-label" id="resume-label" data-label="resumeCmd"></span><code class="cmd" tabindex="0" id="gate-resume-cmd"></code><button class="btn" type="button" aria-labelledby="resume-label resume-copy" id="resume-copy" data-copy="gate-resume-cmd" data-label="copy"></button></div>
        </div>
      </details>
    </details>
    <p class="small muted" id="copy-status" role="status" aria-live="polite"></p>
  </section>

  <section class="card" id="usage-card" data-testid="usage-card">
    <h2>
      <span data-label="usageBreakdown"></span>
      <span class="card-tools">
        <span class="seg" id="usage-dim-seg" role="group">
          <button type="button" data-dim="provider" class="on" data-label="dimProvider"></button>
          <button type="button" data-dim="model" data-label="dimModel"></button>
          <button type="button" data-dim="client" data-label="dimClient"></button>
          <button type="button" data-dim="account" data-label="dimAccount"></button>
          <button type="button" data-dim="auth" data-label="dimAuth"></button>
        </span>
      </span>
    </h2>
    <div class="usage-pane active" data-pane="provider"><div id="by-provider"></div></div>
    <div class="usage-pane" data-pane="model"><div id="by-model"></div></div>
    <div class="usage-pane" data-pane="client"><div id="by-client"></div></div>
    <div class="usage-pane" data-pane="account" id="by-account-card" data-section="by-account">
      <div class="small muted mono" id="by-account-sub" style="margin-bottom:.4rem"></div>
      <div id="by-account"></div>
    </div>
    <div class="usage-pane" data-pane="auth" id="by-auth-card" data-section="by-auth">
      <div class="small muted mono" id="by-auth-sub" style="margin-bottom:.4rem"></div>
      <div id="by-auth"></div>
    </div>
    <p class="small muted" style="margin:.6rem 0 0" data-label="estimate"></p>
  </section>

  <div class="grid-2">
    <section class="card hidden" id="pool-card">
      <h2>
        <span data-label="pool"></span>
        <span class="card-tools">
          <input type="search" class="search-input" id="prov-search" autocomplete="off" data-1p-ignore="true" data-lpignore="true" spellcheck="false" aria-label="Search providers">
          <span class="small muted mono" id="pool-sub"></span>
        </span>
      </h2>
      <div class="prov-list" id="providers"></div>
      <div class="list-more hidden" id="prov-more-wrap"><button type="button" class="btn" id="prov-more-btn"></button></div>
      <div class="small" id="classifier-failures" style="overflow-wrap:anywhere" hidden></div>
      <div class="group-list" id="groups"></div>
      <ul class="failover-list" id="failovers"></ul>
    </section>

    <section class="card hidden" id="tasks-card">
      <h2><span data-label="tasks"></span><span class="small muted mono" id="tasks-sub"></span></h2>
      <div class="task-list" id="tasks"></div>
    </section>
  </div>

  <section class="card hidden" id="budgets-card">
    <h2><span data-label="budgets"></span><span class="small muted mono" id="budgets-sub"></span></h2>
    <div id="budgets"></div>
  </section>

  <section class="card hidden" id="windows-card">
    <h2><span data-label="windows"></span><span class="small muted mono" data-label="thresholds"></span></h2>
    <div id="windows"></div>
  </section>

  <section id="storage-health" class="card small hidden" role="status" aria-live="polite"></section>

  <section class="card hidden" id="extensions-card">
    <h2><span data-label="extensions"></span><span class="small muted mono" id="ext-sub"></span></h2>
    <div class="ext-toolbar" id="ext-toolbar"></div>
    <div class="ext-list" id="mcp-list"></div>
    <div id="plugin-list"></div>
  </section>

  <section class="card" id="trace-card">
    <h2>
      <span id="trace-title" data-label="stream"></span>
      <span class="card-tools">
        <input type="search" class="search-input" id="trace-search" autocomplete="off" data-1p-ignore="true" data-lpignore="true" spellcheck="false" aria-label="Filter requests">
        <span class="seg" id="trace-filter">
          <button type="button" data-filter="all" class="on" data-label="filterAll"></button>
          <button type="button" data-filter="errors" data-label="filterErrors"></button>
          <button type="button" data-filter="failover" data-label="filterFailover"></button>
          <button type="button" data-filter="blocked" data-label="filterBlocked"></button>
        </span>
        <label class="err-toggle"><input type="checkbox" id="err-only" autocomplete="off" data-1p-ignore="true" data-lpignore="true"><span data-label="errors"></span></label>
      </span>
    </h2>
    <div class="scroll" tabindex="0"><table aria-labelledby="trace-title"><thead><tr><th data-label="local"></th><th data-label="clientCol"></th><th data-label="route"></th><th data-label="status"></th><th data-label="duration"></th><th data-label="tokens"></th><th data-label="cost"></th><th data-label="flags"></th></tr></thead><tbody id="trace-body"></tbody></table></div>
    <div class="list-more hidden" id="trace-more-wrap"><button type="button" class="btn" id="trace-more-btn"></button></div>
  </section>
</main>
<footer id="mem-footer" data-testid="mem-footer"></footer>
<script>
let win="today",errOnly=false,traceFilter="all",extClient="all",usageDim="provider",traces=[],quota={},statusData={},cooldowns=[],connected=false;
let provSearch="",provExpanded=false,traceSearch="",traceExpanded=false,expandedTraceSeq=null,selectedPreset="anthropic",onboardAction=null;
const liveMap=new Map();
const $=id=>document.getElementById(id);
const MCP_CLIENTS=[["all","All"],["claude","Claude"],["codex","Codex"],["opencode","OpenCode"],["gemini","Gemini"],["cursor","Cursor"],["openwork","OpenWork"]];
const AGENTS=[["claude","Claude Code","anthropic"],["codex","Codex","openai-responses"],["opencode","OpenCode","openai"],["gemini","Gemini CLI","gemini"]];
const PRESETS=[
  ["anthropic","Anthropic","A","https://api.anthropic.com","claude-sonnet-4-6","ANTHROPIC_API_KEY"],
  ["openai","OpenAI","O","https://api.openai.com","gpt-5.5","OPENAI_API_KEY"],
  ["deepseek","DeepSeek","D","https://api.deepseek.com","deepseek-chat","DEEPSEEK_API_KEY"],
  ["gemini","Gemini","G","https://generativelanguage.googleapis.com/v1beta/openai","gemini-2.5-pro","GEMINI_API_KEY"],
  ["openrouter","OpenRouter","R","https://openrouter.ai/api","anthropic/claude-sonnet-4-6","OPENROUTER_API_KEY"],
  ["kimi","Kimi","K","https://api.moonshot.cn","kimi-k2.5","MOONSHOT_API_KEY"],
  ["glm","GLM","Z","https://open.bigmodel.cn/api/paas/v4","glm-5","ZHIPU_API_KEY"],
  ["minimax","MiniMax","M","https://api.minimaxi.com","MiniMax-M1","MINIMAX_API_KEY"],
  ["qwen","Qwen","Q","https://dashscope.aliyuncs.com/compatible-mode","qwen-plus","DASHSCOPE_API_KEY"],
  ["siliconflow","SiliconFlow","S","https://api.siliconflow.cn","deepseek-ai/DeepSeek-V3","SILICONFLOW_API_KEY"],
  ["volcengine","Volcengine","V","https://ark.cn-beijing.volces.com/api/v3","doubao-1-5-pro-32k","ARK_API_KEY"],
  ["ollama","Ollama","L","http://127.0.0.1:11434","qwen3-coder",""]
];
// Language indices: 0=en, 1=zh-CN, 2=zh-TW, 3=ja
const labels={
  liveTitle:["Live stream","实时回传","即時回傳","ライブ出力"],
  flight:["In flight","进行中","進行中","進行中"],
  providerSlots:["Provider","供应商","供應商","プロバイダー"],
  clientSlots:["Client","客户端","用戶端","クライアント"],
  retry:["Update failed · Retrying…","更新失败 · 正在重试…","更新失敗 · 正在重試…","更新失敗 · 再試行中…"],
  stepProviders:["Add provider","添加供应商","新增供應商","プロバイダー追加"],
  stepBind:["Bind Agent","绑定 Agent","綁定 Agent","Agent 接続"],
  stepChat:["Start chatting","开始对话","開始對話","対話を開始"],
  stepDone:["Ready","已完成","已完成","準備完了"],
  stepActive:["Active","进行中","進行中","実行中"],
  onboardTitle:["Ready in 3 steps","3 步完成配置，立即开始","3 步完成設定，立即開始","3 ステップで開始"],
  onboardIntro:["Pick a provider preset or import your existing Magpie setup. Zero ads, single-provider partial save, ~30 MB memory.","选择一个供应商预设，或直接从原版 Magpie 导入。无广告、单供应商局部保存、极低内存占用。","選擇一個供應商預設，或直接從原版 Magpie 匯入。無廣告、單供應商局部儲存、極低記憶體佔用。","プロバイダープリセットを選ぶか、既存の Magpie 設定を取り込みます。広告なし・単一プロバイダー保存・超軽量。"],
  addProviderBtn:["Add provider","添加供应商","新增供應商","プロバイダーを追加"],
  importMagpieBtn:["Import from Magpie","从原版 Magpie 导入","從原版 Magpie 匯入","Magpie から取り込む"],
  agentRouting:["Agent routing","Agent 路由","Agent 路由","Agent ルーティング"],
  agentCliDesc:["Read-only dashboard. Run in terminal to switch an Agent's route:","此面板只读。在终端执行以下命令切换 Agent 绑定：","此面板唯讀。在終端機執行以下指令切換 Agent 綁定：","読み取り専用パネルです。端末で以下を実行して Agent のルートを切り替えます："],
  modeDirect:["Direct","直连","直連","直結"],
  modeGroup:["Group","路由组","路由組","グループ"],
  directHint:["Cache-safe · zero rewrite · single provider","护缓存 · 零改写 · 单供应商直达","護快取 · 零改寫 · 單供應商直達","キャッシュ保護 · 書換なし · 単一プロバイダー直結"],
  groupUnresolved:["Routing group not found","路由组未找到","找不到路由組","ルートグループが見つかりません"],
  cacheFriendly:["Cache-friendly","缓存友好","快取友好","キャッシュ最適"],
  notBound:["Not bound","未绑定","未綁定","未設定"],
  liveTransferred:["Sent","已回传","已回傳","受信済"],
  liveTtft:["TTFT","首字","首字","TTFT"],
  liveWaitingFirstToken:["Waiting for first token…","等待首字…","等待首字…","最初のトークン待機中…"],
  liveStreaming:["Streaming","正在回传","正在回傳","出力中"],
  liveSilent:["Silent","静默","靜默","無応答"],
  liveIdleEmpty:["Waiting for requests… Set your Agent base URL to this gateway.","等待请求… 将 Agent 的基地址指向当前网关即可开始。","等待請求… 將 Agent 的基底位址指向目前閘道即可開始。","リクエスト待機中… Agent のベース URL をこのゲートウェイに向けてください。"],
  liveIdleRecent:["Waiting for requests… Latest","等待请求… 最近一次","等待請求… 最近一次","待機中… 直近"],
  usageBreakdown:["Usage breakdown","用量分布","用量分佈","使用量内訳"],
  dimProvider:["Provider","供应商","供應商","プロバイダー"],
  dimModel:["Model","模型","模型","モデル"],
  dimClient:["Client","客户端","用戶端","クライアント"],
  dimAccount:["Account","账号槽位","帳號槽位","アカウント"],
  dimAuth:["Auth","认证方式","驗證方式","認証方式"],
  defaultAccount:["Default","默认","預設","既定"],
  guardDetails:["Parameters & terminal commands","参数明细与终端命令","參數明細與終端指令","パラメータ詳細と端末コマンド"],
  shielded:["Protected","保护生效","保護生效","保護作動"],
  showAll:["Show all","展开全部","展開全部","すべて表示"],
  collapse:["Collapse","收起","收起","折りたたむ"],
  searchPlaceholder:["Filter…","筛选…","篩選…","絞り込み…"],
  memPrefix:["Gateway memory","网关内存","閘道記憶體","ゲートウェイメモリ"],
  footerUSP:["Zero ads · Single-provider partial save","无广告 · 单供应商局部保存","無廣告 · 單供應商局部儲存","広告なし · 単一プロバイダー部分保存"],
  storage:["Ledger Storage Health","账本存储健康","帳本儲存健康","台帳ストレージ状態"],
  activeFile:["Active","活跃文件","使用中檔案","アクティブ"],
  archive:["Archive","压缩归档","壓縮封存","アーカイブ"],
  coldDays:["days","天","天","日"],
  storageOk:["Healthy","正常","正常","正常"],
  backupDegraded:["Backup missing or damaged","备份缺失或损坏","備份遺失或損壞","バックアップ欠損または破損"],
  backupUsed:["Using backup","已启用备份","已啟用備份","バックアップ使用中"],
  pending:["Rotation pending","等待轮转","等待輪替","ローテーション待ち"],
  unreadable:["Read failed","读取失败","讀取失敗","読み込み失敗"],
  skippedRows:["Skipped lines","跳过行数","略過行數","スキップ行数"],
  today:["Today","今日","今日","今日"],
  all:["All","全部","全部","すべて"],
  errors:["Errors only","仅看错误","僅看錯誤","エラーのみ"],
  export:["Export CSV","导出 CSV","匯出 CSV","CSV 出力"],
  refresh:["Refresh","刷新","重新整理","更新"],
  byAuth:["Subscription vs API Key","订阅 OAuth vs API Key","訂閱 OAuth vs API Key","サブスク vs API Key"],
  authSub:["Subscription (OAuth)","订阅 OAuth","訂閱 OAuth","サブスクリプション"],
  authApi:["API Key","API Key","API Key","API Key"],
  authPass:["Passthrough","透传认证","透傳認證","パススルー"],
  byAccount:["By Account / Key Slot","按账号 / Key 槽位","按帳號 / Key 槽位","アカウント / キースロット別"],
  accountSlot:["Account slot","账号槽位","帳號槽位","スロット"],
  keySlot:["Key slot","Key 槽位","Key 槽位","キースロット"],
  unslottedAccount:["Unslotted account","未分槽账号","未分槽帳號","未分類アカウント"],
  inShort:["in","输入","輸入","入力"],
  outShort:["out","输出","輸出","出力"],
  cacheReadShort:["cache rd","缓存读","快取讀","キャッシュ読"],
  cacheWriteShort:["cache wr","缓存写","快取寫","キャッシュ書"],
  provider:["By Provider","按 Provider","按 Provider","プロバイダー別"],
  model:["By Model","按模型","按模型","モデル別"],
  client:["By Client","按客户端","按用戶端","クライアント別"],
  budgets:["USD & Token Budgets","USD 与 Token 预算","USD 與 Token 預算","USD・トークン予算"],
  pool:["Provider pool","供应商池","供應商池","プロバイダープール"],
  extensions:["MCP & Plugins","MCP 与本地插件","MCP 與本地外掛","MCP・プラグイン"],
  extMcp:["MCP servers","MCP 服务","MCP 服務","MCP サーバー"],
  extPlugins:["Local plugins","本地插件","本地外掛","ローカルプラグイン"],
  extRoutes:["Plugin routes","插件模型路由","外掛模型路由","プラグインルート"],
  extAllClients:["All clients","全部客户端","全部用戶端","全クライアント"],
  extVisible:["Visible","可见","可見","表示"],
  extHidden:["Hidden","隐藏","隱藏","非表示"],
  extEnabled:["Enabled","已启用","已啟用","有効"],
  extDisabled:["Disabled","已停用","已停用","無効"],
  pluginIdle:["Idle 0 MB","休眠 0 MB","休眠 0 MB","休止 0 MB"],
  pluginRunning:["Running","运行中","執行中","稼働中"],
  extKeyReq:["Key required","需密钥","需金鑰","キー必須"],
  tasks:["Task budgets","单任务预算进度","單任務預算進度","タスク予算進捗"],
  windows:["Upstream quotas & rate limits","上游配额与限流","上游額度與限流","上流クォータ・制限"],
  thresholds:["80% warn / 90% crit","80% 警告 / 90% 严重","80% 警告 / 90% 嚴重","80% 警告 / 90% 危険"],
  stream:["Recent requests","最近请求","最近請求","最近のリクエスト"],
  filterAll:["All","全部","全部","すべて"],
  filterErrors:["Errors","错误","錯誤","エラー"],
  classifierFailures:["Intent routing fallbacks", "意图分流降级次数", "意圖分流降級次數", "意図分類のフォールバック回数"],
  filterFailover:["Failovers","故障转移","容錯移轉","フェイルオーバー"],
  filterBlocked:["Blocked","拦截","攔截","保護"],
  local:["Time","时间","時間","時刻"],
  clientCol:["Client","客户端","用戶端","クライアント"],
  route:["Route","路由","路由","ルート"],
  status:["Status","状态","狀態","状態"],
  duration:["TTFB / Total","首字 / 总耗时","首字 / 總耗時","TTFT / 合計"],
  tokens:["Tokens","Token","Token","トークン"],
  cost:["Cost","费用","費用","コスト"],
  flags:["Result","结果","結果","結果"],
  empty:["No traffic in this window.","此时段暂无请求。","此時段暫無請求。","この期間の通信はありません。"],
  noRequests:["No requests yet.","暂无请求。","暫無請求。","リクエストはまだありません。"],
  noLimits:["No quota or rate-limit data yet.","暂无配额或限流数据。","暫無額度或限流資料。","クォータ・制限データはまだありません。"],
  spend:["Spend","估算花费","估算花費","推定コスト"],
  estimate:["Costs are estimates for reference only and may differ from actual billing.","费用仅供估算参考，不等同于实际账单扣款。","費用僅供估算參考，不等同於實際帳單扣款。","料金は概算であり、実際の請求額と異なる場合があります。"],
  unpriced:["Unpriced","未定价","未定價","未設定"],
  requests:["client requests","次请求","次請求","リクエスト"],
  attempts:["upstream attempts","次上游尝试","次上游嘗試","上流試行"],
  io:["Tokens (In / Out)","Token（输入 / 输出）","Token（輸入 / 輸出）","トークン (入力 / 出力)"],
  total:["Total","总计","總計","合計"],
  cache:["Cache saved","缓存节省","快取節省","キャッシュ節約"],
  hit:["Hit rate","命中率","命中率","ヒット率"],
  burn:["429 / Burn rate","429 与速率","429 與速率","429・消費速度"],
  observed:["Observed","观察","觀察","観測"],
  proxyTcp:["Proxy TCP","代理 TCP","代理 TCP","プロキシ TCP"],
  upstreamTcp:["Upstream TCP","上游 TCP","上游 TCP","上流 TCP"],
  tcpUp:["reachable","可连接","可連線","接続可"],
  tcpDown:["unreachable","无法连接","無法連線","接続不可"],
  lastCheck:["Last check","上次探测","上次探測","最終確認"],
  cooldown:["Cooling down","冷却中","冷卻中","待機中"],
  partialCooldown:["Partial cooldown","部分冷却","部分冷卻","一部待機中"],
  cooldown429:["Rate limit (429)","限流 (429)","限流 (429)","レート制限 (429)"],
  cooldownQuota:["Quota exhausted","额度耗尽","額度耗盡","クォータ上限"],
  cooldownAuth:["Sign-in required","需重新登录","需重新登入","再ログイン必要"],
  cooldownDisabled:["Upstream account disabled","上游账户已停用","上游帳戶已停用","上流アカウント無効"],
  cooldownTemporary:["Upstream failure","上游故障","上游故障","上流エラー"],
  modelScope:["Model","模型","模型","モデル"],
  keyScope:["Key slot","密钥槽位","金鑰槽位","キースロット"],
  subscription:["Subscription OAuth","订阅 OAuth","訂閱 OAuth","サブスク OAuth"],
  apiKey:["API key","API 密钥","API 金鑰","API キー"],
  keyConfigured:["Key configured","密钥已配置","金鑰已設定","キー設定済"],
  keyMissing:["Missing key","缺少密钥","缺少金鑰","キー未設定"],
  credentialsMissing:["Credentials missing","缺少凭据","缺少憑證","認証情報なし"],
  passthroughAuth:["Client credentials","透传客户端凭据","透傳用戶端憑證","パススルー"],
  gateCommands:["Terminal pause/resume commands","终端暂停/恢复命令","終端暫停/恢復指令","端末停止/再開コマンド"],
  privacyGuard:["Privacy redaction","隐私脱敏","隱私脫敏","プライバシー保護"],
  guardOn:["On","开","開","オン"],
  guardOff:["Off","关","關","オフ"],
  redacted:["redacted","次脱敏","次脫敏","マスク"],
  restored:["restored","次还原","次還原","復元"],
  resets:["Resets in","重置倒计时","重置倒數","リセットまで"],
  left:["left","剩余","剩餘","残り"],
  connected:["SSE live","SSE 已连接","SSE 已連線","SSE 接続中"],
  reconnecting:["Reconnecting…","正在重连…","正在重連…","再接続中…"],
  light:["Light","亮色","淺色","ライト"],
  dark:["Dark","暗色","深色","ダーク"],
  read:["Read","读","讀","読"],
  write:["Write","写","寫","書"],
  serving:["Serving","当前服务","目前服務","稼働中"],
  disabled:["Disabled","已停用","已停用","無効"],
  hybrid:["Hybrid · Sub → API","混合 · 订阅→API","混合 · 訂閱→API","ハイブリッド"],
  valid:["Valid","有效","有效","有効"],
  expiring:["Expiring soon","即将过期","即將過期","期限間近"],
  expired:["Expired","已过期","已過期","期限切れ"],
  refreshReq:["Refresh needed","待刷新","待更新","更新必要"],
  relogin:["Relogin required","需重新登录","需重新登入","再ログイン必要"],
  degraded:["Degraded","刷新异常","更新異常","更新異常"],
  healthy:["Refresh ok","刷新健康","更新健康","更新正常"],
  ready:["Auto-refresh ready","自动刷新就绪","自動更新就緒","自動更新可"],
  manual:["Re-import only","仅手动导入","僅手動匯入","手動取込のみ"],
  expIn:["expires in","过期倒计时","過期倒數","残り"],
  expAgo:["expired","已过期","已過期","期限切れ"],
  src:["source","来源","來源","取得元"],
  reqBudget:["Requests","请求预算","請求預算","リクエスト上限"],
  bytesBudget:["Input bytes","输入字节","輸入位元組","入力上限"],
  gateArmed:["Gate armed","急停已就绪","急停已就緒","ゲート待機"],
  gateStoppedPill:["STOPPED · 503","已急停 · 503","已急停 · 503","緊急停止 · 503"],
  gatePausedPill:["PAUSED · 503","已暂停 · 503","已暫停 · 503","一時停止 · 503"],
  gateOpenBanner:["Emergency stop — every new request returns HTTP 503 and in-flight streams were aborted.","紧急停止 — 所有新请求返回 HTTP 503，进行中的流已中止。","緊急停止 — 所有新請求回傳 HTTP 503，進行中的串流已中止。","緊急停止 — 新規リクエストは HTTP 503、実行中ストリームは中断されました。"],
  gatePausedBanner:["Gateway paused — new requests return HTTP 503. Requests already running finish normally.","网关已暂停 — 新请求返回 HTTP 503，已在进行的请求会正常完成。","閘道已暫停 — 新請求回傳 HTTP 503，已在進行的請求會正常完成。","ゲートウェイ一時停止中 — 新規リクエストは HTTP 503 を返します。"],
  gateResumeHint:["This page is read-only. Resume with the command under Protection or the paired Android companion.","本页面只读。请使用“保护”抽屉中的命令或已配对的手机伴侣恢复。","本頁面唯讀。請使用「保護」抽屜中的指令或已配對的手機夥伴恢復。","このページは読み取り専用です。保護ドロワーのコマンドまたはコンパニオンから再開してください。"],
  gateReadOnly:["This dashboard is read-only and cannot change the gate. In a terminal, set","此面板只读，无法修改闸门。请在终端中将","此面板唯讀，無法修改閘門。請在終端機中將","読み取り専用です。端末で"],
  gateCtrlHint:["to the directory passed to --control-dir, then run:","设为启动时 --control-dir 指定的目录，然后运行：","設為啟動時 --control-dir 指定的目錄，然後執行：","を --control-dir に設定し実行してください："],
  pauseCmd:["Pause","暂停","暫停","一時停止"],
  resumeCmd:["Resume","恢复","恢復","再開"],
  copy:["Copy","复制","複製","コピー"],
  copied:["Copied to clipboard.","已复制到剪贴板。","已複製到剪貼簿。","コピーしました。"],
  copyFailed:["Copy blocked by the browser. The command is selected; press Ctrl+C / ⌘C.","浏览器阻止了复制。命令已选中，请按 Ctrl+C / ⌘C。","瀏覽器阻擋了複製。指令已選取，請按 Ctrl+C / ⌘C。","コピーがブロックされました。Ctrl+C / ⌘C でコピーしてください。"],
  safety:["Protection","保护","保護","保護"],
  safetySub:["Budget · Loop · Privacy","预算熔断 · 防循环 · 隐私脱敏","預算熔斷 · 防迴圈 · 隱私脫敏","予算・ループ・プライバシー"],
  gateState:["Pause gate","暂停开关","暫停開關","一時停止ゲート"],
  perTaskBytes:["input per task","每任务输入上限","每任務輸入上限","タスク入力上限"],
  loopGuard:["Loop guard","防循环","防迴圈","ループ防止"],
  requestBudget:["Budget breaker","预算熔断","預算熔斷","予算ブレーカー"],
  maxAttempts:["Attempts per request","每请求尝试次数","每請求嘗試次數","試行回数"],
  active:["Running","运行中","執行中","稼働中"],
  paused:["Paused","已暂停","已暫停","一時停止"],
  open:["Stopped","已急停","已急停","緊急停止"],
  activeSub:["New requests allowed","允许新请求","允許新請求","新規リクエスト許可"],
  blockedSub:["New requests get HTTP 503","新请求返回 HTTP 503","新請求回傳 HTTP 503","新規は HTTP 503"],
  noGate:["Not configured","未配置","未設定","未設定"],
  noGateSub:["Start with --control-dir to enable","使用 --control-dir 启动以启用","使用 --control-dir 啟動以啟用","--control-dir で有効化"],
  identical:["identical requests","次相同请求","次相同請求","同一リクエスト"],
  within:["within","时间窗","時間窗","期間"],
  dupOff:["Off","已关闭","已關閉","オフ"],
  perTask:["req / task","次 / 任务","次 / 任務","回 / タスク"],
  attemptsUnit:["attempts","次","次","回"],
  oneAttempt:["attempt","次","次","回"],
  retriesUnit:["connect retries","次连接重试","次連線重試","再試行"],
  used:["used","已用","已用","使用済"],
  of:["of","/","/","/"],
  unavailable:["Unavailable","不可用","不可用","利用不可"]
};
const system=matchMedia("(prefers-color-scheme:dark)");
function stored(key){try{return localStorage.getItem("magpie.dashboard."+key)}catch{return null}}
function save(key,value){try{localStorage.setItem("magpie.dashboard."+key,value)}catch{}}
function detectLang(raw){
  const s=String(raw||"en").toLowerCase();
  if(s.startsWith("ja"))return "ja";
  if(s.startsWith("zh"))return /-(tw|hk|mo|hant)/.test(s)?"zh-TW":"zh-CN";
  return "en";
}
let lang=detectLang(stored("lang")||navigator.language);
const langIdx=()=>lang==="ja"?3:lang==="zh-TW"?2:lang==="zh-CN"?1:0;
const t=key=>(labels[key]||labels.unavailable)[langIdx()]||(labels[key]||[""])[0];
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
  $("language").value=lang;
  $("prov-search").placeholder=t("searchPlaceholder");
  $("trace-search").placeholder=t("searchPlaceholder");
  theme(stored("theme"));
  renderQuota();
  renderStatusPanels();
  renderLivePulse();
  renderTraces();
  renderCooldowns();
  $("stream-state").textContent=t(connected?"connected":"reconnecting");
}
$("theme").onclick=()=>{const value=document.documentElement.dataset.theme==="dark"?"light":"dark";save("theme",value);theme(value);};
system.addEventListener("change",()=>theme(stored("theme")));
$("language").addEventListener("change",e=>{lang=detectLang(e.target.value);save("lang",lang);language();});
$("refresh-btn").onclick=()=>refresh();
$("more-btn").onclick=e=>{
  e.stopPropagation();
  const pop=$("more-pop");
  const open=pop.hidden;
  pop.hidden=!open;
  $("more-btn").setAttribute("aria-expanded",String(open));
};
$("agent-cli-btn").onclick=e=>{
  e.stopPropagation();
  const pop=$("agent-cli-pop");
  pop.hidden=!pop.hidden;
};
document.addEventListener("click",e=>{
  if(!e.target.closest(".menu-wrap")){const mp=$("more-pop"),mb=$("more-btn");if(mp)mp.hidden=true;if(mb)mb.setAttribute("aria-expanded","false");}
  if(!e.target.closest(".cli-wrap")){const cp=$("agent-cli-pop");if(cp)cp.hidden=true;}
});

const esc=s=>String(s??"").replace(/[&<>"']/g,c=>({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"}[c]));
const fin=v=>{if(v==null||typeof v==="boolean"||typeof v==="object"||(typeof v==="string"&&!v.trim()))return null;const n=Number(v);return Number.isFinite(n)?n:null};
const num=v=>fin(v)??0;
const arr=v=>Array.isArray(v)?v.filter(x=>x&&typeof x==="object"):[];
const obj=v=>v&&typeof v==="object"&&!Array.isArray(v)?v:{};
const str=v=>typeof v==="string"?v:typeof v==="number"&&Number.isFinite(v)?String(v):"";
const tokOf=b=>{b=obj(b);return fin(b.total_tokens)??(num(b.input_tokens)+num(b.output_tokens))};
const pctOf=(p,used,limit)=>{let x=fin(p);if(x==null){const u=fin(used),l=fin(limit);x=u!=null&&l!=null&&l>0?u/l*100:null}return x==null?null:Math.max(0,x)};
const pctTxt=(x,d=1)=>x==null?"—":x.toFixed(d)+"%";
const pctW=x=>Math.min(100,Math.max(0,x||0));
const pctCls=x=>x==null?"":x>=90?"err":x>=80?"warn":"ok";
const fmtTok=v=>{const n=Math.max(0,num(v));return n>=1e6?(n/1e6).toFixed(2)+"M":n>=1e3?(n/1e3).toFixed(1)+"k":String(Math.round(n))};
const fmtLiveBytes=v=>{const n=Math.max(0,num(v));return n>=1048576?(n/1048576).toFixed(2)+" MB":n>=1024?(n/1024).toFixed(1)+" KB":Math.round(n)+" B"};
const fmtBytes=v=>{const n=Math.max(0,num(v));return n>=1048576?(n/1048576).toFixed(1)+" MiB":n>=1024?(n/1024).toFixed(1)+" KiB":Math.round(n)+" B"};
const fmtUsd=v=>{const n=num(v);return n<=0?"$0.0000":n<0.01?"$"+n.toFixed(6):n<1?"$"+n.toFixed(4):"$"+n.toFixed(2)};
const cost=b=>{b=obj(b);return b.priced===false||b.unpriced_requests?(num(b.cost_usd)>0?fmtUsd(b.cost_usd)+" + ":"")+t("unpriced"):fmtUsd(b.cost_usd)};
const fmtSec=v=>{const f=fin(v);if(f==null)return "";const s=Math.max(0,Math.round(f));return s>=86400?Math.floor(s/86400)+"d "+Math.floor((s%86400)/3600)+"h":s>=3600?Math.floor(s/3600)+"h "+Math.floor((s%3600)/60)+"m":s>=60?Math.floor(s/60)+"m "+(s%60)+"s":s+"s"};
const fmtTime=v=>{const ms=fin(v);if(ms==null)return "—";const d=new Date(ms);if(Number.isNaN(d.getTime()))return "—";return[d.getHours(),d.getMinutes(),d.getSeconds()].map(x=>String(x).padStart(2,"0")).join(":")};

function upsertLive(raw){
  if(!raw||typeof raw!=="object")return;
  const id=fin(raw.id);if(id==null)return;
  const now=Date.now(),prev=liveMap.get(id);
  const bOut=Math.max(0,num(raw.bytes_out)),prevB=prev?prev.bytes_out:0,delta=Math.max(0,bOut-prevB);
  const started=fin(raw.started_unix_ms)??prev?.started_unix_ms??now;
  const lastByteAt=!prev?(bOut>0?now:started):(delta>0?now:prev.lastByteAt);
  const history=prev?prev.history.slice(-11):[];
  if(!prev||delta>0||!history.length)history.push(delta>0?delta:bOut>0?Math.min(bOut,256):0);
  liveMap.set(id,{
    id,started_unix_ms:started,
    client:str(raw.client)||prev?.client||"Generic",
    agent:str(raw.agent)||prev?.agent||"",
    provider:str(raw.provider)||prev?.provider||"routing",
    request_model:str(raw.request_model)||prev?.request_model||"",
    routed_model:str(raw.routed_model)||prev?.routed_model||"",
    group:str(raw.group)||prev?.group||"",
    stream:Boolean(raw.stream??prev?.stream),
    ttfb_ms:fin(raw.ttfb_ms)??prev?.ttfb_ms??null,
    bytes_out:Math.max(bOut,prevB),
    output_tokens:Math.max(0,num(raw.output_tokens),prev?.output_tokens||0),
    est_output_tokens:Math.max(0,num(raw.est_output_tokens),prev?.est_output_tokens||0),
    tps:fin(raw.tps)??prev?.tps??null,
    lastByteAt,history
  });
}
function syncLiveSnapshot(list){
  const active=new Set();
  for(const item of arr(list)){
    const id=fin(item.id);
    if(id!=null){active.add(id);upsertLive(item);}
  }
  for(const id of [...liveMap.keys()])if(!active.has(id))liveMap.delete(id);
}
function sparkSvg(history,silent){
  const pts=history.length?history.slice(-12):[0,0,0,0,0,0];
  const pad=pts.length<12?[...Array(12-pts.length).fill(0),...pts]:pts;
  const max=Math.max(1,...pad);
  return `<svg class="spark ${silent?"silent":""}" viewBox="0 0 62 16" width="62" height="16" aria-hidden="true">${pad.map((v,i)=>{const h=v>0?Math.max(3,Math.round(v/max*14)):2;return `<rect x="${i*5+1}" y="${16-h}" width="3" height="${h}" rx="1.5"/>`}).join("")}</svg>`;
}
function renderLivePulse(){
  const el=$("live-pulse-list");if(!el)return;
  const entries=[...liveMap.values()].sort((a,b)=>a.started_unix_ms-b.started_unix_ms);
  const now=Date.now();
  if(entries.length){
    el.innerHTML=`<div class="live-list">${entries.map(e=>{
      const elapsedS=Math.max(0,(now-e.started_unix_ms)/1000);
      const silentMs=Math.max(0,now-(e.lastByteAt||e.started_unix_ms));
      const isSilent=silentMs>=3000;
      const silentS=Math.floor(silentMs/1000);
      const toks=e.output_tokens>0?e.output_tokens:e.est_output_tokens;
      const hasFirstToken=e.ttfb_ms!=null||toks>0;
      const tokPfx=e.output_tokens>0?"":"~";
      const tps=hasFirstToken?(e.tps!=null&&e.tps>0?e.tps:(elapsedS>0.1&&toks>0?toks/elapsedS:0)):0;
      const target=e.routed_model?`${e.provider}/${e.routed_model}`:e.provider;
      const routeHtml=e.group
        ?`<span class="mono">${esc("group/"+e.group)}</span><span class="muted">→</span><span class="mono">${esc(target)}</span>`
        :`<span class="mono">${esc(target)}</span><span class="tag">${esc(t("modeDirect"))}</span>`;
      const parts=hasFirstToken?[
        `<span class="mono" data-testid="live-bytes">${esc(t("liveTransferred"))} ${esc(fmtLiveBytes(e.bytes_out))}</span>`,
        `<span class="mono">${esc(tokPfx+Math.round(toks).toLocaleString("en-US")+" tok")}</span>`,
        tps>0?`<span class="mono">${esc(tps.toFixed(1)+" tok/s")}</span>`:"",
        e.ttfb_ms!=null?`<span class="mono muted" data-testid="live-ttft">${esc(t("liveTtft"))} ${Math.round(e.ttfb_ms)} ms</span>`:"",
        `<span class="mono muted">${esc(elapsedS.toFixed(1)+" s")}</span>`
      ].filter(Boolean).join('<span class="sep">·</span>'):[
        `<span class="mono" data-testid="live-bytes">${esc(t("liveTransferred"))} ${esc(fmtLiveBytes(e.bytes_out))}</span>`,
        `<span class="muted" data-testid="live-waiting">${esc(t("liveWaitingFirstToken"))}</span>`,
        `<span class="mono muted">${esc(elapsedS.toFixed(1)+" s")}</span>`
      ].join('<span class="sep">·</span>');
      const statusSlot=isSilent
        ?`<span class="tag warn live-status-slot" data-testid="live-silent">${esc(t("liveSilent"))} ${silentS} s</span>`
        :`<span class="tag ok live-status-slot" data-testid="live-active">${esc(t("liveStreaming"))}</span>`;
      return `<div class="live-row ${isSilent?"is-silent":""}" data-testid="live-row" data-inflight-id="${esc(e.id)}">
        <div class="live-row-head">
          <span class="live-dot ${isSilent?"silent":""}" aria-hidden="true"></span>
          <strong>${esc(e.client)}</strong><span class="muted">→</span>${routeHtml}
        </div>
        <div class="live-row-meta"><div class="live-pulse-bar">${sparkSvg(e.history,isSilent)}${statusSlot}</div><div class="live-metrics">${parts}</div></div>
      </div>`;
    }).join("")}</div>`;
    return;
  }
  const latest=traces.length?traces[traces.length-1]:null;
  if(latest){
    const tok=Math.round(num(latest.input_tokens)+num(latest.output_tokens));
    el.innerHTML=`<div class="live-idle" data-testid="live-idle"><span class="dot"></span><span>${esc(t("liveIdleRecent"))} ${fmtTime(latest.time_unix_ms)} · ${esc(str(latest.client)||str(latest.agent)||"Generic")} · ${esc(str(latest.status)||"—")} · ${fmtTok(tok)} tok</span></div>`;
  }else{
    const listen=str(obj(obj(statusData).config).listen);
    const proto=typeof location!=="undefined"&&location.protocol?location.protocol:"http:";
    const origin=listen?proto+"//"+listen:(typeof location!=="undefined"&&location.origin?location.origin:"");
    el.innerHTML=`<div class="live-idle" data-testid="live-idle"><span class="dot"></span><span>${esc(t("liveIdleEmpty"))}</span>${origin?`<code class="prov-cmd">ANTHROPIC_BASE_URL=${esc(origin)}</code>`:""}</div>`;
  }
}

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
  if(!entries.length){$("by-auth").innerHTML="";$("by-auth-sub").textContent="";return;}
  const max=Math.max(1,...entries.map(([,b])=>tokOf(b)));
  const totalTok=entries.reduce((s,[,b])=>s+tokOf(b),0);
  $("by-auth-sub").textContent=`${fmtTok(totalTok)} tok`;
  $("by-auth").innerHTML=entries.map(([k,b])=>{
    const label=k==="subscription"?t("authSub"):k==="api_key"?t("authApi"):k==="passthrough"?t("authPass"):k;
    const cls=k==="subscription"?"ok":"";
    const tot=tokOf(b),pct=pctW(Math.round((tot/max)*100));
    const reqs=Math.round(fin(b.client_requests)??num(b.requests));
    const fo=num(b.failovers)>0?` · ${Math.round(num(b.failovers))} fo`:"";
    return `<div class="bar-row"><span title="${esc(label)}"><span class="tag ${k==="subscription"?"ok":""}">${esc(k==="subscription"?"SUB":k==="api_key"?"API":k)}</span>${esc(label)}</span><div class="meter"><span class="${cls}" style="width:${pct}%"></span></div><span class="mono small muted">${fmtTok(tot)} · ${reqs} req${fo} · ${cost(b)}</span></div>`;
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
  const providerMap=obj(providers);
  const statusProvSet=new Set(arr(obj(statusData).providers).map(p=>str(p.name)).filter(Boolean));
  const isKnownProvider=name=>Boolean(name&&(Object.prototype.hasOwnProperty.call(providerMap,name)||statusProvSet.has(name)));
  $("by-account").innerHTML=entries.map(([key,b])=>{
    const raw=str(key), match=/^(.*?) \(([^()]*)\)$/.exec(raw);
    const candidate=match?match[1]:raw;
    const provider=isKnownProvider(candidate)?candidate:null;
    const account=match?match[2].trim():"";
    const keyFormat=/^key([1-9][0-9]*)\/([1-9][0-9]*)$/i.exec(account);
    const shortFormat=/^K([1-9][0-9]*)$/.exec(account);
    const trustedSlot=keyFormat && Number(keyFormat[1])<=Number(keyFormat[2])
      ? t("keySlot")+" "+Number(keyFormat[1])+"/"+Number(keyFormat[2])
      : shortFormat ? t("keySlot")+" "+Number(shortFormat[1]) : null;
    const slotText=provider?(match?(trustedSlot||t("unslottedAccount")):t("defaultAccount")):t("unslottedAccount");
    const tot=tokOf(b),pct=pctW(Math.round((tot/max)*100));
    const attempts=Math.round(fin(b.upstream_attempts)??num(b.requests));
    const failoverCount=Math.round(num(b.failovers));
    const clientRequests=fin(b.client_requests);
    const reqs=Math.round(clientRequests==null?Math.max(0,attempts-failoverCount):clientRequests);
    const fo=failoverCount>0?` · ${failoverCount} fo`:"";
    const detail=`${reqs} req · ${attempts} ${t("attempts")} · ${t("inShort")} ${fmtTok(b.input_tokens)} / ${t("outShort")} ${fmtTok(b.output_tokens)} · ${t("cacheReadShort")} ${fmtTok(b.cache_read_tokens)} / ${t("cacheWriteShort")} ${fmtTok(b.cache_write_tokens)}${fo} · ${cost(b)}`;
    return `<div class="bar-row account-row"><span class="account-label"><span class="account-provider mono">${esc(provider||"")}</span><span class="account-slot">${esc(slotText)}</span></span><div class="meter"><span style="width:${pct}%"></span></div><span class="mono small muted" title="${esc(detail)}">${esc(detail)}</span></div>`;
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
function isShieldFlag(f){return f==="loop_blocked"||f==="budget_blocked"||f==="duplicate_request"||f==="task_requests_exceeded"||f==="task_input_bytes_exceeded";}
function renderTraces(){
  const flagsOf=r=>Array.isArray(r.flags)?r.flags.map(str).filter(Boolean):[];
  const q=traceSearch.trim().toLowerCase();
  const filtered=traces.filter(r=>{
    const fs=flagsOf(r);
    const isErr=num(r.status)>=400||r.blocked||fs.includes("incomplete_stream");
    if(errOnly||traceFilter==="errors"){if(!isErr)return false;}
    else if(traceFilter==="failover"){if(!fs.includes("failover")&&!r.failover_from)return false;}
    else if(traceFilter==="blocked"){if(!r.blocked)return false;}
    if(q){
      const hay=[str(r.client),str(r.agent),str(r.provider),str(r.routed_model),str(r.request_model),str(r.reason),str(r.status),...fs].join(" ").toLowerCase();
      if(!hay.includes(q))return false;
    }
    return true;
  }).slice().reverse();
  const shown=traceExpanded?filtered:filtered.slice(0,10);
  const moreWrap=$("trace-more-wrap"),moreBtn=$("trace-more-btn");
  if(filtered.length>10){
    moreWrap.classList.remove("hidden");
    moreBtn.textContent=traceExpanded?t("collapse"):`${t("showAll")} (${filtered.length})`;
  }else{moreWrap.classList.add("hidden");}
  $("trace-body").innerHTML=shown.length?shown.map(r=>{
    const fs=flagsOf(r);
    const isShield=Boolean(r.blocked)&&(!r.reason||isShieldFlag(str(r.reason))||fs.some(isShieldFlag));
    const isErr=!isShield&&(num(r.status)>=400||r.blocked||fs.includes("incomplete_stream"));
    const prov=str(r.provider),routed=str(r.routed_model),reqModel=str(r.request_model);
    const target=prov?(routed?`${prov}/${routed}`:prov):str(r.path);
    const route=reqModel&&reqModel!==routed&&reqModel!==target?`${reqModel} → ${target}`:target;
    const flags=fs.map(f=>{
      const text=f==="failover"&&str(r.failover_from)?`failover:${str(r.failover_from)}${str(r.failover_reason)?"("+str(r.failover_reason)+")":""}`:f;
      const cls=isShieldFlag(f)?"shield":f==="incomplete_stream"?"err":f==="failover"?"warn":"";
      return `<span class="tag ${cls}">${isShieldFlag(f)?"🛡 ":""}${esc(text)}</span>`;
    }).join("");
    const result=isShield
      ?`<span class="tag shield">🛡 ${esc(t("shielded"))}${str(r.reason)?` · ${esc(str(r.reason))}`:""}</span>${flags}`
      :isErr
        ?`<span class="tag err">${esc(str(r.reason)||str(r.status)||"error")}</span>${flags}`
        :flags||'<span class="muted">ok</span>';
    const rowCls=isShield?"trace-row shield":isErr?"trace-row err":"trace-row";
    const expanded=expandedTraceSeq===r.seq;
    const detailHtml=expanded?`<tr class="detail-row"><td colspan="8"><span class="mono">${esc(str(r.method)||"—")} ${esc(str(r.path)||"/")}</span>${str(r.group)?` · group/${esc(str(r.group))}`:""}${str(r.task)?` · task ${esc(str(r.task))}`:""}${str(r.failover_from)?` · failover ${esc(str(r.failover_from))} (${esc(str(r.failover_reason))})`:""}</td></tr>`:"";
    return `<tr class="${rowCls}" data-seq="${esc(r.seq)}"><td class="mono">${fmtTime(r.time_unix_ms)}</td><td>${esc(str(r.client)||str(r.agent)||"Generic")}</td><td class="mono route-cell">${esc(route)}${str(r.account)?` <span class="muted">(${esc(str(r.account))})</span>`:""}</td><td class="mono">${esc(str(r.status)||"—")}</td><td class="mono">${fin(r.ttfb_ms)!=null?Math.round(fin(r.ttfb_ms))+"ms / ":""}${Math.round(num(r.duration_ms))}ms</td><td class="mono">${fmtTok(r.input_tokens)} / ${fmtTok(r.output_tokens)} / ${fmtTok(r.cache_read_tokens)}</td><td class="mono">${cost(r)}</td><td>${result}</td></tr>${detailHtml}`;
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
    gp.className="pill neutral";gp.textContent=gate==="active"?t("gateArmed"):"";
    gb.className="";gb.innerHTML="";
  }
}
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
  const guard=pos(cfg.max_identical_requests),dupWin=pos(cfg.duplicate_window_ms),budget=pos(cfg.max_task_requests),attempts=pos(cfg.max_attempts),retries=pos(cfg.retries);
  const bytes=pos(cfg.max_task_input_bytes),privacy=obj(st.privacy);
  const privacyKnown=typeof privacy.enabled==="boolean";
  const privacyCounts=privacyKnown?`${pos(privacy.redacted_count)} ${t("redacted")} · ${pos(privacy.restored_count)} ${t("restored")}`:"";
  const gateRow=gate==="active"?["ok",t("active"),t("activeSub")]:gate==="paused"?["warn",t("paused"),t("blockedSub")]:gate==="open"?["err",t("open"),t("blockedSub")]:["",t("noGate"),t("noGateSub")];
  const rows=[
    [gateRow[0],t("gateState"),gateRow[1],gateRow[2]],
    [privacy.enabled===true?"ok":"",t("privacyGuard"),privacyKnown?t(privacy.enabled?"guardOn":"guardOff"):t("unavailable"),privacyCounts],
    ["",t("loopGuard"),guard&&dupWin?`≤ ${guard} ${t("identical")}`:t("dupOff"),guard&&dupWin?`${t("within")} ${dupWin>=1000?(dupWin/1000)+"s":dupWin+"ms"}`:""],
    ["",t("requestBudget"),budget?`${budget} ${t("perTask")}`:t("unavailable"),bytes?`${fmtBytes(bytes)} ${t("perTaskBytes")}`:""],
    ["",t("maxAttempts"),attempts?`${attempts} ${t(attempts===1?"oneAttempt":"attemptsUnit")}`:t("unavailable"),`${retries} ${t("retriesUnit")}`]
  ];
  $("safety-sub").textContent=t("safetySub");
  renderGateCmds(gate);
  const gb=$("guard-bar");
  if(gb){
    const items=[
      [budget>0,"requestBudget",budget?`${t("guardOn")} (${budget}/${fmtBytes(bytes)})`:t("guardOff")],
      [guard>0&&dupWin>0,"loopGuard",guard&&dupWin?`${t("guardOn")} (≤${guard}/${dupWin>=1000?(dupWin/1000)+"s":dupWin+"ms"})`:t("guardOff")],
      [privacy.enabled===true,"privacyGuard",privacyKnown?`${t(privacy.enabled?"guardOn":"guardOff")}${privacy.enabled?` (${pos(privacy.redacted_count)} ${t("redacted")})`:""}`:t("unavailable")]
    ];
    gb.innerHTML=items.map(([on,k,sub])=>`<span class="guard-pill"><span class="dot ${on?"ok":""}"></span><span>${esc(t(k))}</span><span class="muted small">${esc(sub)}</span></span>`).join("");
  }
  $("safety-kpis").innerHTML=rows.map(([cls,label,value,sub])=>`<div class="kpi ${cls}"${label===t("gateState")?' id="gate-state" data-gate="'+esc(gate||"none")+'"':""}><div class="label">${esc(label)}</div><div class="val">${esc(value)}</div><div class="sub">${esc(sub)}</div></div>`).join("");
}
function renderStepAndOnboarding(st){
  const providers=arr(st.providers);
  const readyProviders=providers.filter(p=>p.enabled&&(p.api_key_configured||obj(p.oauth).configured));
  const step1=readyProviders.length>0;
  const routes=obj(st.agent_routes);
  const boundCount=AGENTS.filter(([id])=>Boolean(str(routes[id]))).length;
  const step2=boundCount>0;
  const tot=obj(obj(st.usage_ledger).totals);
  const step3=num(tot.client_requests)>0||num(tot.requests)>0||traces.length>0||liveMap.size>0||num(st.in_flight)>0;
  const allDone=step1&&step2&&step3;
  const bar=$("step-bar");
  bar.className=allDone?"step-bar compact":"step-bar";
  const item=(idx,done,active,title,meta)=>`<span class="step-item ${done?"done":active?"active":""}"><span class="step-num">${done?"✓":idx}</span><span>${esc(title)}</span>${meta?`<span class="muted mono small">${esc(meta)}</span>`:""}</span>`;
  const liveCount=liveMap.size||Math.round(num(st.in_flight));
  bar.innerHTML=[
    item(1,step1,!step1,t("stepProviders"),step1?`${readyProviders.length}`:""),
    '<span class="step-arrow" aria-hidden="true">→</span>',
    item(2,step2,step1&&!step2,t("stepBind"),step2?`${boundCount}/${AGENTS.length}`:""),
    '<span class="step-arrow" aria-hidden="true">→</span>',
    item(3,step3,step1&&step2&&!step3,t("stepChat"),liveCount>0?`${liveCount} ${t("stepActive")}`:step3?t("stepDone"):"")
  ].join("");

  const emptyEl=$("empty-onboarding");
  const isZeroProviders=!providers.length;
  emptyEl.classList.toggle("hidden",!isZeroProviders);
  $("agent-routing-card").classList.toggle("hidden",isZeroProviders);
  $("usage-card").classList.toggle("hidden",isZeroProviders&&!Object.keys(obj(quota.by_provider)).length);
  $("kpis").classList.toggle("hidden",isZeroProviders&&!num(obj(quota.totals).requests));
  $("safety-card").classList.toggle("hidden",isZeroProviders&&!st.gate);
  $("trace-card").classList.toggle("hidden",isZeroProviders&&!traces.length);
  if(isZeroProviders){
    const [id,name,,url,model,env]=PRESETS.find(p=>p[0]===selectedPreset)||PRESETS[0];
    const importing=onboardAction==="import";
    const command=importing?"magpie-rust import-magpie --dry-run":`magpie-rust provider add ${id}`+(env?` --api-key-env ${env}`:"");
    emptyEl.innerHTML=`
      <div><h1>${esc(t("onboardTitle"))}</h1><p>${esc(t("onboardIntro"))}</p></div>
      <div class="preset-grid">${PRESETS.map(([id,name,abbr])=>`<button type="button" class="preset-chip ${selectedPreset===id?"on":""}" data-preset="${id}"><span class="preset-badge">${esc(abbr)}</span><span>${esc(name)}</span></button>`).join("")}</div>
      <div class="onboard-actions">
        <button type="button" class="btn primary" id="onboard-add-btn">${esc(t("addProviderBtn"))}</button>
        <button type="button" class="btn" id="onboard-import-btn">${esc(t("importMagpieBtn"))}</button>
      </div>
      <div class="onboard-cmd" id="onboard-cmd" ${onboardAction?"":"hidden"}>
        <div class="small mono" style="overflow-wrap:anywhere" ${importing?"hidden":""}>${esc(model)} · ${esc(url)}</div>
        <div class="cmd-row"><span class="cmd-label">${importing?"Magpie":esc(name)}</span><code class="cmd" id="onboard-cmd-code">${esc(command)}</code><button type="button" class="btn" data-copy="onboard-cmd-code">${esc(t("copy"))}</button></div>
      </div>`;
  }
}
function providerHealth(p,u,activeCds){
  if(!p||!p.enabled)return {dot:"",isWarn:false,isErr:false,cdSec:0,r429:0};
  const r429=Math.round(num(u.status_429)),succ=Math.round(num(u.success));
  const cooling=activeCds.filter(cd=>cd.provider===p.name);
  const now=Date.now();
  const cdUntil=cooling.length?Math.min(...cooling.map(cd=>num(cd.until_unix_ms))):0;
  const cdSec=cdUntil?Math.max(1,Math.ceil((cdUntil-now)/1000)):0;
  const oa=oauthBadgeParts(p);
  const dot=oa&&(oa.hState==="relogin_required"||oa.st==="expired"||oa.st==="missing")?"err":(p.auth==="api-key"&&!p.api_key_configured)?"warn":cdUntil?"warn":(r429>=3||(r429>0&&succ===0))?"warn":oa&&(oa.hState==="degraded"||oa.st==="expiring_soon"||oa.st==="refresh_required")?"warn":"ok";
  return {dot,isWarn:dot==="warn",isErr:dot==="err",cdSec,r429};
}
function renderAgentRouting(st){
  const routes=obj(st.agent_routes),providers=arr(st.providers),groups=arr(st.groups);
  const pMap=new Map(providers.map(p=>[p.name,p]));
  const gMap=new Map(groups.map(g=>[g.name,g]));
  const byProv=obj(quota.by_provider&&typeof quota.by_provider==="object"?quota.by_provider:obj(st.usage_ledger).by_provider);
  const activeCds=activeCooldowns(Date.now());
  const latestGroupHit=gName=>{
    for(let i=traces.length-1;i>=0;i--){
      if(traces[i].group===gName&&traces[i].provider&&num(traces[i].status)<400)return str(traces[i].provider);
    }
    return str(st.current_provider);
  };
  $("agent-cli-code").textContent=AGENTS.map(([id])=>`magpie-rust ${id} ${str(routes[id])||"<provider/model | group/name>"}`).join("\n");
  $("agent-routing-list").innerHTML=AGENTS.map(([id,name,nativeProto])=>{
    const route=str(routes[id]);
    const isGroup=route.startsWith("group/");
    const gName=isGroup?route.slice(6):"";
    const groupObj=isGroup?gMap.get(gName):null;
    let targetHtml="";
    if(!route){
      targetHtml=`<span class="muted small">${esc(t("notBound"))}</span>`;
    }else if(isGroup){
      if(groupObj){
        const hit=latestGroupHit(gName);
        const hops=arr(groupObj.targets).map((x,i)=>{
          const pName=str(x.provider),p=pMap.get(pName),u=obj(byProv[pName]);
          const h=providerHealth(p,u,activeCds);
          const isCur=Boolean(hit&&hit===pName&&!h.isErr&&!h.isWarn);
          const cls=isCur?"is-current":h.isErr?"is-err":h.isWarn?"is-warn":"";
          const badge=h.r429>0?`<span class="tag ${h.isErr?"err":"warn"}">${h.r429}×429</span>`:h.cdSec>0?`<span class="tag warn">${fmtSec(h.cdSec)}</span>`:"";
          return `${i>0?'<span class="hop-arrow">→</span>':""}<span class="hop ${cls}" data-hop-provider="${esc(pName)}"><span class="dot ${h.dot}"></span><span>${esc(pName)}</span>${badge}</span>`;
        }).join("");
        targetHtml=`<strong class="mono small">${esc(route)}</strong><span class="hop-chain">${hops}</span>`;
      }else{
        targetHtml=`<strong class="mono small">${esc(route)}</strong><span class="tag warn" data-testid="group-unresolved">${esc(t("groupUnresolved"))}</span>`;
      }
    }else{
      const provName=route.split("/")[0];
      const provObj=pMap.get(provName);
      const cacheOk=Boolean(provObj&&(provObj.protocol===nativeProto||(id==="opencode"&&(provObj.protocol==="openai"||provObj.protocol==="anthropic"))));
      const hint=id==="codex"&&provObj?.protocol==="openai"?"Responses → Chat Completions":"";
      targetHtml=`<strong class="mono small">${esc(route)}</strong>${cacheOk?`<span class="tag ok">${esc(t("cacheFriendly"))}</span>`:""}<span class="agent-sub">${cacheOk?esc(t("directHint")):hint}</span>`;
    }
    return `<div class="agent-row" data-agent-row="${id}">
      <div class="agent-name"><span class="dot ${route?"ok":""}"></span><span>${esc(name)}</span></div>
      <div class="mode-pill" aria-label="Routing mode">
        <span class="${route&&!isGroup?"on":""}" data-mode="direct">${esc(t("modeDirect"))}</span>
        <span class="${isGroup?"on":""}" data-mode="group">${esc(t("modeGroup"))}</span>
      </div>
      <div class="agent-target">${targetHtml}</div>
    </div>`;
  }).join("");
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
      const scopeTags=s.all_clients?`<span class="tag">${t("extAllClients")}</span>`:(Array.isArray(s.clients)?s.clients:[]).map(str).filter(Boolean).map(c=>`<span class="tag ${extClient===c?"shield":""}">${esc(c)}</span>`).join("");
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
    extra.push(`<div class="ext-sub">${t("extPlugins")}</div><div class="ext-list">${plugins.map(p=>{
      const rt=obj(p.runtime);
      const isRun=rt.state==="running";
      const mb=isRun?Math.max(1,Math.round(num(rt.rss_bytes)/1048576)):0;
      const rtTag=isRun
        ?`<span class="tag ok" data-testid="plugin-runtime">● ${esc(t("pluginRunning"))} ${mb} MB</span>`
        :`<span class="tag" data-testid="plugin-runtime">○ ${esc(t("pluginIdle"))}</span>`;
      return `<div class="ext-item"><div class="prov-head"><span class="dot ${p.status==="enabled"?"ok":""}"></span><strong class="mono">${esc(str(p.name))}</strong><span class="tag ${p.status==="enabled"?"ok":""}">${t(p.status==="enabled"?"extEnabled":"extDisabled")}</span>${rtTag}${str(p.package)?`<span class="small muted mono">${esc(str(p.package))}${str(p.version)?"@"+esc(str(p.version)):""}</span>`:""}</div></div>`;
    }).join("")}</div>`);
  }
  if(routes.length){
    extra.push(`<div class="ext-sub">${t("extRoutes")}</div><div class="ext-list">${routes.map(r=>`<div class="ext-item"><div class="prov-head"><strong class="mono">${esc(str(r.model))}</strong><span class="small muted mono">${esc(str(r.gateway))}</span>${r.key_required?`<span class="tag">${t("extKeyReq")}</span>`:""}</div></div>`).join("")}</div>`);
  }
  $("plugin-list").innerHTML=extra.join("");
}
function renderStorage(value){
  const el=$("storage-health"),s=obj(value);
  if(!Object.keys(s).length){el.textContent="";el.classList.add("hidden");return}
  const warnings=[];
  if(s.unreadable===true)warnings.push(t("unreadable"));
  if(s.backup_degraded===true)warnings.push(t("backupDegraded"));
  if(s.backup_used===true)warnings.push(t("backupUsed"));
  if(s.rotation_pending===true)warnings.push(t("pending"));
  if(num(s.skipped_lines)>0)warnings.push(t("skippedRows")+" "+num(s.skipped_lines));
  el.classList.toggle("hidden",!warnings.length);
  const bytes=n=>n>=1048576?(n/1048576).toFixed(1)+" MiB":n>=1024?(n/1024).toFixed(1)+" KiB":n+" B";
  const metrics=s.unreadable===true?"":`<span>${t("activeFile")} · ${bytes(num(s.active_bytes))}</span><span>${t("archive")} · ${bytes(num(s.rollup_bytes))}</span><span>${num(s.rollup_days)} ${t("coldDays")}</span>`;
  const content=`<strong>${t("storage")}</strong><span class="pill ${warnings.length?"warn":""}">${warnings.join(" · ")||t("storageOk")}</span>${metrics}${warnings.length?"<code>magpie-rust quota --offline --json</code>":""}`;
  if(el.innerHTML!==content)el.innerHTML=content;
}
function renderFooter(st){
  const f=$("mem-footer");if(!f)return;
  const rss=fin(obj(st.process).rss_bytes);
  const ver=str(st.version);
  const parts=[];
  if(rss!=null&&rss>0)parts.push(`${t("memPrefix")} ${Math.max(1,Math.round(rss/1048576))} MB`);
  if(ver)parts.push(`v${ver}`);
  parts.push(t("footerUSP"));
  f.innerHTML=`<span class="mono">${esc(parts.join(" · "))}</span>`;
}
function mergeTasks(list){
  const map=new Map();
  for(const tk of arr(list)){
    const id=str(tk.id)||"";
    const rq=obj(tk.requests),ib=obj(tk.input_bytes),mt=obj(tk.model_tokens);
    const totTok=fin(tk.total_tokens)??(num(mt.input)+num(mt.output));
    const existing=map.get(id);
    if(!existing){
      map.set(id,{
        id,count:1,
        rqUsed:num(rq.used),rqLimit:fin(rq.limit),rqPct:fin(tk.requests_used_percent),
        ibUsed:num(ib.used),ibLimit:fin(ib.limit),ibPct:fin(tk.input_bytes_used_percent),
        totTok,costUsd:num(tk.cost_usd)
      });
    }else{
      existing.count+=1;
      existing.rqUsed+=num(rq.used);
      if(fin(rq.limit)!=null)existing.rqLimit=Math.max(existing.rqLimit??0,num(rq.limit));
      existing.rqPct=null;
      existing.ibUsed+=num(ib.used);
      if(fin(ib.limit)!=null)existing.ibLimit=Math.max(existing.ibLimit??0,num(ib.limit));
      existing.ibPct=null;
      existing.totTok+=totTok;
      existing.costUsd+=num(tk.cost_usd);
    }
  }
  return [...map.values()];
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
function renderClassifierFailures(el,failures){
  el.hidden=!(failures?.count>0);
  const last=failures?.last;
  el.textContent=el.hidden?"":`${t("classifierFailures")} · ${failures.count} · ${last?.reason||"—"} → ${last?.fallback||"—"}`;
}
function renderStatusPanels(){
  const st=obj(statusData);
  const probe=obj(st.upstream),line=$("probe-state");
  line.hidden=typeof probe.reachable!=="boolean";
  line.textContent=line.hidden?"":[
    t(probe.via_proxy?"proxyTcp":"upstreamTcp")+" · "+t(probe.reachable?"tcpUp":"tcpDown"),
    t("lastCheck")+" "+fmtTime(probe.checked_unix_ms)
  ].join(" · ");
  renderFlight(st);
  if(Array.isArray(st.in_flight_requests))syncLiveSnapshot(st.in_flight_requests);
  renderLivePulse();
  renderStepAndOnboarding(st);
  renderAgentRouting(st);
  renderStorage(st.ledger_storage);
  renderSafety(st);
  renderGate(st.gate);
  renderFooter(st);
  $("serving-pill").textContent=str(st.current_provider)?`${t("serving")}: ${str(st.current_provider)}`:"";
  if(!Object.keys(obj(quota.by_auth)).length&&obj(st.usage_ledger).by_auth){
    renderByAuth(obj(st.usage_ledger).by_auth);
  }
  if(!arr(quota.budgets).length&&arr(st.budgets).length){
    renderBudgets(st.budgets);
  }
  renderExtensions(st.extensions);
  const providers=arr(st.providers),groups=arr(st.groups),failovers=arr(st.failovers);
  const notice=$("classifier-failures");
  renderClassifierFailures(notice,st.classifier_failures);
  const hasPool=providers.length||groups.length||failovers.length||!notice.hidden;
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
    const pq=provSearch.trim().toLowerCase();
    const filteredProvs=providers.filter(p=>!pq||str(p.name).toLowerCase().includes(pq)||str(p.protocol).toLowerCase().includes(pq));
    const shownProvs=provExpanded?filteredProvs:filteredProvs.slice(0,10);
    const moreWrap=$("prov-more-wrap"),moreBtn=$("prov-more-btn");
    if(filteredProvs.length>10){
      moreWrap.classList.remove("hidden");
      moreBtn.textContent=provExpanded?t("collapse"):`${t("showAll")} (${filteredProvs.length})`;
    }else{moreWrap.classList.add("hidden");}
    $("providers").innerHTML=shownProvs.map(p=>{
      const u=obj(byProv[p.name]);
      const oa=oauthBadgeParts(p);
      const health=providerHealth(p,u,active);
      const cooling=p.enabled?active.filter(cd=>cd.provider===p.name):[];
      const blocked=providerBlocked(p.name);
      const cdUntil=cooling.length?Math.min(...cooling.map(cd=>num(cd.until_unix_ms))):0;
      const cdSec=cdUntil?Math.max(1,Math.ceil((cdUntil-now)/1000)):0;
      const keyMissing=p.auth==="api-key"&&!p.api_key_configured;
      const isServing=Boolean(p.enabled&&(hasCurrentProv?st.current_provider===p.name:fallbackName===p.name));
      const healthTag=oa?(oa.hState==="relogin_required"?`<span class="tag err">${esc(t("relogin"))}</span>`:oa.hState==="degraded"?`<span class="tag warn">${esc(oa.hLabel)}</span>`:""):"";
      const authTag=oa
        ?`<span class="tag ${oa.stCls}">${esc(oa.stLabel)}</span>${healthTag}`
        :p.auth==="passthrough"
          ?`<span class="tag">${esc(t("passthroughAuth"))}</span>`
          :keyMissing
            ?`<span class="tag err">${esc(t("keyMissing"))}</span>`
            :`<span class="tag ok">${esc(t("keyConfigured"))}</span>`;
      const totTok=tokOf(u);
      const meta=[];
      if(oa){
        if(oa.src)meta.push(`${t("src")}: ${oa.src}`);
        if(oa.expText)meta.push(oa.expText);
        if(oa.hState!=="relogin_required"&&oa.hState!=="degraded")meta.push(oa.hLabel);
      }
      if(totTok>0||num(u.requests)>0){
        meta.push(`${t("total")} ${fmtTok(totTok)} · ${cost(u)}`);
      }
      const cmdHtml=oa&&oa.cmdHint?`<code class="prov-cmd">${esc(oa.cmdHint)}</code>`:"";
      return `<div class="prov-item" data-provider="${esc(str(p.name))}"><div class="prov-head"><span class="dot ${health.dot}"></span><strong class="mono">${esc(str(p.name))}</strong><span class="small muted mono">${esc(str(p.protocol))}</span>${oa?`<span class="tag">${esc(t("subscription"))} · ${esc(oa.kind)}</span>`:""}${oa?.plan?`<span class="tag">${esc(oa.plan)}</span>`:""}${!p.enabled?`<span class="tag">${t("disabled")}</span>`:`${authTag}${cdUntil?`<span class="tag warn prov-cd" data-until="${cdUntil}">${t(blocked?"cooldown":"partialCooldown")} · <time>${fmtSec(cdSec)}</time></span>`:""}${isServing?`<span class="tag shield prov-serving">${t("serving")}</span>`:""}`}<span class="small muted mono push">${Math.round(num(u.requests))} req${num(u.status_429)||num(u.status_503)?` · <span class="tag ${num(u.status_429)>=3?"err":"warn"}">${Math.round(num(u.status_429))}×429 ${Math.round(num(u.status_503))}×503</span>`:""}</span></div>${(meta.length||cmdHtml)?`<div class="prov-meta mono">${meta.map(m=>`<span>${esc(m)}</span>`).join(" · ")}${cmdHtml}</div>`:""}</div>`;
    }).join("");
    $("groups").innerHTML=groups.map(g=>{
      const targets=arr(g.targets);
      const hasOAuth=targets.some(x=>pMap.get(x.provider)?.auth==="oauth");
      const hasApi=targets.some(x=>pMap.get(x.provider)?.auth==="api-key");
      const hybrid=hasOAuth&&hasApi;
      const chain=targets.map((x,i)=>{
        const pName=str(x.provider),prov=pMap.get(pName),u=obj(byProv[pName]);
        const h=providerHealth(prov,u,active);
        const isCur=Boolean(st.current_provider&&st.current_provider===pName&&!h.isErr&&!h.isWarn);
        const cls=isCur?"current":h.isErr?"is-err":h.isWarn?"is-warn":"";
        const isSub=prov?.auth==="oauth";
        return `${i>0?'<span class="muted">→</span>':""}<span class="node ${cls}"><span class="dot ${h.dot}"></span>${hybrid?`<span class="tag ${isSub?"ok":""}">${isSub?"SUB":prov?.auth==="api-key"?"API":"—"}</span>`:""}${esc(str(x.spec)||[pName,str(x.model)].filter(Boolean).join("/"))}</span>`;
      }).join("");
      return `<div class="group-item"><div class="prov-head"><strong class="mono">group/${esc(str(g.name))}</strong><span class="tag">${esc(str(g.strategy))}</span>${hybrid?`<span class="tag">${t("hybrid")}</span>`:""}</div><div class="chain">${chain}</div></div>`;
    }).join("");
    $("failovers").innerHTML=failovers.slice(-4).reverse().map(e=>{
      const from=str(e.provider_from)||str(e.from).replace(/^https?:\/\//,"")||"—";
      const to=str(e.provider_to)||str(e.to).replace(/^https?:\/\//,"")||"—";
      return `<li><span class="mono muted">${fmtTime(e.time_unix_ms)}</span><span class="tag warn">${esc(str(e.reason))}</span><span class="mono">${esc(from)} → ${esc(to)}${str(e.group)?` [group/${esc(str(e.group))}]`:""}</span></li>`;
    }).join("");
  }
  const mergedTasks=mergeTasks(st.tasks);
  $("tasks-card").classList.toggle("hidden",!mergedTasks.length);
  if(mergedTasks.length){
    $("tasks-sub").textContent=`${mergedTasks.length}`;
    $("tasks").innerHTML=mergedTasks.map(tk=>{
      const rp=pctOf(tk.rqPct,tk.rqUsed,tk.rqLimit),bp=pctOf(tk.ibPct,tk.ibUsed,tk.ibLimit);
      const tCls=x=>x==null?"":x>=100?"err":x>=80?"warn":"ok",rCls=tCls(rp),bCls=tCls(bp);
      return `<div class="task-item"><div class="task-head"><strong class="mono">${esc(str(tk.id))}</strong>${tk.count>1?`<span class="tag">×${tk.count}</span>`:""}<span class="mono small muted push">${tk.totTok>0?`${fmtTok(tk.totTok)} tok · ${fmtUsd(tk.costUsd)}`:""}</span></div>
        <div class="bar-row"><span class="small muted">${t("reqBudget")}</span><div class="meter"><span class="${rCls}" style="width:${pctW(rp)}%"></span></div><span class="mono small">${Math.round(tk.rqUsed)} ${t("of")} ${tk.rqLimit==null?"—":Math.round(tk.rqLimit)} · ${pctTxt(rp,0)} ${t("used")}</span></div>
        <div class="bar-row"><span class="small muted">${t("bytesBudget")}</span><div class="meter"><span class="${bCls}" style="width:${pctW(bp)}%"></span></div><span class="mono small">${fmtBytes(tk.ibUsed)} ${t("of")} ${tk.ibLimit==null?"—":fmtBytes(tk.ibLimit)}</span></div></div>`;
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
  if(Array.isArray(statusData.recent_requests)&&!traces.length){traces=arr(statusData.recent_requests);}
  renderCooldowns();
  renderStatusPanels();
  renderTraces();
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
  const r429=Math.round(num(tot.status_429)),r503=Math.round(num(tot.status_503));
  const count=(n,key)=>n+" "+(n===1&&lang==="en"?t(key).slice(0,-1):t(key));
  const rateAvailable=fin(b.samples)==null||num(b.samples)>=2||num(b.observed_seconds)>=60;
  const rateCost=b.unpriced_requests&&!num(b.usd_per_hour)?t("unpriced"):fmtUsd(b.usd_per_hour)+"/hr"+(b.unpriced_requests?" + "+t("unpriced"):"");
  const observation=fmtSec(fin(b.observed_seconds)??num(b.window_minutes)*60);
  $("alerts").innerHTML=arr(q.alerts).map(a=>`<div class="alert ${a.severity==="critical"?"critical":"warning"}"><span>${esc(str(a.message))}</span><span class="mono">${pctTxt(pctOf(a.used_percent))}</span></div>`).join("");
  $("kpis").innerHTML=[
    [t("spend")+" · "+(labels[win]?t(win):win),cost(tot),`${count(requests,"requests")} · ${count(attempts,"attempts")}`,false],
    [t("io"),`${fmtTok(tot.input_tokens)} / ${fmtTok(tot.output_tokens)}`,`${t("total")} ${fmtTok(totalTok)} · ${t("read")} ${fmtTok(tot.cache_read_tokens)} · ${t("write")} ${fmtTok(tot.cache_write_tokens)}`,false],
    [t("cache"),fmtUsd(c.saved_usd||tot.cache_saved_usd),`${t("hit")} ${pctTxt(pctOf(c.hit_rate_pct))}`,true],
    [t("burn"),r429||r503?`429 × ${r429}${r503?` · 503 × ${r503}`:""}`:(rateAvailable?rateCost:"0 × 429"),rateAvailable?`${rateCost} · ${num(b.tokens_per_minute).toFixed(0)} tok/min · ${t("observed")} ${observation}`:`${t("observed")} ${observation}`,false]
  ].map(([l,v,s,isOk])=>`<div class="kpi"><div class="label">${esc(l)}</div><div class="val ${isOk?"ok":""}">${esc(v)}</div><div class="sub">${esc(s)}</div></div>`).join("");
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
  $("windows-card").classList.toggle("hidden",!wRows.length);
  $("windows").innerHTML=wRows.length?wRows.join(""):'<p class="muted small">'+t("noLimits")+'</p>';
}
function connectSse(){
  const es=new EventSource("/api/events?stream=true&live=1&limit=50");
  es.addEventListener("start",ev=>{
    try{
      const row=JSON.parse(ev.data);
      upsertLive(row);
      $("flight-count").textContent=String(liveMap.size);
      renderLivePulse();
    }catch{}
  });
  es.addEventListener("progress",ev=>{
    try{
      const row=JSON.parse(ev.data);
      upsertLive(row);
      $("flight-count").textContent=String(liveMap.size);
      renderLivePulse();
    }catch{}
  });
  es.addEventListener("request",ev=>{
    try{
      const row=JSON.parse(ev.data);
      if(!row||typeof row!=="object"||Array.isArray(row))return;
      if(row.inflight_id!=null)liveMap.delete(Number(row.inflight_id));
      const idx=traces.findIndex(x=>x.seq===row.seq);
      if(idx>=0)traces[idx]=row;else{traces.push(row);if(traces.length>200)traces.shift();}
      $("flight-count").textContent=String(liveMap.size);
      renderLivePulse();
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
  syncButtons();
  refresh();
});
$("usage-dim-seg").addEventListener("click",e=>{
  const b=e.target.closest("button[data-dim]");if(!b)return;
  usageDim=b.dataset.dim;
  for(const x of $("usage-dim-seg").querySelectorAll("button"))x.classList.toggle("on",x===b);
  for(const p of document.querySelectorAll(".usage-pane"))p.classList.toggle("active",p.dataset.pane===usageDim);
  syncButtons();
});
$("empty-onboarding").addEventListener("click",e=>{
  const chip=e.target.closest("button[data-preset]");
  if(chip){selectedPreset=chip.dataset.preset;onboardAction="add";renderStepAndOnboarding(statusData);return;}
  if(e.target.closest("#onboard-add-btn")){onboardAction=onboardAction==="add"?null:"add";renderStepAndOnboarding(statusData);return;}
  if(e.target.closest("#onboard-import-btn")){
    onboardAction="import";
    renderStepAndOnboarding(statusData);
  }
});
$("prov-search").addEventListener("input",e=>{provSearch=e.target.value;renderStatusPanels();});
$("prov-more-btn").addEventListener("click",()=>{provExpanded=!provExpanded;renderStatusPanels();});
$("trace-search").addEventListener("input",e=>{traceSearch=e.target.value;renderTraces();});
$("trace-more-btn").addEventListener("click",()=>{traceExpanded=!traceExpanded;renderTraces();});
$("trace-body").addEventListener("click",e=>{
  const tr=e.target.closest("tr.trace-row[data-seq]");if(!tr)return;
  const seq=Number(tr.dataset.seq);
  expandedTraceSeq=expandedTraceSeq===seq?null:seq;
  renderTraces();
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
  syncButtons();
  renderTraces();
});
$("err-only").addEventListener("change",e=>{
  errOnly=e.target.checked;
  traceFilter=errOnly?"errors":"all";
  for(const x of $("trace-filter").querySelectorAll("button"))x.classList.toggle("on",x.dataset.filter===traceFilter);
  syncButtons();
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
setInterval(()=>{renderCooldowns();if(liveMap.size)renderLivePulse();},1000);
connectSse();
</script>
</body>
</html>
"##;

#[cfg(test)]
mod tests {
    use super::DASHBOARD_HTML;

    #[test]
    fn onboarding_matches_registry_presets() {
        let rows = DASHBOARD_HTML
            .split_once("const PRESETS=")
            .unwrap()
            .1
            .split_once(';')
            .unwrap()
            .0;
        let rows: Vec<[String; 6]> = serde_json::from_str(rows).unwrap();
        assert_eq!(rows.len(), 12);
        assert_eq!(rows.len(), crate::registry::PRESETS.len());
        for ([id, _, _, url, model, env], spec) in rows.iter().zip(crate::registry::PRESETS) {
            assert_eq!(id, spec.name);
            assert_eq!(url, spec.base_url);
            assert_eq!(model, spec.default_model);
            assert_eq!(env, spec.default_env.unwrap_or_default());
        }
    }

    #[test]
    fn classifier_failure_notice_is_conditional_and_text_only() {
        let renderer = DASHBOARD_HTML
            .split_once("function renderClassifierFailures")
            .unwrap()
            .1
            .split_once("function renderStatusPanels")
            .unwrap()
            .0;
        assert!(renderer.contains("el.textContent="));
        assert!(!renderer.contains("innerHTML"));
        let script = format!("function renderClassifierFailures{renderer}")
            + r#"
            const assert = require('node:assert/strict');
            const t = key => key;
            const el = {};
            const last = {reason:'http_503<img>',fallback:'relay/<script>'};
            renderClassifierFailures(el,{count:3,last});
            assert.equal(el.hidden,false);
            assert.equal(el.textContent,'classifierFailures · 3 · http_503<img> → relay/<script>');
            for (const value of [{count:0,last},undefined]) {
                renderClassifierFailures(el,value);
                assert.equal(el.hidden,true);
                assert.equal(el.textContent,'');
            }
        "#;
        match std::process::Command::new("node")
            .args(["-e", &script])
            .status()
        {
            Ok(status) => assert!(status.success()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => panic!("{e}"),
        }
    }

    #[test]
    fn dashboard_tokens_stay_in_sync_with_desktop_tokens_css() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("app/ui/src/tokens.css");
        if !path.is_file() {
            return;
        }
        let tokens = std::fs::read_to_string(path).unwrap();
        for required in [
            "#FFFFFF", "#F8FAFC", "#E5E7EB", "#0A0A0A", "#0B0B0E", "#121216", "#F5F6F8", "#10B981",
            "#34D399", "#D97706", "#B91C1C", "#59636E", "#9499A6",
        ] {
            assert!(
                tokens.contains(required),
                "tokens.css missing token {required}"
            );
            assert!(
                DASHBOARD_HTML.contains(required),
                "DASHBOARD_HTML missing token {required}"
            );
        }
        assert!(!DASHBOARD_HTML.contains("--blue"));
        assert!(!DASHBOARD_HTML.to_ascii_lowercase().contains("gradient("));
    }
}
