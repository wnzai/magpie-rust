// Real-time streaming pulse feed + renderer for Magpie-Rust Desktop.
// Connects to `http://<listen>/api/events?stream=true&live=1` with exponential backoff
// (1s / 2s / 4s / 8s) and renders live per-request pulse rows with TPS, TTFT, and stall detection.

const BACKOFF_MS = [1000, 2000, 4000, 8000];
export const SILENT_THRESHOLD_MS = 3000;

export function formatLiveBytes(n) {
  const v = Math.max(0, Number(n) || 0);
  if (v >= 1048576) return `${(v / 1048576).toFixed(2)} MB`;
  if (v >= 1024) return `${(v / 1024).toFixed(1)} KB`;
  return `${Math.round(v)} B`;
}

export function formatLiveNum(n) {
  const v = Math.max(0, Math.round(Number(n) || 0));
  return v.toLocaleString("en-US");
}

/**
 * Maintains live in-flight request state, sparkline delta history, and last-byte timestamps.
 */
export function createLiveState() {
  const entries = new Map();

  function upsert(raw, now = Date.now()) {
    if (!raw || typeof raw !== "object" || raw.id == null) return;
    const id = Number(raw.id);
    if (!Number.isFinite(id)) return;
    const prev = entries.get(id);
    const bytesOut = Math.max(0, Number(raw.bytes_out) || 0);
    const prevBytes = prev ? prev.bytes_out : 0;
    const delta = Math.max(0, bytesOut - prevBytes);
    const lastByteAt = !prev
      ? (bytesOut > 0 ? now : Number(raw.started_unix_ms) || now)
      : delta > 0
        ? now
        : prev.lastByteAt;
    const history = prev ? prev.history.slice(-19) : [];
    if (!prev || delta > 0 || history.length === 0) {
      history.push(delta > 0 ? delta : bytesOut > 0 ? Math.min(bytesOut, 256) : 0);
    }
    const merged = {
      id,
      started_unix_ms: Number(raw.started_unix_ms) || prev?.started_unix_ms || now,
      client: raw.client || prev?.client || "Generic",
      agent: raw.agent ?? prev?.agent ?? null,
      provider: raw.provider || prev?.provider || "routing",
      request_model: raw.request_model ?? prev?.request_model ?? null,
      routed_model: raw.routed_model ?? prev?.routed_model ?? null,
      group: raw.group ?? prev?.group ?? null,
      stream: Boolean(raw.stream ?? prev?.stream),
      ttfb_ms: raw.ttfb_ms != null && Number.isFinite(Number(raw.ttfb_ms))
        ? Number(raw.ttfb_ms)
        : prev?.ttfb_ms ?? null,
      bytes_out: Math.max(bytesOut, prevBytes),
      output_tokens: Math.max(0, Number(raw.output_tokens) || 0, prev?.output_tokens || 0),
      est_output_tokens: Math.max(0, Number(raw.est_output_tokens) || 0, prev?.est_output_tokens || 0),
      tps: raw.tps != null && Number.isFinite(Number(raw.tps)) ? Number(raw.tps) : prev?.tps ?? null,
      lastByteAt,
      history,
    };
    entries.set(id, merged);
  }

  function syncSnapshot(list, now = Date.now()) {
    const incoming = Array.isArray(list) ? list : [];
    const activeIds = new Set();
    for (const item of incoming) {
      if (item && item.id != null) {
        activeIds.add(Number(item.id));
        upsert(item, now);
      }
    }
    for (const id of entries.keys()) {
      if (!activeIds.has(id)) entries.delete(id);
    }
  }

  function remove(id) {
    if (id != null) entries.delete(Number(id));
  }

  function clear() {
    entries.clear();
  }

  function list() {
    return [...entries.values()].sort((a, b) => a.started_unix_ms - b.started_unix_ms);
  }

  return { upsert, syncSnapshot, remove, clear, list };
}

/**
 * Connects to `/api/events?stream=true&live=1` via EventSource with exponential backoff.
 */
export function createLiveFeed({
  url,
  onStart,
  onProgress,
  onEnd,
  onStateChange,
  EventSourceCtor = globalThis.EventSource,
} = {}) {
  let es = null;
  let closed = false;
  let attempt = 0;
  let timer = null;

  function setState(state) {
    onStateChange?.(state);
  }

  function connect() {
    if (closed || !url || typeof EventSourceCtor !== "function") return;
    try {
      es = new EventSourceCtor(url);
    } catch {
      scheduleReconnect();
      return;
    }
    es.onopen = () => {
      attempt = 0;
      setState("connected");
    };
    es.addEventListener("start", (ev) => {
      try {
        const data = JSON.parse(ev.data);
        onStart?.(data);
      } catch {}
    });
    es.addEventListener("progress", (ev) => {
      try {
        const data = JSON.parse(ev.data);
        onProgress?.(data);
      } catch {}
    });
    es.addEventListener("request", (ev) => {
      try {
        const data = JSON.parse(ev.data);
        onEnd?.(data);
      } catch {}
    });
    es.onerror = () => {
      if (es) {
        try { es.close(); } catch {}
        es = null;
      }
      setState("reconnecting");
      scheduleReconnect();
    };
  }

  function scheduleReconnect() {
    if (closed || timer != null) return;
    const delay = BACKOFF_MS[Math.min(attempt, BACKOFF_MS.length - 1)];
    attempt += 1;
    timer = setTimeout(() => {
      timer = null;
      connect();
    }, delay);
  }

  connect();

  return {
    close() {
      closed = true;
      if (timer != null) {
        clearTimeout(timer);
        timer = null;
      }
      if (es) {
        try { es.close(); } catch {}
        es = null;
      }
      setState("closed");
    },
  };
}

function renderSparkline(history = [], silent = false) {
  const pts = history.length ? history.slice(-12) : [0, 0, 0, 0, 0, 0];
  const padded = pts.length < 12 ? [...Array(12 - pts.length).fill(0), ...pts] : pts;
  const max = Math.max(1, ...padded);
  const bars = padded.map((v, idx) => {
    const h = v > 0 ? Math.max(3, Math.round((v / max) * 14)) : 2;
    const y = 16 - h;
    const x = idx * 5 + 1;
    return `<rect x="${x}" y="${y}" width="3" height="${h}" rx="1.5"/>`;
  }).join("");
  return `<svg class="spark ${silent ? "silent" : ""}" viewBox="0 0 62 16" width="62" height="16" aria-hidden="true">${bars}</svg>`;
}

/**
 * Renders the Live Streaming Pulse card HTML.
 */
export function renderLiveCard(entries, { t, escape, now = Date.now(), lastRequest = null, listen = "", sseState = "idle" } = {}) {
  const list = Array.isArray(entries) ? entries : [];
  const count = list.length;
  const badge = count > 0
    ? `<span class="tag ok" data-testid="live-count">${escape(t("liveStreamingCount", { n: count }))}</span>`
    : `<span class="tag">${escape(t("liveStandby"))}</span>`;
  const sseTag = sseState === "connected"
    ? `<span class="mono small muted">SSE</span>`
    : sseState === "reconnecting"
      ? `<span class="mono small amber">${escape(t("liveReconnecting"))}</span>`
      : "";

  let body = "";
  if (count > 0) {
    body = `<div class="live-list">${list.map((e) => {
      const elapsedMs = Math.max(0, now - (Number(e.started_unix_ms) || now));
      const elapsedS = elapsedMs / 1000;
      const silentMs = Math.max(0, now - (Number(e.lastByteAt) || Number(e.started_unix_ms) || now));
      const isSilent = silentMs >= SILENT_THRESHOLD_MS;
      const silentS = Math.floor(silentMs / 1000);
      const tokens = e.output_tokens > 0 ? e.output_tokens : e.est_output_tokens;
      const hasFirstToken = e.ttfb_ms != null || tokens > 0;
      const tokPrefix = e.output_tokens > 0 ? "" : "~";
      const tps = hasFirstToken
        ? (e.tps != null && e.tps > 0 ? e.tps : (elapsedS > 0.1 && tokens > 0 ? (tokens / elapsedS) : 0))
        : 0;
      const target = e.routed_model ? `${e.provider}/${e.routed_model}` : e.provider;
      const routeChain = e.group
        ? `<span class="live-route"><span class="mono">${escape(`group/${e.group}`)}</span><span class="muted">→</span><span class="mono">${escape(target)}</span></span>`
        : `<span class="live-route"><span class="mono">${escape(target)}</span><span class="tag">${escape(t("modeDirect"))}</span></span>`;
      const metrics = hasFirstToken
        ? [
            `<span class="mono" data-testid="live-bytes">${escape(t("liveTransferred", { bytes: formatLiveBytes(e.bytes_out) }))}</span>`,
            `<span class="mono">${escape(`${tokPrefix}${formatLiveNum(tokens)} tok`)}</span>`,
            tps > 0 ? `<span class="mono">${escape(`${tps.toFixed(1)} tok/s`)}</span>` : "",
            e.ttfb_ms != null ? `<span class="mono muted" data-testid="live-ttft">${escape(t("liveTtft", { ms: Math.round(e.ttfb_ms) }))}</span>` : "",
            `<span class="mono muted">${escape(`${elapsedS.toFixed(1)} s`)}</span>`,
          ].filter(Boolean).join('<span class="sep">·</span>')
        : [
            `<span class="mono" data-testid="live-bytes">${escape(t("liveTransferred", { bytes: formatLiveBytes(e.bytes_out) }))}</span>`,
            `<span class="muted" data-testid="live-waiting">${escape(t("liveWaitingFirstToken"))}</span>`,
            `<span class="mono muted">${escape(`${elapsedS.toFixed(1)} s`)}</span>`,
          ].join('<span class="sep">·</span>');
      const statusSlot = isSilent
        ? `<span class="tag amber live-status-slot" data-testid="live-silent">${escape(t("liveSilent", { s: silentS }))}</span>`
        : `<span class="tag ok live-status-slot" data-testid="live-active">${escape(t("liveStreaming"))}</span>`;
      return `<div class="live-row ${isSilent ? "is-silent" : ""}" data-testid="live-row" data-inflight-id="${escape(e.id)}">
        <div class="live-row-head">
          <span class="live-dot ${isSilent ? "silent" : ""}" aria-hidden="true"></span>
          <strong>${escape(e.client)}</strong>
          <span class="muted">→</span>
          ${routeChain}
        </div>
        <div class="live-row-meta">
          <div class="live-pulse-bar">
            ${renderSparkline(e.history, isSilent)}
            ${statusSlot}
          </div>
          <div class="live-metrics">${metrics}</div>
        </div>
      </div>`;
    }).join("")}</div>`;
  } else if (lastRequest) {
    const d = new Date(lastRequest.time_unix_ms);
    const time = Number.isNaN(d.getTime())
      ? "—"
      : [d.getHours(), d.getMinutes(), d.getSeconds()].map((x) => String(x).padStart(2, "0")).join(":");
    const tok = (lastRequest.input_tokens || 0) + (lastRequest.output_tokens || 0);
    body = `<div class="live-idle" data-testid="live-idle">
      <span class="dot"></span>
      <span>${escape(t("liveIdleRecent", {
        time,
        client: lastRequest.client || lastRequest.agent || "Generic",
        status: lastRequest.status ?? "—",
        tokens: formatLiveNum(tok),
      }))}</span>
    </div>`;
  } else {
    body = `<div class="live-idle" data-testid="live-idle">
      <span class="dot"></span>
      <span>${escape(t("liveIdleEmpty"))}</span>
      ${listen ? `<code class="mono small">ANTHROPIC_BASE_URL=http://${escape(listen)}</code>` : ""}
    </div>`;
  }

  return `<section class="card live-card" data-testid="live-pulse" aria-live="polite">
    <div class="card-head">
      <h2>${escape(t("liveTitle"))}</h2>
      ${badge}
      <span class="hint">${sseTag}</span>
    </div>
    ${body}
  </section>`;
}
