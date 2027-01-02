// Run with Playwright on NODE_PATH: node tests/dashboard_probe.cjs http://127.0.0.1:PORT after OUTPUT_DIR
const { chromium } = require('playwright');
const assert = require('node:assert/strict');
const [base, tag, output] = process.argv.slice(2);
assert.equal(new URL(base).hostname, '127.0.0.1');
const usage = {requests: 51, input_tokens: 179020, output_tokens: 37894, cost_usd: 8.42, status_429: 2};
const name = 'engineering-backup-very-long-provider-name-us-east';
const providers = [
  {name:'codex-team', enabled:true, protocol:'openai', auth:'oauth', oauth:{provider:'codex', plan:'Pro', status:'valid', has_refresh_token:true, expires_in_seconds:7200}},
  {name, enabled:true, protocol:'anthropic', auth:'api_key'},
];
async function audit(browser, width, height, colorScheme) {
  const page = await browser.newPage({viewport:{width,height}, colorScheme, locale:'en-US'});
  const errors = [];
  let failed = false;
  page.on('pageerror', e=>errors.push(e.message));
  page.on('console', m=>{if(m.type()==='error')errors.push(m.text())});
  await page.route('**/*', async route=>{
    const url = new URL(route.request().url());
    if(url.origin!==base)return route.abort();
    if(url.pathname==='/api/status'){
      const live = await (await route.fetch()).json();
      if (failed) live.upstream.reachable = false;
      return route.fulfill({json:{...live, providers, gate:'paused', current_provider:'codex-team',
        config:{...live.config,max_task_requests:80,max_identical_requests:4,duplicate_window_ms:60000},
        cooldowns:[{provider:name,key:name,reason:'http_429',remaining_seconds:75}]}});
    }
    if(url.pathname==='/api/quota')return route.fulfill({json:{totals:usage,by_provider:{'codex-team':usage},by_auth:{oauth:usage},upstream_quotas:[{provider:'codex-team',ok:true,used_percent:42,limit:100,used:42}]}});
    return route.continue();
  });
  await page.goto(base+'/dashboard',{waitUntil:'domcontentloaded'});
  await page.locator('.cooldown').waitFor();
  await page.locator('#kpis .val').first().waitFor();
  await page.keyboard.press('Tab');
  const metrics=await page.evaluate(()=>{
    const root=document.documentElement, focus=document.activeElement;
    const lum=rgb=>rgb.slice(0,3).reduce((s,c,i)=>{
      c/=255;
      return s+[.2126,.7152,.0722][i]*(c<=.04045?c/12.92:((c+.055)/1.055)**2.4);
    },0);
    const rgba=color=>color.match(/[\d.]+/g).map(Number);
    const over=(fg,bg)=>fg.slice(0,3).map((v,i)=>v*(fg[3]??1)+bg[i]*(1-(fg[3]??1)));
    const ratios=[],overflow=[];
    for(const e of document.body.querySelectorAll('*')){
      if(!e.getClientRects().length||!e.clientWidth)continue;
      if(e.scrollWidth>e.clientWidth+1 && getComputedStyle(e).overflowX==='visible')overflow.push(e.id||e.className||e.tagName);
      if(![...e.childNodes].some(n=>n.nodeType===3&&n.textContent.trim()))continue;
      const layers=[];
      for(let p=e;p;p=p.parentElement)layers.unshift(getComputedStyle(p));
      let bg=[255,255,255];
      for(const l of layers)bg=over(rgba(l.backgroundColor),bg);
      const fg=rgba(getComputedStyle(e).color);
      fg[3]=(fg[3]??1)*Number(getComputedStyle(e).opacity);
      const a=lum(over(fg,bg)),b=lum(bg);
      ratios.push([(Math.max(a,b)+.05)/(Math.min(a,b)+.05),e.id||e.className||e.tagName]);
    }
    ratios.sort((a,b)=>a[0]-b[0]);
    return {width:root.clientWidth,scroll:root.scrollWidth,bg:getComputedStyle(document.body).backgroundColor,
      focus:focus.matches(':focus-visible')&&getComputedStyle(focus).outlineStyle!=='none',
      min:ratios[0],low:ratios.filter(([r])=>r<4.5),overflow,probe:document.querySelector('#probe-state')?.textContent};
  });
  console.log(JSON.stringify({colorScheme,...metrics,errors}));
  if(output)await page.screenshot({path:output+'/'+tag+'-'+width+'-'+colorScheme+'.png',fullPage:true});
  if(tag!=='before-ui'){
    assert.equal(metrics.scroll,metrics.width);
    assert.equal(metrics.bg,colorScheme==='light'?'rgb(255, 255, 255)':'rgb(11, 11, 14)');
    assert.ok(metrics.focus);
    assert.deepEqual(metrics.low,[]);
    assert.match(metrics.probe,/Proxy TCP.*[0-9]{2}:[0-9]{2}/);
    assert.deepEqual(metrics.overflow,[]);
    failed = true;
    await page.locator('#refresh-btn').click();
    await page.locator('#probe-state').filter({hasText:'unreachable'}).waitFor();
    await page.locator('#theme').focus();
    await page.keyboard.press('Enter');
    assert.notEqual(await page.evaluate(()=>getComputedStyle(document.body).backgroundColor),metrics.bg);
    assert.deepEqual(errors,[]);
  }
  await page.close();
}
(async()=>{
  const browser=await chromium.launch();
  try{
    for(const [w,h] of [[1440,900],[1024,768],[390,844],[320,568]])
      for(const theme of ['light','dark'])await audit(browser,w,h,theme);
  }finally{await browser.close()}
})().catch(e=>{console.error(e);process.exitCode=1});
