// Node.js 20+ and a release build are required. The optional argument selects
// the release binary. The mock and gateway bind OS-assigned loopback ports.
import assert from 'node:assert/strict';
import { execFile, execFileSync, spawn } from 'node:child_process';
import { mkdtemp, rm, stat } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { resolve, join, relative, isAbsolute } from 'node:path';
import { createInterface } from 'node:readline';
import { once } from 'node:events';
import { promisify } from 'node:util';
import { setTimeout as delay } from 'node:timers/promises';

const exec = promisify(execFile);
const bin = resolve(process.argv[2] ?? 'target/release/magpie-rust');
const home = await mkdtemp(join(tmpdir(), 'magpie-run14-'));
const env = Object.fromEntries(Object.entries(process.env)
  .filter(([name]) => !name.startsWith('MAGPIE_RUST_') && !/proxy/i.test(name)));
Object.assign(env, { HOME: home, USERPROFILE: home, MAGPIE_RUST_NO_UPDATE_CHECK: '1',
  MAGPIE_RUST_LISTEN: '127.0.0.1:0' });
const isolate = ['-u', 'CODEX_HOME', '-u', 'CLAUDE_CONFIG_DIR', '-u', 'XDG_CONFIG_HOME',
  '-u', 'OPENCODE_CONFIG', '-u', 'GEMINI_CLI_HOME', 'HOME=' + home, bin, '--home', home];
const run = (...args) => execFileSync('env', [...isolate, ...args], {env, encoding: 'utf8'});
const event = (type, fields) => 'event: ' + type + '\ndata: ' + JSON.stringify({type, ...fields}) + '\n\n';
const data = (body) => 'data: ' + JSON.stringify(body) + '\n\n';
const input = 120, output = 40, fragmentCount = 50;
const tokens = Array.from({length: fragmentCount}, (_, index) => 'payload-token-' + index + ' ');
const text = tokens.join('');
const usage = {input_tokens: input, output_tokens: output, total_tokens: input + output};
const chatUsage = {prompt_tokens: input, completion_tokens: output, total_tokens: input + output};
const chat = (delta, finish_reason = null) => data({id:'chat', object:'chat.completion.chunk',
  created:1, model:'gpt-4o', choices:[{index:0, delta, finish_reason}]});
const message = {id:'msg', type:'message', role:'assistant', content:[],
  model:'claude-sonnet-4-20250514', usage:{input_tokens:input, output_tokens:0}};
const response = {id:'resp', object:'response', status:'in_progress', model:'gpt-4o', output:[]};
const item = {id:'msg', type:'message', role:'assistant', status:'in_progress', content:[]};
const part = {type:'output_text', text, annotations:[]};
const doneItem = {...item, status:'completed', content:[part]};
let sequence = 0;
const responses = (type, fields) => event(type, {sequence_number:sequence++, ...fields});
const streams = {
  '/v1/chat/completions': [chat({role:'assistant'}), ...tokens.map(content => chat({content})),
    chat({}, 'stop'), data({id:'chat', object:'chat.completion.chunk', choices:[], usage:chatUsage}),
    'data: [DONE]\n\n'],
  '/v1/messages': [event('message_start', {message}),
    event('content_block_start', {index:0, content_block:{type:'text', text:''}}),
    ...tokens.map(text => event('content_block_delta', {index:0, delta:{type:'text_delta', text}})),
    event('content_block_stop', {index:0}), event('message_delta', {
      delta:{stop_reason:'end_turn'}, usage:{output_tokens:output}}), event('message_stop', {})],
  '/v1/responses': [responses('response.created', {response}),
    responses('response.output_item.added', {output_index:0, item}),
    responses('response.content_part.added', {output_index:0, item_id:'msg', content_index:0,
      part:{...part, text:''}}),
    ...tokens.map(delta => responses('response.output_text.delta',
      {output_index:0, item_id:'msg', content_index:0, delta})),
    responses('response.output_text.done', {output_index:0, item_id:'msg', content_index:0, text}),
    responses('response.content_part.done', {output_index:0, item_id:'msg', content_index:0, part}),
    responses('response.output_item.done', {output_index:0, item:doneItem}),
    responses('response.completed', {response:{...response, status:'completed', output:[doneItem], usage}})],
};
const injected = {429:0, 503:0};
const server = createServer(async (req, res) => {
  try {
    const body = [];
    for await (const chunk of req) body.push(chunk);
    if (req.method !== 'POST') { res.end('{}'); return; }
    const request = JSON.parse(Buffer.concat(body));
    const key = req.headers.authorization;
    const fault = key === 'Bearer bench-429' ? 429 : key === 'Bearer bench-503' ? 503 : 0;
    if (fault) {
      injected[fault]++;
      res.writeHead(fault, {'content-type':'application/json'});
      res.end(JSON.stringify({error:{message:'injected ' + fault}}));
    } else if (request.stream) {
      res.writeHead(200, {'content-type':'text/event-stream'});
      const frames = streams[req.url];
      for (const frame of frames) res.write(frame);
      res.end();
    } else {
      res.writeHead(200, {'content-type':'application/json'});
      res.end(JSON.stringify({id:'chat', object:'chat.completion', model:'gpt-4o',
        choices:[{index:0, message:{role:'assistant', content:text}, finish_reason:'stop'}],
        usage:chatUsage}));
    }
  } catch {
    res.writeHead(500).end();
  }
});
const percentile = (sorted, p) => sorted[Math.round((sorted.length - 1) * p)];
const summarize = samples => {
  const sorted = samples.toSorted((a,b) => a-b);
  return [0.50, 0.95, 0.99].map(p => +percentile(sorted, p).toFixed(2));
};
const median = values => {
  const sorted = values.toSorted((a,b) => a-b);
  return +((sorted[4] + sorted[5]) / 2).toFixed(2);
};
const children = new Set();
let upstream;
async function start() {
  const began = performance.now();
  const child = spawn('env', [...isolate, 'serve', '--listen', '127.0.0.1:0', '--upstream',
    upstream, '--openai-api-key', 'bench-local', '--anthropic-api-key', 'bench-local',
    '--duplicate-window-ms', '0', '--failover-on-5xx'],
    {env, stdio:['ignore','ignore','pipe']});
  children.add(child);
  const closed = once(child, 'close');
  closed.then(() => children.delete(child));
  const lines = createInterface({input:child.stderr});
  let addr;
  const ready = new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('gateway readiness timeout')), 10_000);
    const diagnostics = [];
    closed.then(() => { clearTimeout(timer); reject(new Error(diagnostics.join('\n'))); });
    lines.on('line', line => {
      if (addr) return;
      diagnostics.push(line);
      try {
        const parsed = JSON.parse(line);
        if (parsed.event === 'listening') {
          addr = parsed.address;
          clearTimeout(timer);
          resolve(performance.now() - began);
        }
      } catch {}
    });
  });
  const readyMs = await ready;
  return {child, url:'http://' + addr, readyMs, stop:async () => {
    child.kill('SIGTERM');
    const force = setTimeout(() => child.kill('SIGKILL'), 5_000);
    try { await closed; } finally { clearTimeout(force); }
  }};
}

async function scenario(concurrency, count) {
  const gw = await start();
  try {
    const hitsBefore = {...injected};
    let peak = 0;
    async function rss() {
      const {stdout} = await exec('ps', ['-o','rss=', '-p', String(gw.child.pid)]);
      peak = Math.max(peak, Number(stdout.trim()));
    }
    await rss();
    const sampler = setInterval(() => { rss().catch(() => {}); }, 20);
    let statusPolls = 0;
    let polling = false;
    const poller = setInterval(async () => {
      if (polling) return;
      polling = true;
      try {
        const status = await fetch(gw.url + '/api/status', {signal:AbortSignal.timeout(1000)});
        await status.json();
        if (status.ok) statusPolls++;
      } catch {} finally { polling = false; }
    }, 10);
    const assertLedger = async (count, faults) => {
      const failedAttempts = faults[429] + faults[503];
      const deadline = performance.now() + 5_000;
      let ledger, recent;
      do {
        const status = await (await fetch(gw.url + '/api/status?flush=true',
          {signal:AbortSignal.timeout(5_000)})).json();
        ledger = status.usage_ledger;
        recent = status.recent_requests;
        if (ledger.totals.requests === count + failedAttempts &&
            ledger.totals.input_tokens === count * input &&
            recent.every(row => row.input_tokens === input)) break;
        await delay(10);
      } while (performance.now() < deadline);
      assert.equal(ledger.totals.requests, count + failedAttempts);
      assert.equal(ledger.totals.errors, failedAttempts);
      assert.equal(ledger.totals.status_429, faults[429]);
      assert.equal(ledger.totals.success, count);
      assert.equal(ledger.totals.input_tokens, count * input);
      assert.equal(ledger.totals.output_tokens, count * output);
      assert.equal(ledger.disk_synced, true);
      assert.equal(ledger.dropped_events, 0);
      assert.equal(recent.length, Math.min(200, count));
      assert.equal(new Set(recent.map(row => row.seq)).size, recent.length);
      assert(recent.every(row => row.status === 200 && row.input_tokens === input &&
        row.output_tokens === output && !row.flags?.includes('incomplete_stream')));
      return {requests:ledger.totals.requests, success:ledger.totals.success, errors:ledger.totals.errors, input_tokens:ledger.totals.input_tokens,
        output_tokens:ledger.totals.output_tokens, recent_requests:recent.length, dropped:0};
    };
    async function request(index, warming = false) {
      const variant = warming ? 0 : index % 6;
      const path = variant === 1 ? '/v1/messages' : variant === 2 ? '/v1/responses' :
        '/v1/chat/completions';
      const model = variant === 1 ? 'claude-sonnet-4-20250514' :
        variant >= 4 ? 'group/fault-' + (variant === 4 ? 429 : 503) : 'gpt-4o';
      const stream = variant !== 3;
      const prompt = 'mixed benchmark request ' + index;
      const fields = variant === 2 ? {input:prompt} :
        {messages:[{role:'user', content:prompt}], max_tokens:128};
      const began = performance.now();
      const res = await fetch(gw.url + path, {method:'POST',
        headers:{'content-type':'application/json', 'idempotency-key':'bench-' + warming + '-' + index},
        body: JSON.stringify({model, stream, ...fields}), signal:AbortSignal.timeout(20_000)});
      assert.equal(res.status, 200, await (res.status === 200 ? '' : res.text()));
      if (variant >= 4) assert.equal(res.headers.get('x-magpie-provider'), 'backup');
      const decoder = new TextDecoder();
      let full = '', ttft;
      for await (const chunk of res.body) {
        full += decoder.decode(chunk, {stream:true});
        if (stream && ttft === undefined && full.includes(tokens[0])) ttft = performance.now() - began;
      }
      const total = performance.now() - began;
      if (stream) {
        assert(ttft !== undefined, 'missing first token');
        assert.equal(full, streams[path].join(''), 'SSE payload changed for ' + path);
      } else {
        assert.equal(JSON.parse(full).choices[0].message.content, text);
      }
      return {total, ttft};
    }
    let results;
    let elapsed;
    try {
      for (let i = 0; i < 16; i++) await request(i, true);
      const began = performance.now();
      results = await Promise.allSettled(Array.from({length:concurrency}, (_, lane) =>
        (async () => {
          const samples = [];
          for (let i = lane; i < count; i += concurrency) {
            try { samples.push(await request(i)); } catch (error) { samples.push({error}); }
          }
          return samples;
        })()));
      elapsed = performance.now() - began;
      await rss();
    } finally { clearInterval(sampler); clearInterval(poller); }
    const samples = results.flatMap(result => {
      if (result.status === 'rejected') throw result.reason;
      return result.value;
    });
    const successful = samples.filter(sample => !sample.error);
    const errors = samples.filter(sample => sample.error);
    if (errors.length) console.error({concurrency, errors:errors.length, first:String(errors[0].error).slice(0,1000)});
    assert.equal(errors.length, 0);
    const faults = Object.fromEntries(Object.entries(injected).map(([code, n]) => [code, n - hitsBefore[code]]));
    assert(faults[429] && faults[503], 'missing injected HTTP failure');
    const ledger = await assertLedger(count + 16, faults);
    return {concurrency, success:successful.length, errors:errors.length, faults,
      ttft_ms:summarize(successful.flatMap(sample => sample.ttft === undefined ? [] : [sample.ttft])),
      total_ms:summarize(successful.map(sample => sample.total)),
      requests_per_second:+(1000 * samples.length / elapsed).toFixed(1), peak_rss_kib:peak, status_polls:statusPolls, ledger};
  } finally { await gw.stop(); }
}

try {
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  upstream = 'http://127.0.0.1:' + server.address().port;
  const doctor = JSON.parse(run('doctor', '--clients-only', '--offline', '--json'));
  assert(Object.keys(doctor.client_paths).length >= 4);
  for (const path of Object.values(doctor.client_paths)) {
    const local = relative(home, path);
    assert(local && !local.startsWith('..') && !isAbsolute(local), 'client path escaped isolated HOME');
  }
  console.log('doctor verified isolated client paths:', Object.keys(doctor.client_paths).join(', '));
  const version = [];
  for (let i = 0; i < 10; i++) {
    const began = performance.now();
    run('--version');
    version.push(performance.now() - began);
  }
  const startup = [];
  for (let i = 0; i < 10; i++) {
    const gw = await start();
    startup.push(gw.readyMs);
    await gw.stop();
  }
  for (const provider of ['fault-429','fault-503','backup']) {
    run('provider','add',provider,'--protocol','openai','--base-url',upstream,
      '--api-key','bench-' + provider.replace('fault-', ''));
  }
  for (const code of [429,503]) {
    run('group','add','fault-' + code,'models=fault-' + code + '/gpt-4o,backup/gpt-4o','routing=failover');
  }
  console.log(JSON.stringify({binary_bytes:(await stat(bin)).size,
    version_median_ms:median(version), ready_median_ms:median(startup)}));
  // Clear the warmed accounting between independently started scenarios.
  for (const [concurrency, count] of [[50,1500], [100,2400]]) {
    for (const name of ['usage.jsonl','usage-state.json']) {
      await rm(join(home, '.config','magpie-rust',name), {force:true});
    }
    console.log(JSON.stringify(await scenario(concurrency, count)));
  }
} finally {
  for (const child of children) child.kill('SIGKILL');
  await Promise.all([...children].map(child => once(child,'close')));
  server.closeAllConnections();
  await new Promise(resolve => server.close(resolve));
  await rm(home, {recursive:true, force:true});
}
