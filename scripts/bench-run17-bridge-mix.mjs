// Offline mixed-protocol gateway benchmark with bridge translation, failover,
// multi-byte UTF-8 split across TCP writes, and on-disk ledger reconciliation.
//
//   node scripts/bench-run17-bridge-mix.mjs [binary] [--concurrency 64,100] [--requests 3000]
//     [--rounds 1] [--poll-ms 10] [--status-rows 100000]
//
// --poll-ms 0 turns off /api/status polling during load. --status-rows N times
// /api/status against a ledger preloaded with N rows spread over 30 days
// (0 skips that phase).
//
// Node.js 20+ and a release build are required. Everything binds OS-assigned
// loopback ports inside a fresh temporary HOME, which is removed on exit.
import assert from 'node:assert/strict';
import { execFile, execFileSync, spawn } from 'node:child_process';
import { mkdtemp, readFile, rm, stat, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { isAbsolute, join, relative, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { once } from 'node:events';
import { promisify } from 'node:util';
import { setTimeout as delay } from 'node:timers/promises';

const args = process.argv.slice(2);
const flag = (name, fallback) => {
  const i = args.indexOf(name);
  return i < 0 ? fallback : args.splice(i, 2)[1];
};
const concurrencies = flag('--concurrency', '64,100').split(',').map(Number);
const requestCount = Number(flag('--requests', '3000'));
const rounds = Number(flag('--rounds', '1'));
const pollMs = Number(flag('--poll-ms', '10'));
const statusRows = Number(flag('--status-rows', '100000'));
const bin = resolve(args[0] ?? 'target/release/magpie-rust');
const exec = promisify(execFile);
const home = await mkdtemp(join(tmpdir(), 'magpie-run17-'));
const env = Object.fromEntries(Object.entries(process.env)
  .filter(([name]) => !name.startsWith('MAGPIE_RUST_') && !/proxy/i.test(name)));
Object.assign(env, {HOME: home, USERPROFILE: home, MAGPIE_RUST_NO_UPDATE_CHECK: '1',
  MAGPIE_RUST_LISTEN: '127.0.0.1:0',
  // Keep every row in usage.jsonl so reconciliation can count lines exactly.
  MAGPIE_LEDGER_MAX_BYTES: String(256 << 20)});
const isolate = ['-u', 'CODEX_HOME', '-u', 'CLAUDE_CONFIG_DIR', '-u', 'XDG_CONFIG_HOME',
  '-u', 'OPENCODE_CONFIG', '-u', 'GEMINI_CLI_HOME', 'HOME=' + home, bin, '--home', home];
const run = (...argv) => execFileSync('env', [...isolate, ...argv], {env, encoding: 'utf8'});

// ---------- Mock upstream ----------
const input = 120, output = 40, fragmentCount = 48;
// Multi-byte content (CJK, accented Latin, 4-byte emoji) so byte-sized TCP
// writes regularly split a UTF-8 code point between two reads.
const tokens = Array.from({length: fragmentCount}, (_, i) => 'tok-' + i + ' 数据é🚀 ');
const text = tokens.join('');
const usage = {input_tokens: input, output_tokens: output, total_tokens: input + output};
const chatUsage = {prompt_tokens: input, completion_tokens: output, total_tokens: input + output};
const event = (type, fields) => 'event: ' + type + '\ndata: ' + JSON.stringify({type, ...fields}) + '\n\n';
const data = body => 'data: ' + JSON.stringify(body) + '\n\n';
const chat = (delta, finish_reason = null) => data({id: 'chat', object: 'chat.completion.chunk',
  created: 1, model: 'gpt-4o', choices: [{index: 0, delta, finish_reason}]});
const message = {id: 'msg', type: 'message', role: 'assistant', content: [],
  model: 'claude-sonnet-4-20250514', usage: {input_tokens: input, output_tokens: 0}};
const response = {id: 'resp', object: 'response', status: 'in_progress', model: 'gpt-4o', output: []};
const item = {id: 'msg', type: 'message', role: 'assistant', status: 'in_progress', content: []};
const part = {type: 'output_text', text, annotations: []};
const doneItem = {...item, status: 'completed', content: [part]};
let sequence = 0;
const responses = (type, fields) => event(type, {sequence_number: sequence++, ...fields});
const upstreamStreams = {
  '/v1/chat/completions': [chat({role: 'assistant', content: ''}), ...tokens.map(content => chat({content})),
    chat({}, 'stop'), data({id: 'chat', object: 'chat.completion.chunk', created: 1, model: 'gpt-4o',
      choices: [], usage: chatUsage}), 'data: [DONE]\n\n'].join(''),
  '/v1/messages': [event('message_start', {message}),
    event('content_block_start', {index: 0, content_block: {type: 'text', text: ''}}),
    ...tokens.map(t => event('content_block_delta', {index: 0, delta: {type: 'text_delta', text: t}})),
    event('content_block_stop', {index: 0}), event('message_delta', {
      delta: {stop_reason: 'end_turn', stop_sequence: null}, usage: {output_tokens: output}}),
    event('message_stop', {})].join(''),
  '/v1/responses': [responses('response.created', {response}),
    responses('response.output_item.added', {output_index: 0, item}),
    responses('response.content_part.added', {output_index: 0, item_id: 'msg', content_index: 0,
      part: {...part, text: ''}}),
    ...tokens.map(delta => responses('response.output_text.delta',
      {output_index: 0, item_id: 'msg', content_index: 0, delta})),
    responses('response.output_text.done', {output_index: 0, item_id: 'msg', content_index: 0, text}),
    responses('response.content_part.done', {output_index: 0, item_id: 'msg', content_index: 0, part}),
    responses('response.output_item.done', {output_index: 0, item: doneItem}),
    responses('response.completed', {response: {...response, status: 'completed', output: [doneItem], usage}})].join(''),
};
const upstreamBytes = Object.fromEntries(Object.entries(upstreamStreams)
  .map(([path, body]) => [path, Buffer.from(body)]));
// Odd write sizes cut through JSON tokens, CRLF pairs and UTF-8 sequences.
const writeSizes = [997, 61, 1499, 7, 613];
const injected = {429: 0, 503: 0};
const hits = {};
const server = createServer(async (req, res) => {
  try {
    const body = [];
    for await (const chunk of req) body.push(chunk);
    if (req.method !== 'POST') { res.end('{}'); return; }
    const request = JSON.parse(Buffer.concat(body));
    hits[req.url] = (hits[req.url] ?? 0) + 1;
    const key = req.headers.authorization;
    const fault = key === 'Bearer bench-429' ? 429 : key === 'Bearer bench-503' ? 503 : 0;
    if (fault) {
      injected[fault]++;
      res.writeHead(fault, {'content-type': 'application/json'});
      res.end(JSON.stringify({error: {message: 'injected ' + fault}}));
      return;
    }
    if (!request.stream) {
      res.writeHead(200, {'content-type': 'application/json'});
      res.end(JSON.stringify({id: 'chat', object: 'chat.completion', model: 'gpt-4o',
        choices: [{index: 0, message: {role: 'assistant', content: text}, finish_reason: 'stop'}],
        usage: chatUsage}));
      return;
    }
    const bytes = upstreamBytes[req.url];
    res.writeHead(200, {'content-type': 'text/event-stream'});
    for (let off = 0, i = 0; off < bytes.length; i++) {
      const end = Math.min(bytes.length, off + writeSizes[i % writeSizes.length]);
      res.write(bytes.subarray(off, end));
      off = end;
    }
    res.end();
  } catch {
    res.writeHead(500).end();
  }
});

// ---------- Traffic mix ----------
// Each variant names the client route, the expected upstream path and how the
// client-side stream is validated. Index % variants.length picks the variant.
const variants = [
  {name: 'chat_direct', path: '/v1/chat/completions', model: 'gpt-4o', upstream: '/v1/chat/completions'},
  {name: 'messages_direct', path: '/v1/messages', model: 'claude-sonnet-4-20250514', upstream: '/v1/messages'},
  {name: 'responses_direct', path: '/v1/responses', model: 'gpt-4o', upstream: '/v1/responses'},
  {name: 'messages_from_chat', path: '/bridge/v1/messages', model: 'gpt-4o', upstream: '/v1/chat/completions'},
  {name: 'chat_from_messages', path: '/bridge/v1/chat/completions', model: 'claude-sonnet-4-20250514', upstream: '/v1/messages'},
  {name: 'responses_from_messages', path: '/bridge/v1/responses', model: 'claude-sonnet-4-20250514', upstream: '/v1/messages'},
  {name: 'messages_from_responses', path: '/v1/messages', model: 'resp/gpt-4o', upstream: '/v1/responses'},
  {name: 'failover_429', path: '/v1/chat/completions', model: 'group/fault-429', upstream: '/v1/chat/completions', fault: 429},
  {name: 'failover_503', path: '/v1/chat/completions', model: 'group/fault-503', upstream: '/v1/chat/completions', fault: 503},
];
// Extracts the visible text from a client SSE body, whatever the client protocol.
function streamedText(path, body) {
  let out = '';
  let events = 0;
  for (const block of body.split('\n\n')) {
    const line = block.split('\n').find(l => l.startsWith('data: '));
    if (!line) continue;
    events++;
    const raw = line.slice(6);
    if (raw === '[DONE]') continue;
    const v = JSON.parse(raw);
    if (path.endsWith('/chat/completions')) out += v.choices?.[0]?.delta?.content ?? '';
    else if (path.endsWith('/messages')) out += v.type === 'content_block_delta' ? v.delta.text ?? '' : '';
    else if (v.type === 'response.output_text.delta') out += v.delta;
  }
  return {out, events};
}

// ---------- Gateway lifecycle ----------
const percentile = (sorted, p) => sorted[Math.round((sorted.length - 1) * p)];
const summarize = samples => {
  if (!samples.length) return null;
  const sorted = samples.toSorted((a, b) => a - b);
  return [0.50, 0.95, 0.99].map(p => +percentile(sorted, p).toFixed(2));
};
const median = values => {
  const sorted = values.toSorted((a, b) => a - b);
  const mid = sorted.length >> 1;
  return +(sorted.length % 2 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2).toFixed(2);
};
const children = new Set();
let upstream;
async function start() {
  const began = performance.now();
  const child = spawn('env', [...isolate, 'serve', '--listen', '127.0.0.1:0', '--upstream',
    upstream, '--openai-api-key', 'bench-local', '--anthropic-api-key', 'bench-local',
    '--duplicate-window-ms', '0', '--failover-on-5xx'], {env, stdio: ['ignore', 'ignore', 'pipe']});
  children.add(child);
  const closed = once(child, 'close');
  closed.then(() => children.delete(child));
  const lines = createInterface({input: child.stderr});
  let addr;
  const readyMs = await new Promise((resolve, reject) => {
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
  // Ready means /healthz answers, not only that the listener is bound.
  const health = await fetch('http://' + addr + '/healthz');
  assert.equal(health.status, 200);
  await health.arrayBuffer();
  const healthMs = performance.now() - began;
  return {child, url: 'http://' + addr, readyMs, healthMs, stop: async () => {
    child.kill('SIGTERM');
    const force = setTimeout(() => child.kill('SIGKILL'), 5_000);
    try { await closed; } finally { clearTimeout(force); }
  }};
}

// Times /api/status against a ledger already holding `rows` events, so the
// cost of window aggregation is measured without any proxy traffic.
async function statusScan(rows) {
  const dir = join(home, '.config', 'magpie-rust');
  await rm(join(dir, 'usage-state.json'), {force: true});
  const now = Date.now();
  const lines = [];
  for (let i = 0; i < rows; i++) {
    lines.push(JSON.stringify({time_unix_ms: now - Math.floor(i * 30 * 86_400_000 / rows),
      provider: ['alpha', 'beta', 'gamma'][i % 3], agent: 'claude', client: ['Claude Code', 'Codex'][i % 2],
      model: 'model-' + (i % 4), route: '/v1/messages', status: i % 10 ? 200 : 429, failed: false,
      failover: false, input_bytes: 100, output_bytes: 900, input_tokens: 120, output_tokens: 40,
      cache_read_tokens: 0, cache_write_tokens: 0, estimated_input_tokens: 0, estimated_output_tokens: 0,
      estimated: false, cost_usd: 0.0007, cache_saved_usd: 0, priced: true}));
  }
  lines.reverse();
  await writeFile(join(dir, 'usage.jsonl'), lines.join('\n') + '\n');
  const gw = await start();
  try {
    const one = async () => {
      const began = performance.now();
      const res = await fetch(gw.url + '/api/status');
      const body = await res.json();
      assert.equal(res.status, 200);
      return {ms: performance.now() - began, body};
    };
    const first = await one();
    assert.equal(first.body.usage_ledger.totals.requests, rows);
    assert.equal(first.body.usage_windows['30d'].requests, rows);
    const samples = [];
    for (let i = 0; i < 200; i++) samples.push((await one()).ms);
    return {status_rows: rows, first_status_ms: +first.ms.toFixed(2), status_ms: summarize(samples)};
  } finally {
    await gw.stop();
    await rm(join(dir, 'usage.jsonl'), {force: true});
    await rm(join(dir, 'usage-state.json'), {force: true});
  }
}

async function scenario(concurrency, count) {
  for (const name of ['usage.jsonl', 'usage-state.json']) {
    await rm(join(home, '.config', 'magpie-rust', name), {force: true});
  }
  const gw = await start();
  try {
    const before = {...injected};
    let peak = 0;
    const rss = async () => {
      const {stdout} = await exec('ps', ['-o', 'rss=', '-p', String(gw.child.pid)]);
      peak = Math.max(peak, Number(stdout.trim()));
    };
    await rss();
    const sampler = setInterval(() => { rss().catch(() => {}); }, 20);
    // Dashboard-style polling runs alongside the load; its latency is reported.
    let statusPolls = 0, polling = false;
    const statusMs = [];
    const poller = pollMs > 0 && setInterval(async () => {
      if (polling) return;
      polling = true;
      try {
        const began = performance.now();
        const status = await fetch(gw.url + '/api/status', {signal: AbortSignal.timeout(1000)});
        await status.json();
        if (status.ok) { statusPolls++; statusMs.push(performance.now() - began); }
      } catch {} finally { polling = false; }
    }, pollMs || 1);
    // CPU seconds used by the gateway, less sensitive to other machine load than wall time.
    const cpuSeconds = async () => {
      const {stdout} = await exec('ps', ['-o', 'time=', '-p', String(gw.child.pid)]);
      return stdout.trim().split(':').reduce((acc, part) => acc * 60 + Number(part), 0);
    };
    const perVariant = Object.fromEntries(variants.map(v => [v.name, 0]));
    async function request(index, warm = false) {
      const v = variants[warm ? index % 7 : index % variants.length];
      const prompt = 'run17 mixed request ' + index;
      const fields = v.path.endsWith('/responses') ? {input: prompt} :
        {messages: [{role: 'user', content: prompt}], max_tokens: 128};
      const began = performance.now();
      const res = await fetch(gw.url + v.path, {method: 'POST',
        headers: {'content-type': 'application/json', 'idempotency-key': 'r17-' + warm + '-' + index},
        body: JSON.stringify({model: v.model, stream: true, ...fields}), signal: AbortSignal.timeout(20_000)});
      assert.equal(res.status, 200, await (res.status === 200 ? '' : res.text()));
      if (v.fault) assert.equal(res.headers.get('x-magpie-provider'), 'backup');
      const decoder = new TextDecoder('utf-8', {fatal: true});
      let full = '', ttft;
      for await (const chunk of res.body) {
        full += decoder.decode(chunk, {stream: true});
        if (ttft === undefined && full.includes(tokens[0])) ttft = performance.now() - began;
      }
      full += decoder.decode();
      const total = performance.now() - began;
      assert(ttft !== undefined, 'missing first token on ' + v.name);
      if (v.path === v.upstream && !v.model.includes('/')) {
        assert.equal(full, upstreamStreams[v.path], 'direct SSE payload changed for ' + v.name);
      }
      const {out, events} = streamedText(v.path, full);
      assert.equal(out, text, 'translated text changed for ' + v.name);
      if (!warm) perVariant[v.name]++;
      return {total, ttft, events};
    }
    let results, elapsed, cpuBefore, cpuUsed;
    try {
      for (let i = 0; i < 14; i++) await request(i, true);
      cpuBefore = await cpuSeconds();
      const began = performance.now();
      results = await Promise.allSettled(Array.from({length: concurrency}, (_, lane) => (async () => {
        const samples = [];
        for (let i = lane; i < count; i += concurrency) {
          try { samples.push(await request(i)); } catch (error) { samples.push({error}); }
        }
        return samples;
      })()));
      elapsed = performance.now() - began;
      cpuUsed = await cpuSeconds() - cpuBefore;
      await rss();
    } finally { clearInterval(sampler); if (poller) clearInterval(poller); }
    const samples = results.flatMap(r => { if (r.status === 'rejected') throw r.reason; return r.value; });
    const ok = samples.filter(s => !s.error);
    const errors = samples.filter(s => s.error);
    if (errors.length) console.error({concurrency, errors: errors.length, first: String(errors[0].error).slice(0, 1000)});
    const faults = {429: injected[429] - before[429], 503: injected[503] - before[503]};
    const total = count + 14;
    const failed = faults[429] + faults[503];
    // Ledger reconciliation: in-memory totals, then the durable JSONL file.
    let ledger;
    const deadline = performance.now() + 5_000;
    do {
      const status = await (await fetch(gw.url + '/api/status?flush=true')).json();
      ledger = status.usage_ledger;
      if (ledger.totals.requests === total + failed) break;
      await delay(10);
    } while (performance.now() < deadline);
    const lines = (await readFile(join(home, '.config', 'magpie-rust', 'usage.jsonl'), 'utf8'))
      .split('\n').filter(Boolean);
    let corrupt = 0;
    const rows = lines.flatMap(line => { try { return [JSON.parse(line)]; } catch { corrupt++; return []; } });
    // Rows carry no request id, so compare exact per-bucket counts: any lost or
    // duplicated write changes at least one bucket.
    const expectedBuckets = {};
    const bump = (key, n) => { expectedBuckets[key] = (expectedBuckets[key] ?? 0) + n; };
    const variantCounts = {...perVariant};
    for (let i = 0; i < 14; i++) variantCounts[variants[i % 7].name]++;
    for (const v of variants) {
      const n = variantCounts[v.name];
      const provider = v.fault ? 'backup' : v.model.startsWith('resp/') ? 'resp' : upstream;
      bump([v.path, provider, 200, input, output].join(' '), n);
      if (v.fault) bump([v.path, 'fault-' + v.fault, v.fault, 0, 0].join(' '), faults[v.fault]);
    }
    const actualBuckets = {};
    for (const row of rows) {
      const key = [row.route, row.provider, row.status, row.input_tokens, row.output_tokens].join(' ');
      actualBuckets[key] = (actualBuckets[key] ?? 0) + 1;
    }
    const bucketKeys = new Set([...Object.keys(expectedBuckets), ...Object.keys(actualBuckets)]);
    let duplicates = 0, lost = 0;
    for (const key of bucketKeys) {
      const diff = (actualBuckets[key] ?? 0) - (expectedBuckets[key] ?? 0);
      if (diff > 0) duplicates += diff; else lost -= diff;
    }
    const okRows = rows.filter(row => row.status === 200).length;
    const failRows = rows.filter(row => row.status === 429 || row.status === 503).length;
    const check = {
      errors: errors.length, corrupt, duplicates, lost,
      ledger_requests: ledger.totals.requests, expected_requests: total + failed,
      ledger_success: ledger.totals.success, expected_success: total,
      ledger_input: ledger.totals.input_tokens, expected_input: total * input,
      ledger_output: ledger.totals.output_tokens, expected_output: total * output,
      jsonl_rows: rows.length, jsonl_ok_rows: okRows, jsonl_fault_rows: failRows,
      dropped_events: ledger.dropped_events, disk_synced: ledger.disk_synced,
    };
    const exact = errors.length === 0 && corrupt === 0 && duplicates === 0 && lost === 0 &&
      check.ledger_requests === check.expected_requests && check.ledger_success === total &&
      check.ledger_input === check.expected_input && check.ledger_output === check.expected_output &&
      rows.length === total + failed && okRows === total && failRows === failed &&
      ledger.dropped_events === 0 && ledger.disk_synced === true;
    const events = ok.reduce((sum, s) => sum + s.events, 0);
    return {concurrency, requests: samples.length, success: ok.length, error_rate: errors.length / samples.length,
      faults, per_variant: perVariant,
      ttft_ms: summarize(ok.map(s => s.ttft)), total_ms: summarize(ok.map(s => s.total)),
      requests_per_second: +(1000 * samples.length / elapsed).toFixed(1),
      sse_events_per_second: +(1000 * events / elapsed).toFixed(0),
      peak_rss_mib: +(peak / 1024).toFixed(1),
      gateway_cpu_us_per_request: +(1e6 * cpuUsed / samples.length).toFixed(1),
      status_polls: statusPolls, status_ms: summarize(statusMs),
      ledger_exact: exact, ledger: check};
  } finally { await gw.stop(); }
}

let failure;
try {
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  upstream = 'http://127.0.0.1:' + server.address().port;
  const doctor = JSON.parse(run('doctor', '--clients-only', '--offline', '--json'));
  assert(Object.keys(doctor.client_paths).length >= 4);
  for (const path of Object.values(doctor.client_paths)) {
    const local = relative(home, path);
    assert(local && !local.startsWith('..') && !isAbsolute(local), 'client path escaped isolated HOME: ' + path);
  }
  console.error('doctor verified ' + Object.keys(doctor.client_paths).length + ' client paths inside ' + home);
  const startup = [], health = [];
  for (let i = 0; i < 10; i++) {
    const gw = await start();
    startup.push(gw.readyMs);
    health.push(gw.healthMs);
    await gw.stop();
  }
  for (const provider of ['fault-429', 'fault-503', 'backup']) {
    run('provider', 'add', provider, '--protocol', 'openai', '--base-url', upstream,
      '--api-key', 'bench-' + provider.replace('fault-', ''));
  }
  run('provider', 'add', 'resp', '--protocol', 'openai-responses', '--base-url', upstream,
    '--api-key', 'bench-resp');
  for (const code of [429, 503]) {
    run('group', 'add', 'fault-' + code, 'models=fault-' + code + '/gpt-4o,backup/gpt-4o', 'routing=failover');
  }
  console.log(JSON.stringify({binary: bin, binary_bytes: (await stat(bin)).size,
    listening_median_ms: median(startup), health_median_ms: median(health)}));
  for (let round = 0; round < rounds; round++) {
    if (statusRows > 0) console.log(JSON.stringify({round, ...await statusScan(statusRows)}));
    for (const c of concurrencies) {
      const result = await scenario(c, requestCount);
      console.log(JSON.stringify({round, ...result}));
      if (!result.ledger_exact) failure ??= new Error('ledger reconciliation failed at concurrency ' + c);
    }
  }
  console.error('upstream hits', JSON.stringify(hits));
} finally {
  for (const child of children) child.kill('SIGKILL');
  await Promise.all([...children].map(child => once(child, 'close')));
  server.closeAllConnections();
  await new Promise(resolve => server.close(resolve));
  if (!process.env.R17_KEEP) await rm(home, {recursive: true, force: true}); else console.error("kept", home);
}
if (failure) throw failure;
