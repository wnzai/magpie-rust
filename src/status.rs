//! Read-only local status, quota, live request trace ring buffer, SSE events,
//! and built-in local dashboard:
//! - `GET /api/status`
//! - `GET /api/quota` (`?window=today|7d|30d|all&format=json|csv&offline=true|false`)
//! - `GET /api/recent` (`?limit=20&after=<seq>&errors_only=true`)
//! - `GET /api/events` (SSE stream when `Accept: text/event-stream` or `?stream=true`, else JSON)
//! - `GET /dashboard`
//!
//! SSE IDs and its `after` cursor follow publication order. The JSON `seq`
//! remains the request identifier and cursor for the non-streaming endpoints.
//!
//! All endpoints enforce the exact same loopback + Host + LAN caller-key rules.
//! Never exposes API keys, OAuth tokens, request/response bodies, or sensitive domains.

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    convert::Infallible,
    io::{self, Write},
    net::SocketAddr,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use axum::{
    Json,
    extract::{ConnectInfo, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{
        Html, IntoResponse, Response,
        sse::{Event, KeepAlive, Sse},
    },
};
use clap::Args;
use futures_util::{Stream, StreamExt};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::broadcast;

use crate::{
    Gateway,
    ledger::{self, TimeWindow},
    observability, pricing,
};

/// Requests kept in the in-memory ring buffer (`recent_requests` & `/api/events`), newest last.
pub const RECENT: usize = 200;

/// Marks a response Magpie-Rust produced itself, so the request log can tell a
/// block from an upstream answer.
#[derive(Clone, Copy)]
pub struct Rejected(pub &'static str);

/// Marker inserted on a `Response` when `proxy()` already created a ring-buffer
/// trace entry (so `logged_proxy()` won't double-insert).
#[derive(Clone, Copy)]
pub struct TraceRecorded;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TraceEntry {
    pub seq: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inflight_id: Option<u64>,
    pub time_unix_ms: u128,
    pub method: String,
    pub path: String,
    pub client: String,
    pub agent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routed_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    pub status: u16,
    pub ttfb_ms: f64,
    pub duration_ms: f64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub cost_usd: f64,
    #[serde(default = "default_priced")]
    pub priced: bool,
    pub cache_saved_usd: f64,
    pub blocked: bool,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub task: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failover_from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failover_reason: Option<String>,
    #[serde(default)]
    pub flags: Vec<String>,
}

fn default_priced() -> bool {
    true
}

impl TraceEntry {
    pub fn is_error(&self) -> bool {
        self.status >= 400
            || self.blocked
            || self.reason.as_deref() == Some("upstream_error_in_200")
            || self.flags.iter().any(|f| f == "incomplete_stream")
    }

    pub fn redact_for_display(&mut self, vault: &crate::privacy::PrivacyVault) {
        if let Some(task) = self.task.as_deref() {
            self.task = Some(vault.redact_display(task));
        }
    }
}

pub struct TraceStart {
    pub inflight_id: Option<u64>,
    pub method: String,
    pub path: String,
    pub client: String,
    pub agent: String,
    pub request_model: Option<String>,
    pub provider: Option<String>,
    pub routed_model: Option<String>,
    pub account: Option<String>,
    pub group: Option<String>,
    pub status: u16,
    pub ttfb_ms: f64,
    pub reason: Option<&'static str>,
    pub task: Option<String>,
    pub failover_from: Option<String>,
    pub failover_reason: Option<String>,
    pub flags: Vec<String>,
}

pub struct TraceCompletion {
    pub duration_ms: f64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub cost_usd: f64,
    pub priced: bool,
    pub cache_saved_usd: f64,
    pub wrapped_error: bool,
    pub incomplete_stream: bool,
}

pub struct Recent {
    log: Mutex<TraceLog>,
    tx: broadcast::Sender<TraceEvent>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InFlightEntry {
    pub id: u64,
    pub started_unix_ms: u64,
    pub client: String,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routed_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    pub stream: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttfb_ms: Option<f64>,
    pub bytes_out: u64,
    pub output_tokens: u64,
    pub est_output_tokens: u64,
}

struct InFlightMeta {
    client: String,
    provider: String,
    agent: Option<String>,
    request_model: Option<String>,
    routed_model: Option<String>,
    group: Option<String>,
}

struct InFlightState {
    id: u64,
    started_unix_ms: u64,
    meta: Mutex<InFlightMeta>,
    stream: AtomicBool,
    /// First output byte latency in microseconds (0 = unset).
    ttfb_us: AtomicU64,
    bytes_out: AtomicU64,
    output_tokens: AtomicU64,
    est_output_tokens: AtomicU64,
}

impl InFlightState {
    fn to_entry(&self, privacy: Option<&crate::privacy::PrivacyVault>) -> InFlightEntry {
        let meta = self.meta.lock().expect("in-flight meta poisoned");
        let ttfb_us = self.ttfb_us.load(Ordering::Relaxed);
        let ttfb_ms = (ttfb_us > 0).then(|| round3(ttfb_us as f64 / 1000.0));
        let request_model = meta
            .request_model
            .as_deref()
            .map(|m| privacy.map_or_else(|| m.to_owned(), |v| v.redact_display(m)));
        let routed_model = meta
            .routed_model
            .as_deref()
            .map(|m| privacy.map_or_else(|| m.to_owned(), |v| v.redact_display(m)));
        InFlightEntry {
            id: self.id,
            started_unix_ms: self.started_unix_ms,
            client: meta.client.clone(),
            provider: meta.provider.clone(),
            agent: meta.agent.clone(),
            request_model,
            routed_model,
            group: meta.group.clone(),
            stream: self.stream.load(Ordering::Relaxed),
            ttfb_ms,
            bytes_out: self.bytes_out.load(Ordering::Relaxed),
            output_tokens: self.output_tokens.load(Ordering::Relaxed),
            est_output_tokens: self.est_output_tokens.load(Ordering::Relaxed),
        }
    }
}

pub struct InFlightTracker {
    active: Mutex<BTreeMap<u64, Arc<InFlightState>>>,
    next: AtomicU64,
    live_tx: broadcast::Sender<InFlightEntry>,
}

impl Default for InFlightTracker {
    fn default() -> Self {
        let (live_tx, _) = broadcast::channel(128);
        Self {
            active: Mutex::new(BTreeMap::new()),
            next: AtomicU64::new(1),
            live_tx,
        }
    }
}

pub struct InFlightGuard {
    tracker: Arc<InFlightTracker>,
    state: Arc<InFlightState>,
    id: u64,
}

impl InFlightGuard {
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn set_client_agent(&self, client: &str, agent: &str) {
        let mut meta = self.state.meta.lock().expect("in-flight meta poisoned");
        meta.client = client.to_owned();
        if !agent.is_empty() {
            meta.agent = Some(agent.to_owned());
        }
    }

    pub fn set_provider(&self, provider: &str) {
        let mut meta = self.state.meta.lock().expect("in-flight meta poisoned");
        meta.provider = provider.to_owned();
    }

    pub fn set_route(
        &self,
        request_model: Option<&str>,
        routed_model: Option<&str>,
        group: Option<&str>,
        stream: Option<bool>,
    ) {
        {
            let mut meta = self.state.meta.lock().expect("in-flight meta poisoned");
            if let Some(rm) = request_model {
                meta.request_model = Some(rm.to_owned());
            }
            if let Some(m) = routed_model {
                meta.routed_model = Some(m.to_owned());
            }
            if let Some(g) = group {
                meta.group = Some(g.to_owned());
            }
        }
        if let Some(s) = stream {
            self.state.stream.store(s, Ordering::Relaxed);
        }
    }

    /// Lock-free hot-path update called on every observed response chunk.
    /// `ttfb_ms` and `est_output_tokens` only advance on actual content deltas,
    /// never on metadata-only frames (e.g. `delta: {"role":"assistant"}`, `message_start`, `ping`).
    pub fn record_output(
        &self,
        bytes: u64,
        output_tokens: Option<u64>,
        est_tokens_delta: u64,
        has_content: bool,
        elapsed_ms: f64,
    ) {
        if bytes > 0 {
            self.state.bytes_out.fetch_add(bytes, Ordering::Relaxed);
        }
        if has_content {
            let us = (elapsed_ms.max(0.001) * 1000.0).round() as u64;
            let _ = self.state.ttfb_us.compare_exchange(
                0,
                us.max(1),
                Ordering::Relaxed,
                Ordering::Relaxed,
            );
            if est_tokens_delta > 0 {
                self.state
                    .est_output_tokens
                    .fetch_add(est_tokens_delta, Ordering::Relaxed);
            }
        }
        // Only surface upstream output_tokens once real content has started (avoids
        // Anthropic `message_start` reporting dummy `output_tokens: 1` before first text delta).
        if (has_content || self.state.ttfb_us.load(Ordering::Relaxed) > 0)
            && let Some(tok) = output_tokens
            && tok > 0
        {
            self.state.output_tokens.fetch_max(tok, Ordering::Relaxed);
        }
    }
}

impl InFlightTracker {
    pub fn enter(self: &Arc<Self>, provider: &str, client: &str) -> InFlightGuard {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let started_unix_ms = now_ms().min(u128::from(u64::MAX)) as u64;
        let state = Arc::new(InFlightState {
            id,
            started_unix_ms,
            meta: Mutex::new(InFlightMeta {
                client: client.to_owned(),
                provider: provider.to_owned(),
                agent: None,
                request_model: None,
                routed_model: None,
                group: None,
            }),
            stream: AtomicBool::new(false),
            ttfb_us: AtomicU64::new(0),
            bytes_out: AtomicU64::new(0),
            output_tokens: AtomicU64::new(0),
            est_output_tokens: AtomicU64::new(0),
        });
        self.active
            .lock()
            .expect("in-flight tracker poisoned")
            .insert(id, Arc::clone(&state));
        if self.live_tx.receiver_count() > 0 {
            let _ = self.live_tx.send(state.to_entry(None));
        }
        InFlightGuard {
            tracker: Arc::clone(self),
            state,
            id,
        }
    }

    pub fn subscribe_live(&self) -> broadcast::Receiver<InFlightEntry> {
        self.live_tx.subscribe()
    }

    pub fn snapshot(&self) -> (usize, Value) {
        let active = self.active.lock().expect("in-flight tracker poisoned");
        let mut providers = BTreeMap::<String, usize>::new();
        let mut clients = BTreeMap::<String, usize>::new();
        for entry in active.values() {
            let meta = entry.meta.lock().expect("in-flight meta poisoned");
            *providers.entry(meta.provider.clone()).or_default() += 1;
            *clients.entry(meta.client.clone()).or_default() += 1;
        }
        let total = active.len();
        (
            total,
            json!({"by_provider": providers, "by_client": clients}),
        )
    }

    pub fn snapshot_entries(
        &self,
        privacy: Option<&crate::privacy::PrivacyVault>,
    ) -> Vec<InFlightEntry> {
        let active = self.active.lock().expect("in-flight tracker poisoned");
        active
            .values()
            .map(|entry| entry.to_entry(privacy))
            .collect()
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        self.tracker
            .active
            .lock()
            .expect("in-flight tracker poisoned")
            .remove(&self.id);
    }
}

struct TraceLog {
    // The response Report completes these on drop, including client disconnects.
    pending: BTreeMap<u64, TraceEntry>,
    completed: VecDeque<TraceEvent>,
    latest_seq: u64,
    published: u64,
}

#[derive(Clone)]
struct TraceEvent {
    id: u64,
    trace: TraceEntry,
}

struct TraceSubscription {
    replay: Vec<TraceEvent>,
    live: broadcast::Receiver<TraceEvent>,
    after: u64,
}

impl Default for Recent {
    fn default() -> Self {
        let (tx, _) = broadcast::channel(128);
        Self {
            log: Mutex::new(TraceLog {
                pending: BTreeMap::new(),
                completed: VecDeque::with_capacity(RECENT),
                latest_seq: 0,
                published: 0,
            }),
            tx,
        }
    }
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

pub fn flags_for_rejection(reason: Option<&str>) -> Vec<String> {
    let mut flags = Vec::new();
    match reason {
        Some(
            "request_bytes_exceeded"
            | "task_requests_exceeded"
            | "task_input_bytes_exceeded"
            | "caller_daily_tokens_exceeded"
            | "caller_monthly_usd_exceeded",
        ) => flags.push("budget_blocked".to_owned()),
        Some("duplicate_request" | "duplicate_tracker_capacity") => {
            flags.push("loop_blocked".to_owned())
        }
        _ => {}
    }
    flags
}

impl Recent {
    /// Number of requests that have started but have not published a terminal
    /// trace yet. This includes streaming responses and remains accurate when
    /// the client disconnects because the response report completes on drop.
    #[allow(dead_code)]
    pub fn in_flight(&self) -> usize {
        self.log.lock().expect("request log poisoned").pending.len()
    }

    /// Counts pending requests by routed provider and normalized client. Keys
    /// are display-safe names already present in trace metadata.
    #[allow(dead_code)]
    pub fn in_flight_breakdown(&self) -> Value {
        let log = self.log.lock().expect("request log poisoned");
        let mut providers = BTreeMap::<String, usize>::new();
        let mut clients = BTreeMap::<String, usize>::new();
        for entry in log.pending.values() {
            *providers
                .entry(entry.provider.as_deref().unwrap_or("unrouted").to_owned())
                .or_default() += 1;
            *clients.entry(entry.client.clone()).or_default() += 1;
        }
        json!({"by_provider": providers, "by_client": clients})
    }

    /// Track a request until its response report is dropped, or publish a trace
    /// immediately when there is no response report (for example a rejection).
    pub fn push_trace(&self, start: TraceStart, broadcast_now: bool) -> u64 {
        let ttfb = round3(start.ttfb_ms);
        let mut entry = TraceEntry {
            seq: 0,
            inflight_id: start.inflight_id,
            time_unix_ms: now_ms(),
            method: start.method,
            path: start.path,
            client: start.client,
            agent: start.agent,
            request_model: start.request_model,
            provider: start.provider,
            routed_model: start.routed_model,
            account: start.account,
            group: start.group,
            status: start.status,
            ttfb_ms: ttfb,
            duration_ms: ttfb,
            input_tokens: 0,
            output_tokens: 0,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            cost_usd: 0.0,
            priced: true,
            cache_saved_usd: 0.0,
            blocked: start.reason.is_some(),
            reason: start.reason.map(str::to_owned),
            task: start.task,
            failover_from: start.failover_from,
            failover_reason: start.failover_reason,
            flags: start.flags,
        };
        let mut log = self.log.lock().expect("request log poisoned");
        log.latest_seq += 1;
        let seq = log.latest_seq;
        entry.seq = seq;
        if broadcast_now {
            self.publish(&mut log, entry);
        } else {
            log.pending.insert(seq, entry);
        }
        seq
    }

    // Trace sequence identifies a row. SSE cursors advance independently in
    // completion order so a slow request cannot block later completions.
    // Assign and send under the same lock used to take the replay snapshot.
    fn publish(&self, log: &mut TraceLog, trace: TraceEntry) {
        log.published += 1;
        let event = TraceEvent {
            id: log.published,
            trace,
        };
        if log.completed.len() == RECENT {
            log.completed.pop_front();
        }
        if self.tx.receiver_count() > 0 {
            let _ = self.tx.send(event.clone());
        }
        log.completed.push_back(event);
    }

    /// Moves a finalized response into the completed ring and broadcasts it.
    pub fn complete_trace(&self, seq: u64, completion: TraceCompletion) {
        let mut log = self.log.lock().expect("request log poisoned");
        if let Some(mut entry) = log.pending.remove(&seq) {
            entry.duration_ms = round3(completion.duration_ms.max(entry.ttfb_ms));
            entry.input_tokens = completion.input_tokens;
            entry.output_tokens = completion.output_tokens;
            entry.cache_read_tokens = completion.cache_read_tokens;
            entry.cache_write_tokens = completion.cache_write_tokens;
            entry.cost_usd = completion.cost_usd;
            entry.priced = completion.priced;
            entry.cache_saved_usd = completion.cache_saved_usd;
            if completion.wrapped_error {
                entry.reason = Some("upstream_error_in_200".to_owned());
            }
            if completion.incomplete_stream && !entry.flags.iter().any(|f| f == "incomplete_stream")
            {
                entry.flags.push("incomplete_stream".to_owned());
            }
            self.publish(&mut log, entry);
        }
    }

    /// Simple fallback push for blocked / rejected / direct responses.
    #[allow(clippy::too_many_arguments)]
    pub fn push(
        &self,
        method: &str,
        path: &str,
        client: &str,
        agent: &str,
        status: StatusCode,
        started: Instant,
        reason: Option<&'static str>,
        task: Option<String>,
    ) {
        let flags = flags_for_rejection(reason);
        self.push_trace(
            TraceStart {
                inflight_id: None,
                method: method.to_owned(),
                path: path.to_owned(),
                client: client.to_owned(),
                agent: agent.to_owned(),
                request_model: None,
                provider: None,
                routed_model: None,
                account: None,
                group: None,
                status: status.as_u16(),
                ttfb_ms: started.elapsed().as_secs_f64() * 1000.0,
                reason,
                task,
                failover_from: None,
                failover_reason: None,
                flags,
            },
            true,
        );
    }

    fn subscribe(
        &self,
        limit: usize,
        after: u64,
        resume: Option<u64>,
        errors_only: bool,
    ) -> TraceSubscription {
        let log = self.log.lock().expect("request log poisoned");
        let live = self.tx.subscribe();
        // A browser may reconnect to a restarted gateway with the old cursor.
        // Apply the explicit query regardless of which process sent the header.
        let after = after.max(resume.filter(|id| *id <= log.published).unwrap_or_default());
        let mut replay: Vec<_> = log
            .completed
            .iter()
            .rev()
            .take_while(|event| event.id > after)
            .filter(|event| !errors_only || event.trace.is_error())
            .take(limit.clamp(1, RECENT))
            .cloned()
            .collect();
        replay.reverse();
        TraceSubscription {
            replay,
            live,
            after,
        }
    }

    pub fn list(
        &self,
        limit: usize,
        after_seq: Option<u64>,
        errors_only: bool,
    ) -> (Vec<TraceEntry>, u64) {
        let log = self.log.lock().expect("request log poisoned");
        let limit = limit.clamp(1, RECENT);
        let after = after_seq.unwrap_or_default();
        let mut selected: Vec<_> = log
            .pending
            .range((std::ops::Bound::Excluded(after), std::ops::Bound::Unbounded))
            .map(|(_, entry)| entry)
            .rev()
            .filter(|entry| !errors_only || entry.is_error())
            .take(limit)
            .chain(
                log.completed
                    .iter()
                    .map(|event| &event.trace)
                    .filter(|entry| entry.seq > after && (!errors_only || entry.is_error())),
            )
            .collect();
        selected.sort_unstable_by_key(|entry| entry.seq);
        let start = selected.len().saturating_sub(limit);
        (
            selected[start..]
                .iter()
                .map(|&entry| entry.clone())
                .collect(),
            log.latest_seq,
        )
    }

    fn json(&self) -> (Vec<TraceEntry>, Value) {
        // Clone entries under the lock, then release before sorting and serialization
        // so concurrent proxy requests never block on `/api/status` polling.
        let (snapshot, _) = self.list(RECENT, None, false);
        let mut forwarded: Vec<f64> = snapshot
            .iter()
            .filter(|entry| !entry.blocked)
            .map(|entry| entry.duration_ms)
            .collect();
        forwarded.sort_by(f64::total_cmp);
        let pick = |p: f64| {
            (!forwarded.is_empty())
                .then(|| forwarded[((forwarded.len() - 1) as f64 * p).round() as usize])
        };
        let latency = json!({
            "samples": forwarded.len(),
            "p50_ms": pick(0.5),
            "p99_ms": pick(0.99),
        });
        (snapshot, latency)
    }
}

// No timer owns the gateway. Startup, admitted traffic and authorized status
// reads share one round. An idle gateway opens no sockets, even during an outage.
#[derive(Default)]
pub(crate) struct Health(Mutex<Option<Round>>);

struct Round {
    registry: std::sync::Weak<crate::registry::Registry>,
    primary: Option<String>,
    probes: Vec<Probe>,
}

// A pending refresh still owns the last completed sample. Only a target
// with no history is unknown when the management request deadline expires.
struct Reading {
    last: Option<(Instant, Value)>,
    pending: bool,
}

struct Probe {
    url: Url,
    reading: tokio::sync::watch::Receiver<Reading>,
}

impl Probe {
    fn start(
        url: &Url,
        last: Option<(Instant, Value)>,
        connect: impl Future<Output = Value> + Send + 'static,
    ) -> Self {
        let warned = last.as_ref().is_some_and(|(_, v)| v["reachable"] == false);
        let (tx, reading) = tokio::sync::watch::channel(Reading {
            last,
            pending: true,
        });
        let upstream = url.clone();
        tokio::spawn(async move {
            let probe = connect.await;
            if probe["reachable"] == false && !warned {
                crate::paths::write_stderr_line(json!({
                    "event": "upstream_unreachable",
                    "upstream": upstream.origin().ascii_serialization(),
                    "message": format!(
                        "cannot reach {} ({}). Check --upstream or the configured route.",
                        probe["target"].as_str().unwrap_or_default(),
                        probe["error"].as_str().unwrap_or_default(),
                    ),
                }));
            }
            let _ = tx.send(Reading {
                last: Some((Instant::now(), probe)),
                pending: false,
            });
        });
        Self {
            url: url.clone(),
            reading,
        }
    }

    fn refresh<F: Future<Output = Value> + Send + 'static>(
        &mut self,
        now: Instant,
        failure: bool,
        connect: impl FnOnce(&Url) -> F,
    ) {
        let reading = self.reading.borrow();
        if reading.pending {
            return;
        }
        let Some((at, value)) = reading.last.as_ref() else {
            return;
        };
        let ttl = if failure || value["reachable"] == false {
            1
        } else {
            10
        };
        if now.duration_since(*at) >= Duration::from_secs(ttl) {
            let last = reading.last.clone();
            drop(reading);
            *self = Self::start(&self.url, last, connect(&self.url));
        }
    }

    async fn sample(
        mut rx: tokio::sync::watch::Receiver<Reading>,
        deadline: tokio::time::Instant,
    ) -> Value {
        let _ = tokio::time::timeout_at(deadline, rx.wait_for(|r| !r.pending)).await;
        rx.borrow()
            .last
            .as_ref()
            .map(|(_, v)| v.clone())
            .unwrap_or_else(|| json!({"reachable":null}))
    }
}

fn connect_probe(
    url: &Url,
    proxy: &crate::upstream_proxy::UpstreamProxy,
) -> impl Future<Output = Value> + use<> {
    let upstream = url.clone();
    let proxy = proxy.clone();
    async move { probe_with_proxy(&upstream, &proxy).await }
}

pub(crate) fn needs_recheck(
    result: &Result<reqwest::Result<reqwest::Response>, tokio::time::error::Elapsed>,
) -> bool {
    match result {
        Ok(Ok(response)) => {
            response.status().is_server_error()
                || response.status() == StatusCode::TOO_MANY_REQUESTS
        }
        _ => true,
    }
}

impl Health {
    pub(crate) fn demand(
        &self,
        state: &Gateway,
        registry: &Arc<crate::registry::Registry>,
        failure: bool,
    ) {
        // A concurrent ordinary read may have used the longer success TTL.
        // Serialize the decision, never the network I/O, so failure demand survives.
        let mut cache = self.0.lock().expect("health poisoned");
        Self::refresh(&mut cache, state, registry, failure);
    }

    fn refresh<'a>(
        cache: &'a mut Option<Round>,
        state: &Gateway,
        registry: &Arc<crate::registry::Registry>,
        failure: bool,
    ) -> &'a Round {
        let proxy = &state.upstream_proxy;
        let previous = cache.take_if(|round| round.registry.as_ptr() != Arc::as_ptr(registry));
        let round = cache.get_or_insert_with(|| {
            // Registry-only gateways may switch primary on a hot reload.
            let config = &state.config;
            let live = registry
                .primary_provider()
                .and_then(|p| crate::upstream_url(&p.base_url).ok());
            let primary = config.upstream.as_ref().or(live.as_ref());
            let probes = config
                .targets_with_primary(None, primary)
                .into_iter()
                .map(|url| {
                    // Never transfer a sample to a different destination.
                    let last = previous
                        .as_ref()
                        .and_then(|r| r.probes.iter().find(|p| p.url == *url))
                        .and_then(|p| p.reading.borrow().last.clone());
                    Probe::start(url, last, connect_probe(url, proxy))
                })
                .collect();
            Round {
                registry: Arc::downgrade(registry),
                primary: primary.map(|u| u.origin().ascii_serialization()),
                probes,
            }
        });
        let now = Instant::now();
        for probe in &mut round.probes {
            probe.refresh(now, failure, |url| connect_probe(url, proxy));
        }
        round
    }

    async fn snapshot(
        &self,
        state: &Gateway,
        registry: &Arc<crate::registry::Registry>,
    ) -> (Option<String>, Vec<Value>) {
        let (primary, probes) = {
            let mut cache = self.0.lock().expect("health poisoned");
            let round = Self::refresh(&mut cache, state, registry, false);
            (
                round.primary.clone(),
                round
                    .probes
                    .iter()
                    .map(|p| (p.url.origin().ascii_serialization(), p.reading.clone()))
                    .collect::<Vec<_>>(),
            )
        };
        // Local process discovery uses a 500 ms HTTP deadline. A slow TCP
        // connect continues in the background with the last sample timestamp intact.
        let deadline = tokio::time::Instant::now() + Duration::from_millis(150);
        let mut values = Vec::new();
        for (url, rx) in probes {
            let mut value = Probe::sample(rx, deadline).await;
            value["url"] = json!(url);
            values.push(value);
        }
        (primary, values)
    }
}

pub async fn probe_with_proxy(
    upstream: &Url,
    upstream_proxy: &crate::upstream_proxy::UpstreamProxy,
) -> Value {
    if let Some(proxy_url) = upstream_proxy.proxy_for_url(upstream) {
        let redacted_proxy = crate::upstream_proxy::redact_proxy_url(&proxy_url);
        let host = proxy_url
            .host_str()
            .unwrap_or_default()
            .trim_start_matches('[')
            .trim_end_matches(']')
            .to_owned();
        let port = proxy_url.port_or_known_default().unwrap_or(80);
        let started = Instant::now();
        let connect = tokio::net::TcpStream::connect((host.as_str(), port));
        let error = match tokio::time::timeout(Duration::from_secs(3), connect).await {
            Ok(Ok(_)) => None,
            Ok(Err(err)) => Some(format!(
                "upstream proxy {redacted_proxy} unreachable: {err}"
            )),
            Err(_) => Some(format!(
                "upstream proxy {redacted_proxy} timed out after 3 s"
            )),
        };
        return json!({
            "reachable": error.is_none(),
            "target": format!("{host}:{port}"),
            "via_proxy": redacted_proxy,
            "connect_ms": error.is_none().then(|| (started.elapsed().as_secs_f64() * 1e4).round() / 10.0),
            "error": error,
            "checked_unix_ms": now_ms(),
        });
    }
    let host = upstream
        .host_str()
        .unwrap_or_default()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_owned();
    let port = upstream.port_or_known_default().unwrap_or(80);
    let started = Instant::now();
    let connect = tokio::net::TcpStream::connect((host.as_str(), port));
    let error = match tokio::time::timeout(Duration::from_secs(3), connect).await {
        Ok(Ok(_)) => None,
        Ok(Err(err)) => Some(err.to_string()),
        Err(_) => Some("timed out after 3 s".to_owned()),
    };
    json!({
        "reachable": error.is_none(),
        "target": format!("{host}:{port}"),
        "connect_ms": error.is_none().then(|| (started.elapsed().as_secs_f64() * 1e4).round() / 10.0),
        "error": error,
        "checked_unix_ms": now_ms(),
    })
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

/// Accepts `127.0.0.1`, `localhost`, and `[::1]`, with or without a port.
fn loopback_host(headers: &HeaderMap) -> bool {
    let Some(host) = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
    else {
        return true; // HTTP/1.0 without Host cannot be a browser rebinding attack.
    };
    let name = if let Some(rest) = host.strip_prefix('[') {
        rest.split(']').next().unwrap_or_default()
    } else {
        host.rsplit_once(':').map_or(host, |(name, _)| name)
    };
    name.eq_ignore_ascii_case("localhost")
        || name
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

pub(crate) fn authorized_local_control(
    state: &Gateway,
    peer: SocketAddr,
    headers: &HeaderMap,
) -> bool {
    peer.ip().is_loopback()
        && loopback_host(headers)
        && headers
            .get(crate::ledger::LOCAL_CONTROL_TOKEN_HEADER)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|raw| {
                crate::share::constant_time_eq(
                    &crate::share::hash_key(raw),
                    &state.local_control_token_hash,
                )
            })
}

fn authorize_management(
    state: &Gateway,
    registry: &crate::registry::Registry,
    peer: SocketAddr,
    headers: &HeaderMap,
    endpoint: &str,
) -> Result<(bool, bool), Response> {
    let share_active = state.share_enabled(registry);
    let require_local = state.require_key_local(registry);
    if !share_active {
        if !peer.ip().is_loopback() || !loopback_host(headers) {
            return Err((
                StatusCode::FORBIDDEN,
                Json(json!({"error": {"reason": "status_local_only", "message": format!("Magpie-Rust: {endpoint} only answers requests from 127.0.0.1 or ::1 with a localhost Host header.")}})),
            )
                .into_response());
        }
    } else if !peer.ip().is_loopback() || require_local {
        let local_token_ok =
            endpoint == "/api/status" && authorized_local_control(state, peer, headers);
        let authed = local_token_ok
            || crate::share::extract_caller_key(headers)
                .and_then(|(raw, _)| crate::share::verify_caller_key(&registry.caller_keys, &raw))
                .is_some();
        if !authed {
            return Err((
                StatusCode::UNAUTHORIZED,
                Json(json!({"error": {"reason": "invalid_caller_key", "message": format!("Magpie-Rust: {endpoint} requires a valid caller key when LAN sharing is enabled. Create one with `magpie-rust key add <name>`.")}})),
            )
                .into_response());
        }
    } else if !loopback_host(headers) {
        return Err((
            StatusCode::FORBIDDEN,
            Json(json!({"error": {"reason": "status_local_only", "message": format!("Magpie-Rust: {endpoint} refused non-loopback Host header.")}})),
        )
            .into_response());
    }
    Ok((share_active, require_local))
}

pub fn status_providers(registry: &crate::registry::Registry) -> Vec<Value> {
    status_providers_live(registry, None)
}

pub fn status_providers_live(
    registry: &crate::registry::Registry,
    oauth: Option<&crate::oauth::OAuthManager>,
) -> Vec<Value> {
    let mut providers = registry.providers_public_json();
    let now_s = crate::oauth::now_unix_s();
    for provider in &mut providers {
        let name = provider["name"].as_str().unwrap_or_default().to_owned();
        if let Some(reg_prov) = registry.providers.get(&name)
            && let Some(oauth_cfg) = reg_prov.oauth.as_ref()
        {
            if let Some(mgr) = oauth {
                provider["oauth"] = mgr.public_json_for(&name, oauth_cfg);
            } else {
                let mut pub_o = oauth_cfg.public_json_at(now_s);
                pub_o["refresh_health"] =
                    crate::oauth::OAuthRefreshHealth::default().to_json(oauth_cfg, now_s);
                provider["oauth"] = pub_o;
            }
        }
        provider["base_url"] = json!(
            provider["base_url"]
                .as_str()
                .and_then(|url| Url::parse(url).ok())
                .map(|url| url.origin().ascii_serialization())
        );
        if let Some(obj) = provider.as_object_mut() {
            obj.remove("quota_groups");
        }
    }
    providers
}

fn configured_budgets_json(
    registry: &crate::registry::Registry,
    ledger: &crate::ledger::UsageLedger,
    now_ms: u128,
) -> Vec<Value> {
    let mut budgets = Vec::new();
    for p in registry.providers.values().filter(|p| p.enabled) {
        if let (Some(limit), Some(reset)) = (p.quota_limit, p.quota_reset)
            && limit > 0
        {
            let (win_start, win_end) = reset.window(now_ms);
            let used = ledger.provider_window_usage(&p.name, win_start);
            let remaining = limit.saturating_sub(used);
            let used_percent = (((used as f64 / limit as f64) * 100.0) * 10.0).round() / 10.0;
            let reset_in = (win_end.saturating_sub(now_ms) / 1_000) as u64;
            budgets.push(json!({
                "kind": "provider_quota",
                "name": p.name,
                "scope": format!("{}_tokens", reset.as_str()),
                "used": used,
                "limit": limit,
                "remaining": remaining,
                "used_percent": used_percent,
                "unit": "tokens",
                "reset_in_seconds": reset_in,
            }));
        }
    }
    let (day_start, day_end) = crate::share::utc_day_window(now_ms);
    let (month_start, month_end) = crate::share::utc_month_window(now_ms);
    for caller in registry.caller_keys.values() {
        if let Some(daily_limit) = caller.daily_tokens
            && daily_limit > 0
        {
            let (used_tok, _) = ledger.caller_window_usage(&caller.name, day_start);
            let remaining = daily_limit.saturating_sub(used_tok);
            let used_percent =
                (((used_tok as f64 / daily_limit as f64) * 100.0) * 10.0).round() / 10.0;
            let reset_in = (day_end.saturating_sub(now_ms) / 1_000) as u64;
            budgets.push(json!({
                "kind": "caller_daily_tokens",
                "name": caller.name,
                "scope": "daily_tokens",
                "used": used_tok,
                "limit": daily_limit,
                "remaining": remaining,
                "used_percent": used_percent,
                "unit": "tokens",
                "reset_in_seconds": reset_in,
            }));
        }
        if let Some(monthly_limit) = caller.monthly_usd
            && monthly_limit > 0.0
        {
            let (_, used_usd) = ledger.caller_window_usage(&caller.name, month_start);
            let remaining = (monthly_limit - used_usd).max(0.0);
            let used_percent = (((used_usd / monthly_limit) * 100.0) * 10.0).round() / 10.0;
            let reset_in = (month_end.saturating_sub(now_ms) / 1_000) as u64;
            budgets.push(json!({
                "kind": "caller_monthly_usd",
                "name": caller.name,
                "scope": "monthly_usd",
                "used": (used_usd * 10_000.0).round() / 10_000.0,
                "limit": monthly_limit,
                "remaining": (remaining * 10_000.0).round() / 10_000.0,
                "used_percent": used_percent,
                "unit": "USD",
                "reset_in_seconds": reset_in,
            }));
        }
    }
    budgets
}

fn extensions_status_json(registry: &crate::registry::Registry) -> Value {
    let mcp_servers = crate::mcp::status_summary();
    let plugins = crate::plugin::host_status_summary();
    let plugin_routes: Vec<Value> = registry
        .plugin_routes
        .iter()
        .map(|(model, route)| route.public_json(model))
        .collect();
    json!({
        "mcp_servers": mcp_servers,
        "plugins": plugins,
        "plugin_routes": plugin_routes,
    })
}

#[derive(Debug, Deserialize, Default)]
pub struct StatusQuery {
    pub flush: Option<String>,
}

pub async fn handler(
    State(state): State<Arc<Gateway>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(query): Query<StatusQuery>,
) -> Response {
    let registry = state.registry.snapshot();
    let (share_active, require_local) =
        match authorize_management(&state, &registry, peer, &headers, "/api/status") {
            Ok(flags) => flags,
            Err(resp) => return resp,
        };
    let flush_outcome = if query
        .flush
        .as_deref()
        .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
    {
        let ledger = Arc::clone(&state.usage_ledger);
        let outcome = tokio::task::spawn_blocking(move || ledger.flush())
            .await
            .unwrap_or_else(|_| crate::ledger::FlushOutcome::unavailable(true));
        Some(outcome)
    } else {
        None
    };
    let config = &state.config;
    let now = crate::share::now_unix_ms();
    let privacy = state
        .privacy_enabled(&registry)
        .then_some(state.privacy.as_ref());
    let (mut requests, latency) = state.requests.json();
    if let Some(vault) = privacy {
        for entry in &mut requests {
            entry.redact_for_display(vault);
        }
    }
    let (in_flight, in_flight_breakdown) = state.in_flight.snapshot();
    let in_flight_requests = state.in_flight.snapshot_entries(privacy);
    let process = match crate::process_stats::rss_bytes() {
        Some(rss_bytes) => json!({ "pid": std::process::id(), "rss_bytes": rss_bytes }),
        None => json!({ "pid": std::process::id() }),
    };
    let rate_limits = state.rate_limits.snapshot();
    let cooldowns = state.cooldowns.snapshot(&registry);
    let (mut usage_ledger, usage_windows, burn_rate) =
        state.usage_ledger.status_bundle(&registry, &[], now);
    if let (Some(outcome), Some(obj)) = (flush_outcome, usage_ledger.as_object_mut()) {
        obj.insert("flush".to_owned(), outcome.to_json());
    }
    let alerts = observability::evaluate_alerts(
        &registry,
        Some(&state.usage_ledger),
        &[],
        &rate_limits,
        now,
    );
    let budgets = configured_budgets_json(&registry, &state.usage_ledger, now);
    let extensions = extensions_status_json(&registry);
    let (primary, upstreams) = state.health.snapshot(&state, &registry).await;
    let upstream = upstreams.first().cloned().map(|mut v| {
        v.as_object_mut().unwrap().remove("url");
        v
    });
    let history = state.history.lock().unwrap().clone();
    let storage = state.usage_ledger.storage_json().await;
    let body = json!({
        "ledger_storage": storage,
        "pid": std::process::id(),
        "process": process,
        "upstreams": upstreams,
        "current_upstream": history.current,
        "current_provider": history.current_provider,
        "gate": state.gate.as_ref().map(|rx| rx.borrow().mode),
        "failover_count": history.count,
        "failovers": history.events.iter().map(Arc::as_ref).collect::<Vec<_>>(),
        "version": env!("CARGO_PKG_VERSION"),
        "uptime_s": state.started.elapsed().as_secs(),
        "config": {
            "listen": state.listen.to_string(),
            "upstream": primary,
            "upstream_proxy": state.upstream_proxy.redacted_display(),
            "max_request_bytes": config.max_request_bytes,
            "max_task_requests": config.max_task_requests,
            "max_task_input_bytes": config.max_task_input_bytes,
            "body_room_wait_ms": config.body_room_wait_ms,
            "body_room_wait_eager_uploads": config.body_room_wait_eager_uploads,
            "duplicate_window_ms": config.duplicate_window_ms,
            "max_identical_requests": config.max_identical_requests,
            "max_attempts": config.max_attempts,
            "retries": config.retries,
        },
        "upstream": upstream,
        "latency": latency,
        "tasks": state.tasks.snapshot(config.max_task_requests.into(), config.max_task_input_bytes, privacy),
        "recent_requests": requests,
        "in_flight": in_flight,
        "in_flight_breakdown": in_flight_breakdown,
        "in_flight_requests": in_flight_requests,
        "renew_idle":state.config.renew_idle,
        "providers": status_providers_live(&registry, Some(&state.oauth)),
        "groups": registry.groups_public_json(),
        "profiles": registry.profiles_public_json(),
        "active_profile": registry.active_profile,
        "agent_routes": registry.agent_routes,
        "usage_ledger": usage_ledger,
        "usage_windows": usage_windows,
        "burn_rate": burn_rate,
        "rate_limits": rate_limits,
        "cooldowns": cooldowns,
        "slow_members": state.slow.snapshot(),
        "classifier_failures": state.classifier_failures.snapshot(),
        "alerts": alerts,
        "budgets": budgets,
        "extensions": extensions,
        "sessions": state.sessions.stats_json(),
        "privacy": state.privacy.stats_json(privacy.is_some()),
        "share": {
            "enabled": share_active,
            "require_key_local": require_local,
            "caller_keys": registry.caller_keys.len(),
        },
    });
    ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

#[derive(Debug, Deserialize, Default)]
pub struct QuotaQuery {
    pub window: Option<String>,
    pub format: Option<String>,
    pub offline: Option<bool>,
}

pub async fn quota_handler(
    State(state): State<Arc<Gateway>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(query): Query<QuotaQuery>,
) -> Response {
    let registry = state.registry.snapshot();
    if let Err(resp) = authorize_management(&state, &registry, peer, &headers, "/api/quota") {
        return resp;
    }
    let window = TimeWindow::from_query(query.window.as_deref());
    let now = crate::share::now_unix_ms();
    let snap = state.usage_ledger.window_snapshot(window, now);

    if query
        .format
        .as_deref()
        .is_some_and(|f| f.eq_ignore_ascii_case("csv"))
    {
        let privacy = state
            .privacy_enabled(&registry)
            .then_some(state.privacy.as_ref());
        let csv = ledger::export_csv_with_privacy(window, &snap, false, false, false, privacy);
        return (
            [
                (header::CONTENT_TYPE, "text/csv; charset=utf-8"),
                (header::CACHE_CONTROL, "no-store"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"magpie-rust-quota.csv\"",
                ),
            ],
            csv,
        )
            .into_response();
    }

    let upstream_quotas = if query.offline.unwrap_or(true) {
        Vec::new()
    } else {
        let reg_clone = (*registry).clone();
        tokio::task::spawn_blocking(move || crate::upstream_quota::fetch_all(&reg_clone))
            .await
            .unwrap_or_default()
    };
    let rate_limits = state.rate_limits.snapshot();
    let cooldowns = state.cooldowns.snapshot(&registry);
    let privacy = state
        .privacy_enabled(&registry)
        .then_some(state.privacy.as_ref());
    let (in_flight, in_flight_breakdown) = state.in_flight.snapshot();
    let in_flight_requests = state.in_flight.snapshot_entries(privacy);
    let burn_rate = state
        .usage_ledger
        .burn_rate(&registry, &upstream_quotas, now);
    let alerts = observability::evaluate_alerts(
        &registry,
        Some(&state.usage_ledger),
        &upstream_quotas,
        &rate_limits,
        now,
    );
    let by_auth = ledger::by_auth_breakdown(&registry, &snap);
    let budgets = configured_budgets_json(&registry, &state.usage_ledger, now);
    let oauth_providers: Vec<Value> = status_providers_live(&registry, Some(&state.oauth))
        .into_iter()
        .filter(|p| p["auth"].as_str() == Some("oauth"))
        .collect();
    let storage = state.usage_ledger.storage_json().await;
    let body = json!({
        "ledger_storage": storage,
        "window": window.as_str(),
        "totals": ledger::bucket_with_cache_metrics(&snap.totals),
        "by_provider": ledger::buckets_with_metrics(&snap.by_provider),
        "by_group": ledger::buckets_with_metrics(&snap.by_group),
        "by_agent": ledger::buckets_with_metrics(&snap.by_agent),
        "by_model": ledger::buckets_with_metrics(&snap.by_model),
        "by_client": ledger::buckets_with_metrics(&snap.by_client),
        "by_account": ledger::buckets_with_metrics(&snap.by_account),
        "by_auth": ledger::buckets_with_metrics(&by_auth),
        "by_target": ledger::buckets_with_metrics(&snap.by_target),
        "by_caller": ledger::buckets_with_metrics(&snap.by_caller),
        "cache": ledger::cache_summary_json(&snap.totals),
        "windows": state.usage_ledger.windows_summary_json(now),
        "burn_rate": burn_rate,
        "upstream_quotas": upstream_quotas,
        "rate_limits": rate_limits,
        "cooldowns": cooldowns,
        "in_flight": in_flight,
        "in_flight_breakdown": in_flight_breakdown,
        "in_flight_requests": in_flight_requests,
        "slow_members": state.slow.snapshot(),
        "budgets": budgets,
        "oauth_providers": oauth_providers,
        "alerts": alerts,
    });
    ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

#[derive(Debug, Deserialize, Default)]
pub struct EventsQuery {
    pub limit: Option<usize>,
    pub after: Option<u64>,
    pub errors_only: Option<bool>,
    pub stream: Option<bool>,
    pub follow: Option<bool>,
    pub live: Option<String>,
}

fn live_query_enabled(live: Option<&str>) -> bool {
    live.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

pub async fn recent_handler(
    State(state): State<Arc<Gateway>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(query): Query<EventsQuery>,
) -> Response {
    let registry = state.registry.snapshot();
    if let Err(resp) = authorize_management(&state, &registry, peer, &headers, "/api/recent") {
        return resp;
    }
    let limit = query.limit.unwrap_or(20);
    let errors_only = query.errors_only.unwrap_or(false);
    let (mut events, latest_seq) = state.requests.list(limit, query.after, errors_only);
    if state.privacy_enabled(&registry) {
        for entry in &mut events {
            entry.redact_for_display(&state.privacy);
        }
    }
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(json!({
            "events": events,
            "latest_seq": latest_seq,
            "capacity": RECENT,
        })),
    )
        .into_response()
}

pub async fn events_handler(
    State(state): State<Arc<Gateway>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(query): Query<EventsQuery>,
) -> Response {
    let registry = state.registry.snapshot();
    if let Err(resp) = authorize_management(&state, &registry, peer, &headers, "/api/events") {
        return resp;
    }
    let wants_sse = query.stream.unwrap_or(false)
        || query.follow.unwrap_or(false)
        || headers
            .get(header::ACCEPT)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.contains("text/event-stream"));
    let limit = query.limit.unwrap_or(20);
    let errors_only = query.errors_only.unwrap_or(false);
    if !wants_sse {
        let (mut events, latest_seq) = state.requests.list(limit, query.after, errors_only);
        if state.privacy_enabled(&registry) {
            for entry in &mut events {
                entry.redact_for_display(&state.privacy);
            }
        }
        return (
            [(header::CACHE_CONTROL, "no-store")],
            Json(json!({
                "events": events,
                "latest_seq": latest_seq,
                "capacity": RECENT,
            })),
        )
            .into_response();
    }

    let last_event = headers
        .get("last-event-id")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    let subscription = state.requests.subscribe(
        limit,
        query.after.unwrap_or_default(),
        last_event,
        errors_only,
    );
    let shutdown = state.shutdown.clone();
    let live_mode = live_query_enabled(query.live.as_deref());
    if live_mode {
        let stream = sse_live_stream(subscription, errors_only, Arc::clone(&state))
            .take_until(async move { shutdown.cancelled().await });
        return Sse::new(stream)
            .keep_alive(
                KeepAlive::new()
                    .interval(Duration::from_secs(15))
                    .text("keep-alive"),
            )
            .into_response();
    }
    let stream = sse_trace_stream(subscription, errors_only, Some(Arc::clone(&state)))
        .take_until(async move { shutdown.cancelled().await });
    Sse::new(stream)
        .keep_alive(
            KeepAlive::new()
                .interval(Duration::from_secs(15))
                .text("keep-alive"),
        )
        .into_response()
}

fn format_start_event(entry: &InFlightEntry) -> Value {
    json!({
        "id": entry.id,
        "client": entry.client,
        "agent": entry.agent,
        "request_model": entry.request_model,
        "provider": entry.provider,
        "routed_model": entry.routed_model,
        "group": entry.group,
        "stream": entry.stream,
        "started_unix_ms": entry.started_unix_ms,
    })
}

fn format_progress_event(entry: &InFlightEntry, now: u64) -> Value {
    let elapsed_ms = now.saturating_sub(entry.started_unix_ms);
    let toks = if entry.output_tokens > 0 {
        entry.output_tokens
    } else {
        entry.est_output_tokens
    };
    let elapsed_s = elapsed_ms as f64 / 1000.0;
    let tps = if entry.ttfb_ms.is_some() && elapsed_s > 0.05 && toks > 0 {
        ((toks as f64 / elapsed_s) * 10.0).round() / 10.0
    } else {
        0.0
    };
    json!({
        "id": entry.id,
        "client": entry.client,
        "agent": entry.agent,
        "request_model": entry.request_model,
        "provider": entry.provider,
        "routed_model": entry.routed_model,
        "group": entry.group,
        "stream": entry.stream,
        "started_unix_ms": entry.started_unix_ms,
        "bytes_out": entry.bytes_out,
        "output_tokens": entry.output_tokens,
        "est_output_tokens": entry.est_output_tokens,
        "elapsed_ms": elapsed_ms,
        "ttfb_ms": entry.ttfb_ms,
        "tps": tps,
    })
}

#[derive(PartialEq)]
struct ProgressKey {
    client: String,
    provider: String,
    agent: Option<String>,
    request_model: Option<String>,
    routed_model: Option<String>,
    group: Option<String>,
    stream: bool,
    bytes_out: u64,
    output_tokens: u64,
    est_output_tokens: u64,
    ttfb_bits: Option<u64>,
}

impl From<&InFlightEntry> for ProgressKey {
    fn from(e: &InFlightEntry) -> Self {
        Self {
            client: e.client.clone(),
            provider: e.provider.clone(),
            agent: e.agent.clone(),
            request_model: e.request_model.clone(),
            routed_model: e.routed_model.clone(),
            group: e.group.clone(),
            stream: e.stream,
            bytes_out: e.bytes_out,
            output_tokens: e.output_tokens,
            est_output_tokens: e.est_output_tokens,
            ttfb_bits: e.ttfb_ms.map(f64::to_bits),
        }
    }
}

fn sse_live_stream(
    subscription: TraceSubscription,
    errors_only: bool,
    state: Arc<Gateway>,
) -> impl Stream<Item = Result<Event, Infallible>> + Send + 'static {
    async_stream::stream! {
        let TraceSubscription { replay, mut live, mut after } = subscription;
        let mut live_start = state.in_flight.subscribe_live();
        let mut announced: HashSet<u64> = HashSet::new();
        let mut last_sent: HashMap<u64, ProgressKey> = HashMap::new();

        // 1. Replay completed traces first.
        for mut event in replay {
            if event.id <= after || (errors_only && !event.trace.is_error()) {
                continue;
            }
            if state.privacy_enabled(&state.registry.snapshot()) {
                event.trace.redact_for_display(&state.privacy);
            }
            if let Ok(data) = serde_json::to_string(&event.trace) {
                after = event.id;
                yield Ok(Event::default().event("request").id(event.id.to_string()).data(data));
            }
        }

        // 2. Emit currently in-flight requests so the live pulse appears immediately.
        {
            let reg = state.registry.snapshot();
            let privacy = state.privacy_enabled(&reg).then_some(state.privacy.as_ref());
            let entries = state.in_flight.snapshot_entries(privacy);
            let now = now_ms().min(u128::from(u64::MAX)) as u64;
            for entry in entries {
                announced.insert(entry.id);
                last_sent.insert(entry.id, ProgressKey::from(&entry));
                if let Ok(data) = serde_json::to_string(&format_start_event(&entry)) {
                    yield Ok(Event::default().event("start").data(data));
                }
                if let Ok(data) = serde_json::to_string(&format_progress_event(&entry, now)) {
                    yield Ok(Event::default().event("progress").data(data));
                }
            }
        }

        // 3. Multiplex completions, new starts, and 250 ms throttled progress diffs.
        let mut ticker = tokio::time::interval(Duration::from_millis(250));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                res = live.recv() => {
                    match res {
                        Ok(mut event) => {
                            if let Some(id) = event.trace.inflight_id {
                                announced.remove(&id);
                                last_sent.remove(&id);
                            }
                            if event.id <= after || (errors_only && !event.trace.is_error()) {
                                continue;
                            }
                            if state.privacy_enabled(&state.registry.snapshot()) {
                                event.trace.redact_for_display(&state.privacy);
                            }
                            if let Ok(data) = serde_json::to_string(&event.trace) {
                                after = event.id;
                                yield Ok(Event::default().event("request").id(event.id.to_string()).data(data));
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
                res = live_start.recv() => {
                    match res {
                        Ok(mut entry) => {
                            if announced.insert(entry.id) {
                                if state.privacy_enabled(&state.registry.snapshot()) {
                                    if let Some(rm) = entry.request_model.as_deref() {
                                        entry.request_model = Some(state.privacy.redact_display(rm));
                                    }
                                    if let Some(m) = entry.routed_model.as_deref() {
                                        entry.routed_model = Some(state.privacy.redact_display(m));
                                    }
                                }
                                last_sent.insert(entry.id, ProgressKey::from(&entry));
                                if let Ok(data) = serde_json::to_string(&format_start_event(&entry)) {
                                    yield Ok(Event::default().event("start").data(data));
                                }
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => {}
                    }
                }
                _ = ticker.tick() => {
                    let reg = state.registry.snapshot();
                    let privacy = state.privacy_enabled(&reg).then_some(state.privacy.as_ref());
                    let entries = state.in_flight.snapshot_entries(privacy);
                    let active_ids: HashSet<u64> = entries.iter().map(|e| e.id).collect();
                    announced.retain(|id| active_ids.contains(id));
                    last_sent.retain(|id, _| active_ids.contains(id));
                    let now = now_ms().min(u128::from(u64::MAX)) as u64;
                    for entry in entries {
                        if announced.insert(entry.id)
                            && let Ok(data) = serde_json::to_string(&format_start_event(&entry))
                        {
                            yield Ok(Event::default().event("start").data(data));
                        }
                        let key = ProgressKey::from(&entry);
                        let changed = last_sent.get(&entry.id) != Some(&key);
                        if changed {
                            last_sent.insert(entry.id, key);
                            if let Ok(data) = serde_json::to_string(&format_progress_event(&entry, now)) {
                                yield Ok(Event::default().event("progress").data(data));
                            }
                        }
                    }
                }
            }
        }
    }
}

fn sse_trace_stream(
    subscription: TraceSubscription,
    errors_only: bool,
    state: Option<Arc<Gateway>>,
) -> impl Stream<Item = Result<Event, Infallible>> + Send + 'static {
    async_stream::stream! {
        let TraceSubscription { replay, mut live, mut after } = subscription;
        let mut initial = replay.into_iter();
        loop {
            let mut event = match initial.next() {
                Some(event) => event,
                None => match live.recv().await {
                    Ok(event) => event,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                },
            };
            if event.id <= after || (errors_only && !event.trace.is_error()) {
                continue;
            }
            if let Some(gw) = state.as_ref()
                && gw.privacy_enabled(&gw.registry.snapshot())
            {
                event.trace.redact_for_display(&gw.privacy);
            }
            // Legacy SSE (`live=0` or omitted) stays byte-for-byte compatible with origin/main.
            event.trace.inflight_id = None;
            if let Ok(data) = serde_json::to_string(&event.trace) {
                after = event.id;
                yield Ok(Event::default().event("request").id(event.id.to_string()).data(data));
            }
        }
    }
}

pub const DASHBOARD_CSP: &str = "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; img-src 'self' data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

pub async fn dashboard_handler(
    State(state): State<Arc<Gateway>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    let registry = state.registry.snapshot();
    if let Err(resp) = authorize_management(&state, &registry, peer, &headers, "/dashboard") {
        return resp;
    }
    (
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::CONTENT_SECURITY_POLICY, DASHBOARD_CSP),
            (header::X_FRAME_OPTIONS, "DENY"),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        Html(crate::dashboard_html::DASHBOARD_HTML),
    )
        .into_response()
}

// ---------- CLI `magpie-rust tail` & Trace Line Formatting ----------

#[derive(Debug, Clone, Args)]
pub struct TailArgs {
    /// Number of recent requests to display initially (default 20, max 200 live or 1000 offline).
    #[arg(short = 'n', long = "lines", default_value_t = 20)]
    pub lines: usize,
    /// Follow live requests in real time via SSE (`/api/events`).
    #[arg(short = 'f', long)]
    pub follow: bool,
    /// Emit one JSON object per line (NDJSON).
    #[arg(long)]
    pub json: bool,
    /// Show only error, blocked, or incomplete-stream requests.
    #[arg(long)]
    pub errors_only: bool,
}

fn format_hms_utc(unix_ms: u128) -> String {
    let secs = (unix_ms / 1_000) % 86_400;
    let h = secs / 3_600;
    let m = (secs % 3_600) / 60;
    let s = secs % 60;
    format!("{h:02}:{m:02}:{s:02} UTC")
}

/// Formats a single trace JSON object as a compact, scannable terminal line.
pub fn format_trace_line(row: &Value) -> String {
    let ts = row["time_unix_ms"].as_u64().map(u128::from).unwrap_or(0);
    let time = format_hms_utc(ts);
    let client = row["client"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| row["agent"].as_str())
        .unwrap_or("Generic");
    let req_model = row["request_model"].as_str();
    let provider = row["provider"].as_str();
    let routed_model = row["routed_model"].as_str();
    let account = row["account"].as_str();
    let target = match (provider, routed_model) {
        (Some(p), Some(m)) => format!("{p}/{m}"),
        (Some(p), None) => p.to_owned(),
        _ => row["path"].as_str().unwrap_or("/").to_owned(),
    };
    let mut route_desc = match req_model {
        Some(rm) if routed_model != Some(rm) && rm != target => format!("{rm} -> {target}"),
        _ => target,
    };
    if let Some(account) = account {
        route_desc.push_str(&format!("({account})"));
    }
    let status = row["status"].as_u64().unwrap_or(0);
    let ttfb = row["ttfb_ms"].as_f64();
    let dur = row["duration_ms"].as_f64().unwrap_or(0.0);
    let timing = match ttfb {
        Some(t) if (dur - t).abs() >= 1.0 => format!("{t:.0}ms/{dur:.0}ms"),
        _ => format!("{dur:.0}ms"),
    };
    let in_t = row["input_tokens"].as_u64().unwrap_or(0);
    let out_t = row["output_tokens"].as_u64().unwrap_or(0);
    let cache_r = row["cache_read_tokens"].as_u64().unwrap_or(0);
    let cache_w = row["cache_write_tokens"].as_u64().unwrap_or(0);
    let cost = row["cost_usd"].as_f64().unwrap_or(0.0);
    let failover_from = row["failover_from"].as_str().filter(|s| !s.is_empty());
    let failover_reason = row["failover_reason"].as_str().filter(|s| !s.is_empty());
    let mut flags: Vec<String> = row["flags"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(|f| {
                    if f == "failover"
                        && let Some(from) = failover_from
                    {
                        match failover_reason {
                            Some(reason) => format!("failover:{from}({reason})"),
                            None => format!("failover:{from}"),
                        }
                    } else {
                        f.to_owned()
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    if let Some(reason) = row["reason"].as_str().filter(|s| !s.is_empty())
        && !flags.iter().any(|f| f == reason)
    {
        flags.push(reason.to_owned());
    }
    let flags_str = if flags.is_empty() {
        String::new()
    } else {
        format!("  [{}]", flags.join(","))
    };
    let tok_part = if in_t > 0 || out_t > 0 || cache_r > 0 || cache_w > 0 {
        if cache_r > 0 || cache_w > 0 {
            if cache_w > 0 {
                format!(
                    "  in:{} out:{} cache:{}/{}",
                    observability::format_tokens_short(in_t),
                    observability::format_tokens_short(out_t),
                    observability::format_tokens_short(cache_r),
                    observability::format_tokens_short(cache_w),
                )
            } else {
                format!(
                    "  in:{} out:{} cache:{}",
                    observability::format_tokens_short(in_t),
                    observability::format_tokens_short(out_t),
                    observability::format_tokens_short(cache_r),
                )
            }
        } else {
            format!(
                "  in:{} out:{}",
                observability::format_tokens_short(in_t),
                observability::format_tokens_short(out_t),
            )
        }
    } else {
        String::new()
    };
    let cost_part = if row["priced"] == false {
        "  Unpriced".to_owned()
    } else if cost > 0.0 {
        format!("  {}", pricing::format_usd(cost))
    } else {
        String::new()
    };
    format!(
        "{time}  {client:<11}  {route_desc:<34}  {status:>3}  {timing:>11}{tok_part}{cost_part}{flags_str}"
    )
}

fn emit_trace_value(row: &Value, as_json: bool) {
    let mut out = io::stdout().lock();
    if as_json {
        if let Ok(line) = serde_json::to_string(row) {
            let _ = writeln!(out, "{line}");
        }
    } else {
        let _ = writeln!(out, "{}", format_trace_line(row));
    }
    let _ = out.flush();
}

pub fn run_tail(args: TailArgs) -> Result<(), String> {
    let limit = args.lines.clamp(1, RECENT);
    let probe_addr = ledger::local_gateway_probe_addr();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;

    if let Some(addr) = probe_addr {
        let res = rt.block_on(async {
            if args.follow {
                let client = reqwest::Client::builder()
                    .no_proxy()
                    .redirect(reqwest::redirect::Policy::none())
                    .connect_timeout(Duration::from_secs(3))
                    .build()
                    .map_err(|e| e.to_string())?;
                let url = format!(
                    "http://{addr}/api/events?stream=true&limit={limit}&errors_only={}",
                    args.errors_only
                );
                let resp = client
                    .get(&url)
                    .header(header::ACCEPT, "text/event-stream")
                    .send()
                    .await
                    .map_err(|_| {
                        format!(
                            "gateway is not reachable at http://{addr}. Start it with `magpie-rust up`."
                        )
                    })?;
                if !resp.status().is_success() {
                    return Err(format!(
                        "/api/events returned HTTP {} (if LAN sharing requires a local key, query with a caller key)",
                        resp.status().as_u16()
                    ));
                }
                let mut stream = resp.bytes_stream();
                let mut buf = String::new();
                while let Some(item) = stream.next().await {
                    let chunk = item.map_err(|e| e.to_string())?;
                    buf.push_str(&String::from_utf8_lossy(&chunk));
                    while let Some(pos) = buf.find("\n\n") {
                        let block = buf[..pos].to_owned();
                        buf.drain(..pos + 2);
                        for line in block.lines() {
                            if let Some(data) = line.strip_prefix("data:")
                                && let Ok(val) = serde_json::from_str::<Value>(data.trim())
                            {
                                emit_trace_value(&val, args.json);
                            }
                        }
                    }
                }
                Ok::<bool, String>(true)
            } else {
                let client = reqwest::Client::builder()
                    .no_proxy()
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(Duration::from_millis(800))
                    .build()
                    .map_err(|e| e.to_string())?;
                let url = format!(
                    "http://{addr}/api/events?limit={limit}&errors_only={}",
                    args.errors_only
                );
                let Ok(resp) = client.get(&url).send().await else {
                    return Ok(false);
                };
                if !resp.status().is_success() {
                    return Ok(false);
                }
                let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
                let body: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                if let Some(events) = body["events"].as_array() {
                    if events.is_empty() && !args.json {
                        println!("No recent requests recorded.");
                    } else {
                        for row in events {
                            emit_trace_value(row, args.json);
                        }
                    }
                    return Ok(true);
                }
                Ok(false)
            }
        })?;
        if res {
            return Ok(());
        }
    }

    if args.follow {
        return Err(
            "gateway is not running. Start it with `magpie-rust up` before using `magpie-rust tail -f`."
                .into(),
        );
    }

    // Offline fallback: read recent persisted usage events from usage.jsonl.
    let jsonl = ledger::ledger_dir().map(|d| d.join("usage.jsonl"));
    let events = jsonl
        .as_deref()
        .map(|p| ledger::load_recent_usage_events(p, args.lines.clamp(1, 1000)))
        .unwrap_or_default();
    let filtered: Vec<_> = events
        .into_iter()
        .filter(|e| !args.errors_only || e.status >= 400 || e.failed)
        .collect();
    if filtered.is_empty() {
        if !args.json {
            println!("No recent requests recorded (gateway stopped).");
        }
        return Ok(());
    }
    for ev in filtered {
        let mut flags = Vec::new();
        if ev.failover {
            flags.push("failover");
        }
        let val = json!({
            "time_unix_ms": ev.time_unix_ms,
            "client": if ev.client.is_empty() { observability::normalize_client(&ev.agent, None) } else { ev.client.as_str() },
            "agent": ev.agent,
            "path": ev.route,
            "request_model": ev.request_model,
            "provider": ev.provider,
            "routed_model": ev.model,
            "account": ev.account,
            "status": ev.status,
            "ttfb_ms": ev.ttfb_ms,
            "duration_ms": ev.duration_ms.unwrap_or(0.0),
            "input_tokens": ev.input_tokens,
            "output_tokens": ev.output_tokens,
            "cache_read_tokens": ev.cache_read_tokens,
            "cache_write_tokens": ev.cache_write_tokens,
            "cost_usd": ev.cost_usd,
            "priced": ev.priced,
            "flags": flags,
        });
        emit_trace_value(&val, args.json);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderMap, HeaderValue, header};

    #[tokio::test]
    async fn slow_refresh_preserves_failure_until_recovery() {
        let url = Url::parse("http://mock.invalid").unwrap();
        let failure = json!({"reachable":false,"checked_unix_ms":42,"target":"mock.invalid:80","error":"timeout"});
        let (first, cold) = tokio::sync::oneshot::channel();
        let mut probe = Probe::start(&url, None, async move { cold.await.unwrap() });
        let deadline = || tokio::time::Instant::now() + Duration::from_millis(150);
        let settled = || tokio::time::Instant::now() + Duration::from_secs(5);
        assert_eq!(
            Probe::sample(probe.reading.clone(), deadline()).await,
            json!({"reachable":null})
        );
        first.send(failure.clone()).unwrap();
        assert_eq!(
            Probe::sample(probe.reading.clone(), settled()).await,
            failure
        );
        let at = probe.reading.borrow().last.as_ref().unwrap().0;
        // Hold the replacement connection past two management deadlines.
        let (release, blocked) = tokio::sync::oneshot::channel();
        probe.refresh(at + Duration::from_secs(1), false, |_| async move {
            blocked.await.unwrap()
        });
        assert!(probe.reading.borrow().pending);
        for _ in 0..2 {
            assert_eq!(
                Probe::sample(probe.reading.clone(), deadline()).await,
                failure
            );
            assert!(probe.reading.borrow().pending);
        }
        let recovered = json!({"reachable":true,"checked_unix_ms":99});
        release.send(recovered.clone()).unwrap();
        assert_eq!(
            Probe::sample(probe.reading.clone(), settled()).await,
            recovered
        );
    }

    #[test]
    fn only_loopback_host_names_pass() {
        let check = |host: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(header::HOST, HeaderValue::from_str(host).unwrap());
            loopback_host(&headers)
        };
        for ok in [
            "127.0.0.1:8787",
            "localhost",
            "LOCALHOST:1",
            "[::1]:8787",
            "127.1.2.3",
        ] {
            assert!(check(ok), "{ok}");
        }
        for bad in [
            "evil.example",
            "evil.example:8787",
            "10.0.0.1:8787",
            "[2001:db8::1]:80",
            "localhost.evil",
        ] {
            assert!(!check(bad), "{bad}");
        }
    }

    #[test]
    fn ring_buffer_caps_at_200_and_updates_completion_in_place() {
        let recent = Recent::default();
        for i in 0..215u64 {
            let seq = recent.push_trace(
                TraceStart {
                    inflight_id: None,
                    method: "POST".into(),
                    path: "/v1/messages".into(),
                    client: "Claude Code".into(),
                    agent: "claude".into(),
                    request_model: Some("claude-sonnet-4-6".into()),
                    provider: Some("anthropic".into()),
                    routed_model: Some("claude-sonnet-4-6".into()),
                    account: Some("key1/2".into()),
                    group: None,
                    status: if i % 10 == 0 { 429 } else { 200 },
                    ttfb_ms: 42.0,
                    reason: None,
                    task: None,
                    failover_from: None,
                    failover_reason: None,
                    flags: if i == 214 {
                        vec!["failover".into()]
                    } else {
                        vec![]
                    },
                },
                false,
            );
            recent.complete_trace(
                seq,
                TraceCompletion {
                    duration_ms: 150.0,
                    input_tokens: 1000,
                    output_tokens: 200,
                    cache_read_tokens: 800,
                    cache_write_tokens: 0,
                    cost_usd: 0.005,
                    priced: true,
                    cache_saved_usd: 0.002,
                    wrapped_error: false,
                    incomplete_stream: i == 213,
                },
            );
        }
        let (all, latest) = recent.list(RECENT, None, false);
        assert_eq!(all.len(), RECENT);
        assert_eq!(latest, 215);
        assert_eq!(all.first().unwrap().seq, 16);
        assert_eq!(all.last().unwrap().duration_ms, 150.0);
        assert!(all.last().unwrap().flags.contains(&"failover".to_owned()));

        let (errs, _) = recent.list(RECENT, None, true);
        assert!(
            errs.iter()
                .any(|e| e.seq == 214 && e.flags.contains(&"incomplete_stream".to_owned()))
        );
        assert!(errs.iter().all(|e| e.is_error()));
    }
    fn pending_trace(recent: &Recent) -> u64 {
        recent.push_trace(
            TraceStart {
                inflight_id: None,
                method: "POST".into(),
                path: "/v1/messages".into(),
                client: "claude".into(),
                agent: "claude".into(),
                request_model: None,
                provider: None,
                routed_model: None,
                account: None,
                group: None,
                status: 200,
                ttfb_ms: 10.0,
                reason: None,
                task: None,
                failover_from: None,
                failover_reason: None,
                flags: Vec::new(),
            },
            false,
        )
    }

    #[test]
    fn in_flight_counts_pending_traces_and_returns_to_zero_on_completion() {
        let recent = Recent::default();
        assert_eq!(recent.in_flight(), 0);
        let first = pending_trace(&recent);
        let second = pending_trace(&recent);
        assert_eq!(recent.in_flight(), 2);
        finish(&recent, first);
        assert_eq!(recent.in_flight(), 1);
        finish(&recent, second);
        assert_eq!(recent.in_flight(), 0);
    }

    #[test]
    fn in_flight_breakdown_is_safe_and_tracks_provider_and_client() {
        let recent = Recent::default();
        let seq = recent.push_trace(
            TraceStart {
                inflight_id: None,
                method: "POST".into(),
                path: "/v1/chat/completions".into(),
                client: "Codex".into(),
                agent: "codex".into(),
                request_model: Some("model".into()),
                provider: Some("provider-a".into()),
                routed_model: Some("model".into()),
                account: Some("acct".into()),
                group: Some("group".into()),
                status: 200,
                ttfb_ms: 1.0,
                reason: None,
                task: None,
                failover_from: None,
                failover_reason: None,
                flags: Vec::new(),
            },
            false,
        );
        let breakdown = recent.in_flight_breakdown();
        assert_eq!(breakdown["by_provider"]["provider-a"], 1);
        assert_eq!(breakdown["by_client"]["Codex"], 1);
        assert!(!breakdown.to_string().contains("acct"));
        finish(&recent, seq);
        assert_eq!(recent.in_flight_breakdown()["by_provider"], json!({}));

        // InFlightTracker live entries: bytes_out/tokens grow monotonically and clear on drop,
        // and privacy redaction applies to request_model while keeping fields display-safe.
        let tracker = Arc::new(InFlightTracker::default());
        let guard = tracker.enter("routing", "Generic");
        guard.set_client_agent("Claude Code", "claude");
        guard.set_provider("anthropic-main");
        guard.set_route(
            Some("claude-opus-5-5"),
            Some("claude-opus-5-5"),
            Some("opus-pool"),
            Some(true),
        );
        // Metadata-only frame (has_content = false) records bytes_out only: no TTFT, no tokens.
        guard.record_output(113, Some(1), 0, false, 1.4);
        let meta_only = tracker.snapshot_entries(None);
        assert_eq!(meta_only.len(), 1);
        assert_eq!(meta_only[0].bytes_out, 113);
        assert_eq!(meta_only[0].est_output_tokens, 0);
        assert_eq!(meta_only[0].output_tokens, 0);
        assert_eq!(meta_only[0].ttfb_ms, None);

        // First real content delta locks TTFT and begins counting tokens.
        guard.record_output(120, None, 30, true, 1850.5);
        let first = tracker.snapshot_entries(None);
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].id, guard.id());
        assert_eq!(first[0].bytes_out, 233);
        assert_eq!(first[0].est_output_tokens, 30);
        assert_eq!(first[0].output_tokens, 0);
        assert_eq!(first[0].ttfb_ms, Some(1850.5));
        assert_eq!(first[0].group.as_deref(), Some("opus-pool"));
        assert!(first[0].stream);

        guard.record_output(240, Some(95), 60, true, 2100.0);
        let second = tracker.snapshot_entries(None);
        assert_eq!(second[0].bytes_out, 473);
        assert_eq!(second[0].est_output_tokens, 90);
        assert_eq!(second[0].output_tokens, 95);
        // TTFB stays locked to the first content chunk.
        assert_eq!(second[0].ttfb_ms, Some(1850.5));

        let vault = crate::privacy::PrivacyVault::new();
        let _ = vault.redact_display("secret@example.com");
        let guard_priv = tracker.enter("openai", "Codex");
        guard_priv.set_route(Some("user secret@example.com"), None, None, Some(false));
        let redacted = tracker.snapshot_entries(Some(&vault));
        let entry = redacted.iter().find(|e| e.id == guard_priv.id()).unwrap();
        assert!(
            !entry
                .request_model
                .as_deref()
                .unwrap_or_default()
                .contains("secret@example.com")
        );
        drop(guard_priv);
        drop(guard);
        assert!(tracker.snapshot_entries(None).is_empty());
        assert!(!live_query_enabled(None));
        assert!(!live_query_enabled(Some("0")));
        assert!(!live_query_enabled(Some("false")));
        assert!(live_query_enabled(Some("1")));
        assert!(live_query_enabled(Some("true")));
    }

    fn finish(recent: &Recent, seq: u64) {
        recent.complete_trace(
            seq,
            TraceCompletion {
                duration_ms: 20.0,
                input_tokens: 15,
                output_tokens: 5,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                cost_usd: 0.0,
                priced: true,
                cache_saved_usd: 0.0,
                wrapped_error: false,
                incomplete_stream: false,
            },
        );
    }

    async fn read_trace_events(subscription: TraceSubscription) -> Vec<(u64, u64)> {
        let body = Sse::new(sse_trace_stream(subscription, false, None))
            .into_response()
            .into_body();
        let bytes = axum::body::to_bytes(body, 1024 * 1024).await.unwrap();
        let wire = std::str::from_utf8(&bytes).unwrap();
        wire.split("\n\n")
            .filter(|block| !block.is_empty())
            .map(|block| {
                let id = block
                    .lines()
                    .find_map(|line| line.strip_prefix("id: "))
                    .unwrap()
                    .parse()
                    .unwrap();
                let data = block
                    .lines()
                    .find_map(|line| line.strip_prefix("data: "))
                    .unwrap();
                let trace: TraceEntry = serde_json::from_str(data).unwrap();
                assert_eq!(trace.input_tokens, 15);
                (id, trace.seq)
            })
            .collect()
    }

    #[tokio::test]
    async fn trace_stream_filters_live_events_through_explicit_cursor() {
        let recent = Recent::default();
        let subscription = recent.subscribe(20, 100, None, false);
        for _ in 0..101 {
            finish(&recent, pending_trace(&recent));
        }
        drop(recent);
        assert_eq!(read_trace_events(subscription).await, [(101, 101)]);
    }

    #[tokio::test]
    async fn trace_stream_cursors_increase_when_requests_complete_out_of_order() {
        let recent = Recent::default();
        let subscription = recent.subscribe(20, 0, None, false);
        let slow = pending_trace(&recent);
        let fast = pending_trace(&recent);
        finish(&recent, fast);
        finish(&recent, slow);
        drop(recent);
        assert_eq!(
            read_trace_events(subscription).await,
            [(1, fast), (2, slow)]
        );
    }

    #[tokio::test]
    async fn trace_stream_replay_and_live_handoff_emit_each_completion_once() {
        let recent = Recent::default();
        let slow = pending_trace(&recent);
        let fast = pending_trace(&recent);
        finish(&recent, fast);
        let subscription = recent.subscribe(20, 0, None, false);
        finish(&recent, slow);
        // A later subscriber must see the same cursors in publication order.
        let later = recent.subscribe(20, 0, None, false);
        let resumed = recent.subscribe(20, 0, Some(1), false);
        drop(recent);
        let expected = [(1, fast), (2, slow)];
        assert_eq!(read_trace_events(subscription).await, expected);
        assert_eq!(read_trace_events(later).await, expected);
        assert_eq!(read_trace_events(resumed).await, [(2, slow)]);
    }

    #[tokio::test]
    async fn slow_trace_survives_completed_ring_rollover() {
        let recent = Recent::default();
        let slow = pending_trace(&recent);
        for _ in 0..204 {
            finish(&recent, pending_trace(&recent));
        }
        let subscription = recent.subscribe(20, 204, None, false);
        let fast = pending_trace(&recent);
        finish(&recent, fast);
        finish(&recent, slow);

        let (rows, latest) = recent.list(RECENT, None, false);
        assert_eq!(rows.len(), RECENT);
        assert_eq!(latest, fast);
        assert!(
            rows.iter()
                .any(|entry| entry.seq == slow && entry.input_tokens == 15)
        );
        // The slow trace consumes one completed slot and evicts the oldest completion.
        assert!(!rows.iter().any(|entry| entry.seq <= 7 && entry.seq != slow));
        drop(recent);
        assert_eq!(
            read_trace_events(subscription).await,
            [(205, fast), (206, slow)]
        );
    }

    #[tokio::test]
    async fn legacy_sse_stream_omits_inflight_id_for_byte_compatibility() {
        let recent = Recent::default();
        let seq = recent.push_trace(
            TraceStart {
                inflight_id: Some(77),
                method: "POST".into(),
                path: "/v1/messages".into(),
                client: "Claude Code".into(),
                agent: "claude".into(),
                request_model: Some("claude-opus-5-5".into()),
                provider: Some("anthropic".into()),
                routed_model: Some("claude-opus-5-5".into()),
                account: None,
                group: None,
                status: 200,
                ttfb_ms: 12.0,
                reason: None,
                task: None,
                failover_from: None,
                failover_reason: None,
                flags: Vec::new(),
            },
            false,
        );
        finish(&recent, seq);
        let subscription = recent.subscribe(20, 0, None, false);
        drop(recent);
        let body = Sse::new(sse_trace_stream(subscription, false, None))
            .into_response()
            .into_body();
        let bytes = axum::body::to_bytes(body, 1024 * 1024).await.unwrap();
        let wire = std::str::from_utf8(&bytes).unwrap();
        assert!(
            !wire.contains("inflight_id"),
            "legacy SSE must omit inflight_id: {wire}"
        );
        assert!(
            wire.contains("data: {\"seq\":1,\"time_unix_ms\":"),
            "legacy SSE payload order must match origin/main: {wire}"
        );
    }
}
