//! Persistent usage & quota ledger across providers, routing groups, and agents.
//!
//! Records every forwarded attempt and final response into:
//! - `<config_dir>/usage.jsonl`: active JSONL tail with optional compressed history pointer (never includes prompts or keys)
//! - `<config_dir>/usage-state.json`: aggregated counters for fast `quota` & `/api/status` queries

use std::{
    collections::{BTreeMap, VecDeque},
    fs::{self, OpenOptions},
    io::{self, IsTerminal, Read, Seek, SeekFrom, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};

#[cfg(test)]
mod bench;
mod rotation;
use clap::{Args, ValueEnum};
pub(crate) use rotation::{PAGE_BAD, page_events};
#[cfg(test)]
pub(crate) use rotation::{PAGE_BYTES, PAGE_LARGE};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    observability::{self, AlertSeverity, CooldownStatus, QuotaAlert, RateLimitWindow},
    pricing, setup,
    upstream_quota::UpstreamQuotaResult,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TimeWindow {
    Today,
    Days7,
    Days30,
    #[default]
    All,
}

impl TimeWindow {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Today => "today",
            Self::Days7 => "7d",
            Self::Days30 => "30d",
            Self::All => "all",
        }
    }

    pub fn from_query(raw: Option<&str>) -> Self {
        match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("today" | "1d") => Self::Today,
            Some("7d" | "week") => Self::Days7,
            Some("30d" | "month") => Self::Days30,
            _ => Self::All,
        }
    }

    pub fn since_ms(self, now_ms: u128) -> Option<u128> {
        match self {
            Self::Today => Some(crate::share::utc_day_window(now_ms).0),
            Self::Days7 => Some(now_ms.saturating_sub(7 * 86_400 * 1_000)),
            Self::Days30 => Some(now_ms.saturating_sub(30 * 86_400 * 1_000)),
            Self::All => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ExportFormat {
    Csv,
    Json,
}

#[derive(Debug, Clone, Args, Default)]
pub struct QuotaArgs {
    /// Print machine-readable JSON (backward-compatible with additive observability fields).
    #[arg(long)]
    pub json: bool,
    /// Clear the persisted local usage ledger.
    #[arg(long)]
    pub reset: bool,
    /// Skip live upstream quotaGroup queries and show only local usage + cached headers.
    #[arg(long, alias = "no-upstream")]
    pub offline: bool,
    /// Explicitly query the installed official Antigravity CLI for account quota.
    #[arg(long = "antigravity-usage", conflicts_with_all = ["watch", "offline"])]
    pub antigravity_usage: bool,
    /// Filter ledger to today (since 00:00 UTC).
    #[arg(long, conflicts_with_all = ["days_7", "days_30"])]
    pub today: bool,
    /// Filter ledger to the last 7 days.
    #[arg(long = "7d", conflicts_with_all = ["today", "days_30"])]
    pub days_7: bool,
    /// Filter ledger to the last 30 days.
    #[arg(long = "30d", conflicts_with_all = ["today", "days_7"])]
    pub days_30: bool,
    /// Emphasize / export breakdown by model.
    #[arg(long)]
    pub by_model: bool,
    /// Emphasize / export breakdown by client (Claude Code / Codex / OpenCode / Gemini / Generic).
    #[arg(long)]
    pub by_client: bool,
    /// Emphasize / export breakdown by provider/account slot.
    #[arg(long)]
    pub by_account: bool,
    /// Export usage report as `csv` or `json` (for billing/reimbursement).
    #[arg(long, value_enum)]
    pub export: Option<ExportFormat>,
    /// Live in-place terminal monitoring dashboard refreshing every `--interval` seconds.
    #[arg(long)]
    pub watch: bool,
    /// Refresh interval in seconds for `--watch` (default 2s, minimum 0.5s).
    #[arg(long, default_value_t = 2.0)]
    pub interval: f64,
    /// Stop `--watch` after N refreshes (hidden, primarily for automated testing).
    #[arg(long, hide = true)]
    pub iterations: Option<u32>,
}

impl QuotaArgs {
    pub fn window(&self) -> TimeWindow {
        if self.today {
            TimeWindow::Today
        } else if self.days_7 {
            TimeWindow::Days7
        } else if self.days_30 {
            TimeWindow::Days30
        } else {
            TimeWindow::All
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Bucket {
    pub requests: u64,
    pub success: u64,
    pub errors: u64,
    pub status_429: u64,
    pub status_503: u64,
    pub failovers: u64,
    // Old rows carry neither flag and cannot establish a measured zero.
    #[serde(default)]
    pub failed_usage_unknown: u64,
    #[serde(default)]
    pub failed_usage_zero: u64,
    pub input_tokens: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub embedding_input_tokens: u64,
    pub output_tokens: u64,
    #[serde(default)]
    pub cache_read_tokens: u64,
    #[serde(default)]
    pub cache_write_tokens: u64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cache_write_1h_tokens: u64,
    pub estimated_input_tokens: u64,
    pub estimated_output_tokens: u64,
    #[serde(default)]
    pub estimated_requests: u64,
    #[serde(default)]
    pub estimated: bool,
    pub input_bytes: u64,
    pub output_bytes: u64,
    #[serde(default)]
    pub cost_usd: f64,
    #[serde(default)]
    pub cache_saved_usd: f64,
    #[serde(default)]
    pub unpriced_requests: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_unix_ms: Option<u128>,
}

impl Bucket {
    pub fn client_requests(&self) -> u64 {
        self.requests.saturating_sub(self.failovers)
    }

    pub fn display_cost(&self) -> String {
        if self.unpriced_requests == 0 {
            pricing::format_usd(self.cost_usd)
        } else if self.cost_usd == 0.0 {
            "Unpriced".to_owned()
        } else {
            format!("{} + Unpriced", pricing::format_usd(self.cost_usd))
        }
    }

    pub fn cache_hit_rate_pct(&self) -> f64 {
        let eligible = self
            .input_tokens
            .saturating_sub(self.embedding_input_tokens);
        if eligible == 0 {
            return 0.0;
        }
        let pct = (self.cache_read_tokens as f64 / eligible as f64) * 100.0;
        ((pct.clamp(0.0, 100.0)) * 10.0).round() / 10.0
    }

    pub fn total_tokens(&self) -> u64 {
        self.input_tokens.saturating_add(self.output_tokens)
    }

    pub(crate) fn apply_event(&mut self, record: &impl EventView) {
        let (ev, hour) = record.parts();
        self.requests = self.requests.saturating_add(1);
        if (200..300).contains(&ev.status) && !ev.failed {
            self.success = self.success.saturating_add(1);
        } else {
            self.errors = self.errors.saturating_add(1);
            if !record.usage_complete() {
                self.failed_usage_unknown = self.failed_usage_unknown.saturating_add(1);
            } else if ev.input_tokens == 0
                && ev.output_tokens == 0
                && ev.reported_total_tokens.unwrap_or(0) == 0
            {
                self.failed_usage_zero = self.failed_usage_zero.saturating_add(1);
            }
        }
        if ev.status == 429 {
            self.status_429 = self.status_429.saturating_add(1);
        }
        if ev.status == 503 {
            self.status_503 = self.status_503.saturating_add(1);
        }
        if ev.failover {
            self.failovers = self.failovers.saturating_add(1);
        }
        self.input_tokens = self.input_tokens.saturating_add(ev.input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(ev.output_tokens);
        if ev.route == "/v1/embeddings" {
            self.embedding_input_tokens =
                self.embedding_input_tokens.saturating_add(ev.input_tokens);
        } else {
            self.cache_read_tokens = self.cache_read_tokens.saturating_add(ev.cache_read_tokens);
        }
        self.cache_write_tokens = self
            .cache_write_tokens
            .saturating_add(ev.cache_write_tokens);
        self.cache_write_1h_tokens = self
            .cache_write_1h_tokens
            .saturating_add(hour.min(ev.cache_write_tokens));
        self.estimated_input_tokens = self
            .estimated_input_tokens
            .saturating_add(ev.estimated_input_tokens);
        self.estimated_output_tokens = self
            .estimated_output_tokens
            .saturating_add(ev.estimated_output_tokens);
        if ev.estimated || ev.estimated_input_tokens > 0 || ev.estimated_output_tokens > 0 {
            self.estimated_requests = self.estimated_requests.saturating_add(1);
            self.estimated = true;
        }
        self.input_bytes = self.input_bytes.saturating_add(ev.input_bytes);
        self.output_bytes = self.output_bytes.saturating_add(ev.output_bytes);
        self.cost_usd += ev.cost_usd;
        self.cache_saved_usd += ev.cache_saved_usd;
        if ev.is_unpriced_usage() {
            self.unpriced_requests = self.unpriced_requests.saturating_add(1);
        }
        self.last_seen_unix_ms = Some(ev.time_unix_ms);
    }

    fn merge_from(&mut self, other: &Bucket) {
        self.requests = self.requests.saturating_add(other.requests);
        self.success = self.success.saturating_add(other.success);
        self.errors = self.errors.saturating_add(other.errors);
        self.status_429 = self.status_429.saturating_add(other.status_429);
        self.status_503 = self.status_503.saturating_add(other.status_503);
        self.failovers = self.failovers.saturating_add(other.failovers);
        self.failed_usage_unknown = self
            .failed_usage_unknown
            .saturating_add(other.failed_usage_unknown);
        self.failed_usage_zero = self
            .failed_usage_zero
            .saturating_add(other.failed_usage_zero);
        self.input_tokens = self.input_tokens.saturating_add(other.input_tokens);
        self.embedding_input_tokens = self
            .embedding_input_tokens
            .saturating_add(other.embedding_input_tokens);
        self.output_tokens = self.output_tokens.saturating_add(other.output_tokens);
        self.cache_read_tokens = self
            .cache_read_tokens
            .saturating_add(other.cache_read_tokens);
        self.cache_write_tokens = self
            .cache_write_tokens
            .saturating_add(other.cache_write_tokens);
        self.cache_write_1h_tokens = self
            .cache_write_1h_tokens
            .saturating_add(other.cache_write_1h_tokens.min(other.cache_write_tokens));
        self.estimated_input_tokens = self
            .estimated_input_tokens
            .saturating_add(other.estimated_input_tokens);
        self.estimated_output_tokens = self
            .estimated_output_tokens
            .saturating_add(other.estimated_output_tokens);
        self.estimated_requests = self
            .estimated_requests
            .saturating_add(other.estimated_requests);
        self.estimated |= other.estimated;
        self.input_bytes = self.input_bytes.saturating_add(other.input_bytes);
        self.output_bytes = self.output_bytes.saturating_add(other.output_bytes);
        self.cost_usd += other.cost_usd;
        self.cache_saved_usd += other.cache_saved_usd;
        self.unpriced_requests = self
            .unpriced_requests
            .saturating_add(other.unpriced_requests);
        self.last_seen_unix_ms = match (self.last_seen_unix_ms, other.last_seen_unix_ms) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LedgerSnapshot {
    pub totals: Bucket,
    pub by_provider: BTreeMap<String, Bucket>,
    pub by_group: BTreeMap<String, Bucket>,
    pub by_agent: BTreeMap<String, Bucket>,
    #[serde(default)]
    pub by_model: BTreeMap<String, Bucket>,
    #[serde(default)]
    pub by_client: BTreeMap<String, Bucket>,
    #[serde(default)]
    pub by_account: BTreeMap<String, Bucket>,
    #[serde(default)]
    pub by_target: BTreeMap<String, Bucket>,
    #[serde(default)]
    pub by_caller: BTreeMap<String, Bucket>,
    /// Byte length of `usage.jsonl` when this snapshot was persisted, allowing
    /// O(1) exact staleness detection after a crash even within the same mtime tick.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) jsonl_bytes: Option<u64>,
}

fn apply_to_map(map: &mut BTreeMap<String, Bucket>, key: &str, record: &impl EventView) {
    if let Some(bucket) = map.get_mut(key) {
        bucket.apply_event(record);
    } else {
        let mut bucket = Bucket::default();
        bucket.apply_event(record);
        map.insert(key.to_owned(), bucket);
    }
}

fn apply_formatted_key(
    map: &mut BTreeMap<String, Bucket>,
    prefix: &str,
    sep: &str,
    suffix: &str,
    trail: &str,
    record: &impl EventView,
) {
    let total = prefix.len() + sep.len() + suffix.len() + trail.len();
    if total <= 256 {
        let mut stack = [0u8; 256];
        let mut off = 0usize;
        for part in [prefix, sep, suffix, trail] {
            let b = part.as_bytes();
            stack[off..off + b.len()].copy_from_slice(b);
            off += b.len();
        }
        // SAFETY: all four parts are valid UTF-8 strings.
        let key = std::str::from_utf8(&stack[..off]).expect("valid utf-8 key");
        apply_to_map(map, key, record);
    } else {
        let mut key = String::with_capacity(total);
        key.push_str(prefix);
        key.push_str(sep);
        key.push_str(suffix);
        key.push_str(trail);
        if let Some(bucket) = map.get_mut(&key) {
            bucket.apply_event(record);
        } else {
            let mut bucket = Bucket::default();
            bucket.apply_event(record);
            map.insert(key, bucket);
        }
    }
}

impl LedgerSnapshot {
    fn merge_from(&mut self, other: &Self) {
        self.totals.merge_from(&other.totals);
        for (dest, source) in [
            (&mut self.by_provider, &other.by_provider),
            (&mut self.by_group, &other.by_group),
            (&mut self.by_agent, &other.by_agent),
            (&mut self.by_model, &other.by_model),
            (&mut self.by_client, &other.by_client),
            (&mut self.by_account, &other.by_account),
            (&mut self.by_target, &other.by_target),
            (&mut self.by_caller, &other.by_caller),
        ] {
            for (key, bucket) in source {
                dest.entry(key.clone()).or_default().merge_from(bucket);
            }
        }
    }

    pub fn apply(&mut self, record: &impl EventView) {
        let (ev, _) = record.parts();
        self.totals.apply_event(record);
        if !ev.provider.is_empty() {
            apply_to_map(&mut self.by_provider, &ev.provider, record);
            match ev.account.as_deref().filter(|s| !s.is_empty()) {
                Some(acct) => {
                    apply_formatted_key(
                        &mut self.by_account,
                        &ev.provider,
                        " (",
                        acct,
                        ")",
                        record,
                    );
                }
                None => apply_to_map(&mut self.by_account, &ev.provider, record),
            }
            if let Some(model) = ev.model.as_deref().filter(|s| !s.is_empty()) {
                apply_formatted_key(&mut self.by_target, &ev.provider, "/", model, "", record);
            }
        }
        if let Some(model) = ev.model.as_deref().filter(|s| !s.is_empty()) {
            apply_to_map(&mut self.by_model, model, record);
        }
        if let Some(group) = ev.group.as_deref().filter(|s| !s.is_empty()) {
            apply_to_map(&mut self.by_group, group, record);
        }
        if !ev.agent.is_empty() {
            apply_to_map(&mut self.by_agent, &ev.agent, record);
        }
        let client_label = if ev.client.is_empty() {
            observability::normalize_client(&ev.agent, None)
        } else {
            ev.client.as_str()
        };
        apply_to_map(&mut self.by_client, client_label, record);
        if let Some(caller) = ev.caller.as_deref().filter(|s| !s.is_empty()) {
            apply_to_map(&mut self.by_caller, caller, record);
        }
    }
}

// A disconnected stream may contain provisional counters. Preserve the
// evidence without turning them into a final charge or a task estimate.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct ObservedUsage {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    total_tokens: Option<u64>,
    cache_read_tokens: Option<u64>,
    cache_write_tokens: Option<u64>,
}

// A single field list keeps the page projection and the extended JSONL row in sync.
// Deserialize the row directly: serde(flatten) buffers maps and rejects u128 timestamps.
macro_rules! usage_event_fields {
    ($( $(#[$attr:meta])* pub $field:ident: $ty:ty, )*) => {
        #[derive(Debug, Clone, Serialize, Deserialize)]
        pub struct UsageEvent {
            $( $(#[$attr])* pub $field: $ty, )*
        }

        #[derive(Deserialize)]
        struct LedgerRow {
            #[serde(default)]
            failure_reason: Option<String>,
            #[serde(default)]
            usage_unknown_reason: Option<String>,
            #[serde(default)]
            observed_usage: Option<ObservedUsage>,
            #[serde(default)]
            usage_reported: bool,
            #[serde(default)]
            usage_complete: bool,
            $( $(#[$attr])* $field: $ty, )*
            #[serde(default)]
            cache_write_1h_tokens: u64,
        }

        impl From<LedgerRow> for LedgerEvent {
            fn from(row: LedgerRow) -> Self {
                Self {
                    failure_reason: row.failure_reason,
                    usage_unknown_reason: row.usage_unknown_reason,
                    observed_usage: row.observed_usage,
                    usage_reported: row.usage_reported,
                    usage_complete: row.usage_complete,
                    cache_write_1h_tokens: row.cache_write_1h_tokens.min(row.cache_write_tokens),
                    event: UsageEvent { $( $field: row.$field, )* },
                }
            }
        }
    };
}

usage_event_fields! {
    pub time_unix_ms: u128,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    pub agent: String,
    #[serde(default)]
    pub client: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    pub route: String,
    pub status: u16,
    pub failed: bool,
    pub failover: bool,
    pub input_bytes: u64,
    pub output_bytes: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported_total_tokens: Option<u64>,
    #[serde(default)]
    pub cache_read_tokens: u64,
    #[serde(default)]
    pub cache_write_tokens: u64,
    pub estimated_input_tokens: u64,
    pub estimated_output_tokens: u64,
    #[serde(default)]
    pub estimated: bool,
    #[serde(default)]
    pub cost_usd: f64,
    #[serde(default)]
    pub cache_saved_usd: f64,
    #[serde(default)]
    pub priced: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttfb_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<f64>,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

// The page API consumes the original UsageEvent projection. Keep the additional
// billing detail on disk and in ledger windows without changing that API.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(from = "LedgerRow")]
pub(crate) struct LedgerEvent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_unknown_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    observed_usage: Option<ObservedUsage>,
    usage_reported: bool,
    usage_complete: bool,
    #[serde(flatten)]
    event: UsageEvent,
    #[serde(default, skip_serializing_if = "is_zero")]
    cache_write_1h_tokens: u64,
}

impl std::ops::Deref for LedgerEvent {
    type Target = UsageEvent;
    fn deref(&self) -> &UsageEvent {
        &self.event
    }
}

pub(crate) trait EventView {
    fn usage_complete(&self) -> bool {
        false
    }
    fn parts(&self) -> (&UsageEvent, u64);
}
impl EventView for UsageEvent {
    fn parts(&self) -> (&UsageEvent, u64) {
        (self, 0)
    }
}
impl EventView for LedgerEvent {
    fn usage_complete(&self) -> bool {
        self.usage_reported && self.usage_complete
    }
    fn parts(&self) -> (&UsageEvent, u64) {
        (&self.event, self.cache_write_1h_tokens)
    }
}
impl EventView for Arc<LedgerEvent> {
    fn usage_complete(&self) -> bool {
        self.as_ref().usage_complete()
    }
    fn parts(&self) -> (&UsageEvent, u64) {
        self.as_ref().parts()
    }
}

impl UsageEvent {
    fn is_unpriced_usage(&self) -> bool {
        !self.priced
            && (self.input_tokens > 0
                || self.output_tokens > 0
                || self.reported_total_tokens.unwrap_or(0) > 0)
    }
}

#[derive(Debug, Clone)]
pub struct RecordContext {
    pub provider: String,
    pub group: Option<String>,
    pub agent: String,
    pub client: String,
    pub caller: Option<String>,
    pub model: Option<String>,
    pub request_model: Option<String>,
    pub account: Option<String>,
    pub route: String,
    pub input_bytes: u64,
    pub price: Option<pricing::ModelPrice>,
    pub ttfb_ms: Option<f64>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct RecordedUsage {
    pub priced: bool,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
    pub cost_usd: f64,
    pub cache_saved_usd: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BurnRate {
    pub window_minutes: u64,
    #[serde(default)]
    pub observed_seconds: u64,
    #[serde(default)]
    pub samples: u64,
    #[serde(default)]
    pub unpriced_requests: u64,
    pub usd_per_hour: f64,
    pub tokens_per_minute: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_daily_limit_eta_seconds: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated_daily_limit_target: Option<String>,
}

impl BurnRate {
    fn display_rate(&self) -> String {
        if self.samples < 2 && self.observed_seconds < 60 {
            return "—".to_owned();
        }
        let cost = if self.unpriced_requests > 0 && self.usd_per_hour == 0.0 {
            "Unpriced".to_owned()
        } else {
            let suffix = if self.unpriced_requests > 0 {
                " + Unpriced"
            } else {
                ""
            };
            format!("{}/hr{suffix}", pricing::format_usd(self.usd_per_hour))
        };
        format!("{cost} · {:.1} tok/min", self.tokens_per_minute)
    }
}

/// Estimates tokens from byte length (~4 bytes per token) when upstream omits usage.
pub fn estimate_tokens(bytes: u64) -> u64 {
    if bytes == 0 { 0 } else { bytes.div_ceil(4) }
}

const FLUSHER_QUEUE_CAP: usize = 65_536;
const FLUSHER_MAX_BATCH: usize = 2_048;
const DAY_MS: u128 = 86_400_000;
const WINDOW_BATCH_SIZE: usize = 128;
/// Coalesce atomic `usage-state.json` rewrites under burst load while batching
/// `usage.jsonl` appends on the background group-commit thread, and flushing both
/// immediately on explicit `flush()` and graceful shutdown / `Drop`.
const STATE_FLUSH_INTERVAL: Duration = Duration::from_millis(100);
const RETRY_FLUSH_INTERVAL: Duration = Duration::from_millis(200);
const ERROR_LOG_INTERVAL: Duration = Duration::from_secs(1);
/// Git "racily clean" safety window: only trust a matching metadata stamp to
/// skip reading when `mtime` is at least 2 seconds older than `now`.
const RACILY_CLEAN_WINDOW: Duration = Duration::from_secs(2);

/// Header used exclusively on loopback `/api/status` probes by local CLI commands
/// (e.g. `magpie-rust quota`) to trigger a ledger flush even when `share --require-key-local` is on.
pub const LOCAL_CONTROL_TOKEN_HEADER: &str = "x-magpie-local-token";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EpochStamp {
    created: Option<SystemTime>,
    modified: Option<SystemTime>,
    len: u64,
    ino: u64,
}

fn epoch_stamp_is_settled(stamp: Option<EpochStamp>) -> bool {
    let Some(s) = stamp else {
        // Absent epoch file: creating it transitions `None -> Some`, always detected by stat.
        return true;
    };
    let Some(mtime) = s.modified else {
        return false;
    };
    SystemTime::now()
        .duration_since(mtime)
        .is_ok_and(|age| age >= RACILY_CLEAN_WINDOW)
}

fn stat_epoch_file(path: &Path) -> Option<EpochStamp> {
    let meta = fs::metadata(path).ok()?;
    #[cfg(unix)]
    let ino = {
        use std::os::unix::fs::MetadataExt;
        meta.ino()
    };
    #[cfg(not(unix))]
    let ino = 0;
    Some(EpochStamp {
        created: meta.created().ok(),
        modified: meta.modified().ok(),
        len: meta.len(),
        ino,
    })
}

fn sync_jsonl_data(file: &fs::File) -> io::Result<()> {
    match file.sync_data() {
        Ok(()) => Ok(()),
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::InvalidInput | io::ErrorKind::Unsupported
            ) =>
        {
            Ok(())
        }
        Err(err) => Err(err),
    }
}

struct FileLockGuard<'a>(&'a fs::File);

impl<'a> FileLockGuard<'a> {
    fn lock_exclusive(file: &'a fs::File) -> io::Result<Self> {
        fs2::FileExt::lock_exclusive(file)?;
        Ok(Self(file))
    }
}

impl Drop for FileLockGuard<'_> {
    fn drop(&mut self) {
        let _ = fs2::FileExt::unlock(self.0);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum LockState {
    Locked = 0,
    ReadOnlyRecoverable = 1,
    Unsynchronized = 2,
}

impl LockState {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::ReadOnlyRecoverable,
            2 => Self::Unsynchronized,
            _ => Self::Locked,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Locked => "locked",
            Self::ReadOnlyRecoverable => "readonly_recoverable",
            Self::Unsynchronized => "unsynchronized",
        }
    }
}

fn is_invalid_lock_target(lock_path: &Path) -> bool {
    match fs::metadata(lock_path) {
        Ok(meta) => !meta.is_file(),
        Err(_) => match fs::symlink_metadata(lock_path) {
            Ok(meta) => meta.file_type().is_symlink() || !meta.is_file(),
            Err(_) => false,
        },
    }
}

fn is_readonly_io_error(err: &io::Error) -> bool {
    if matches!(
        err.kind(),
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
    ) {
        return true;
    }
    #[cfg(unix)]
    if matches!(err.raw_os_error(), Some(13 | 30)) {
        return true;
    }
    #[cfg(windows)]
    if matches!(err.raw_os_error(), Some(5 | 19)) {
        return true;
    }
    false
}

// Structured events already carry a separate path field. Custom I/O
// messages can contain both the target and a staging path.
fn ledger_write_error(err: &io::Error) -> String {
    let clean = crate::paths::strip_temp_path(err);
    crate::paths::storage_full_message(&clean, None).unwrap_or_else(|| {
        let reason = clean.raw_os_error().map_or_else(
            || clean.kind().to_string(),
            |code| io::Error::from_raw_os_error(code).to_string(),
        );
        format!("{reason}{}", crate::paths::permission_hint(&clean))
    })
}

fn classify_lock_error(lock_path: &Path, err: &io::Error) -> LockState {
    if is_invalid_lock_target(lock_path) {
        return LockState::Unsynchronized;
    }
    if is_readonly_io_error(err) {
        LockState::ReadOnlyRecoverable
    } else {
        LockState::Unsynchronized
    }
}

fn open_lock_file(path: &Path) -> io::Result<fs::File> {
    let resolved = crate::paths::resolve_for_write(path)?;
    let file = OpenOptions::new()
        .create(!resolved.exists)
        .truncate(false)
        .read(true)
        .write(true)
        .open(resolved.write_path)?;
    #[cfg(unix)]
    if !resolved.is_symlink {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
    }
    Ok(file)
}

/// A connection test needs exclusive access to the profile so it cannot
/// bypass the live gateway's cooldowns and in-memory accounting limits.
pub(crate) fn lock_probe_profile(
    dir: Option<&Path>,
    exclusive: bool,
) -> io::Result<Option<fs::File>> {
    let Some(dir) = dir.filter(|dir| dir_usable(dir)) else {
        return Ok(None);
    };
    // The directory itself is stable across registry replacement, and opening
    // it read-only preserves gateway service with a read-only config directory.
    #[cfg(unix)]
    let file = fs::File::open(dir)?;
    #[cfg(not(unix))]
    let file = match open_lock_file(&dir.join("provider-test.lock")) {
        Ok(file) => file,
        Err(error) if !exclusive && error.kind() == io::ErrorKind::PermissionDenied => {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    if exclusive {
        fs2::FileExt::try_lock_exclusive(&file)?;
        // Gateways older than the profile lock still register live endpoints.
        match fs::read_dir(dir.join("live-gateways")) {
            Ok(entries) => {
                for entry in entries {
                    let path = entry?.path();
                    if path.extension().is_some_and(|ext| ext == "lock") {
                        let listener = fs::File::open(path)?;
                        fs2::FileExt::try_lock_shared(&listener)?;
                    }
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    } else {
        fs2::FileExt::try_lock_shared(&file)?;
    }
    Ok(Some(file))
}

fn read_reset_epoch(path: Option<&Path>) -> u64 {
    let Some(p) = path else {
        return 0;
    };
    #[cfg(windows)]
    let text = {
        let mut attempt = 0usize;
        loop {
            match fs::read_to_string(p) {
                Ok(s) => break Some(s),
                Err(err)
                    if attempt < 15
                        && (err.kind() == io::ErrorKind::PermissionDenied
                            || matches!(err.raw_os_error(), Some(5 | 32))) =>
                {
                    let delay_ms = (((attempt + 1) as u64) * 5).min(20);
                    std::thread::sleep(Duration::from_millis(delay_ms));
                    attempt += 1;
                }
                Err(_) => break None,
            }
        }
    };
    #[cfg(not(windows))]
    let text = fs::read_to_string(p).ok();
    text.and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(0)
}

fn write_reset_epoch(path: &Path, epoch: u64) -> io::Result<()> {
    crate::paths::write_atomic(path, format!("{epoch}\n").as_bytes(), false, Some(0o600))
}

fn open_jsonl_for_append(path: &Path) -> io::Result<fs::File> {
    let resolved = crate::paths::resolve_file(path)?;
    if resolved.is_symlink {
        crate::paths::ensure_writable(&resolved.write_path)?;
        if !rotation::legacy_link(path) {
            return Err(io::Error::other("linked active ledger"));
        }
    }
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    match options
        .create(!resolved.exists)
        .read(true)
        .append(true)
        .open(&resolved.write_path)
    {
        Ok(file) => Ok(file),
        Err(err) if err.kind() == io::ErrorKind::PermissionDenied => options
            .read(false)
            .create(!resolved.exists)
            .append(true)
            .open(resolved.write_path),
        Err(err) => Err(err),
    }
}

/// Returns `true` when `file` is non-empty and its final byte is NOT `b'\n'`
/// (e.g. an incomplete trailing line left behind by a power loss or crash).
fn file_missing_trailing_newline(file: &mut fs::File, orig_len: Option<u64>) -> bool {
    let Some(len) = orig_len.filter(|&n| n > 0) else {
        return false;
    };
    let _ = len;
    if file.seek(SeekFrom::End(-1)).is_err() {
        return false;
    }
    let mut last = [0u8; 1];
    let missing = file.read_exact(&mut last).is_ok() && last[0] != b'\n';
    let _ = file.seek(SeekFrom::End(0));
    missing
}

fn remove_file_resilient(path: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        let mut attempt = 0usize;
        loop {
            match fs::remove_file(path) {
                Ok(()) => return Ok(()),
                Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
                Err(err)
                    if attempt < 15
                        && (err.kind() == io::ErrorKind::PermissionDenied
                            || matches!(err.raw_os_error(), Some(5 | 32)))
                        && !fs::metadata(path).is_ok_and(|m| m.permissions().readonly()) =>
                {
                    let delay_ms = (((attempt + 1) as u64) * 5).min(20);
                    std::thread::sleep(Duration::from_millis(delay_ms));
                    attempt += 1;
                }
                Err(err) => return Err(err),
            }
        }
    }
    #[cfg(not(windows))]
    {
        fs::remove_file(path)
    }
}

/// Atomically clears persisted usage ledger files and bumps the reset epoch under
/// `usage.lock` so any running gateway resets its in-memory ledger before applying
/// subsequent events or serving status/quota reads.
pub fn reset_ledger_dir(dir: &Path) -> Result<(), String> {
    if !dir.exists() {
        return Ok(());
    }
    let lock_path = dir.join("usage.lock");
    let epoch_path = dir.join("usage-reset.epoch");
    let jsonl_path = dir.join("usage.jsonl");
    let state_path = dir.join("usage-state.json");

    let lock_file =
        open_lock_file(&lock_path).map_err(|e| crate::paths::display_io_error(&e, &lock_path))?;
    let _guard = FileLockGuard::lock_exclusive(&lock_file)
        .map_err(|e| crate::paths::display_io_error(&e, &lock_path))?;

    // Check both data files before committing the epoch. A failed reset must
    // not tell a live gateway to discard its counters for an invalid target.
    let check = |path: &Path| {
        crate::paths::resolve_for_write(path)
            .map_err(|e| format!("cannot reset {}: {e}", path.display()))
    };
    let jsonl = check(&jsonl_path)?;
    let state = check(&state_path)?;
    let next_epoch = read_reset_epoch(Some(&epoch_path)).saturating_add(1);
    write_reset_epoch(&epoch_path, next_epoch)
        .map_err(|e| crate::paths::display_io_error(&e, &epoch_path))?;

    if jsonl.is_symlink {
        crate::paths::write_atomic(&jsonl_path, b"", false, Some(0o600))
            .map_err(|e| crate::paths::display_io_error(&e, &jsonl_path))?;
    } else if jsonl.exists {
        remove_file_resilient(&jsonl_path)
            .map_err(|e| format!("cannot remove {}: {e}", jsonl_path.display()))?;
    }
    rotation::cleanup(&jsonl_path, false);
    rotation::cleanup(&jsonl_path, true);
    if state.is_symlink {
        write_snapshot(&state_path, &LedgerSnapshot::default())
            .map_err(|e| crate::paths::display_io_error(&e, &state_path))?;
    } else if state.exists {
        remove_file_resilient(&state_path)
            .map_err(|e| format!("cannot remove {}: {e}", state_path.display()))?;
    }
    Ok(())
}

#[derive(Default)]
struct LedgerState {
    snapshot: LedgerSnapshot,
    window_events: WindowHistory,
    seen_epoch: u64,
    epoch_stamp: Option<EpochStamp>,
}

type UsageBatch = Arc<WindowBatch>;

/// Events in one batch, plus aggregates computed the first time a reader needs
/// them. Only full batches get a summary, and a full batch never changes.
#[derive(Clone, Default)]
struct WindowBatch {
    events: Vec<Arc<LedgerEvent>>,
    min_ms: u128,
    summary: OnceLock<BatchSummary>,
    budget_seen: OnceLock<()>,
    budget: OnceLock<BudgetSummary>,
}

#[derive(Clone)]
struct BatchSummary {
    min_ms: u128,
    max_ms: u128,
    window: WindowBucketsOwned,
    /// Burn-rate parts with both cutoffs at zero, so every event counts.
    burn: BurnRateWindow,
}

#[derive(Clone, Default)]
struct BudgetSummary {
    // Populate only requested keys. Once full, other keys use the plain scan.
    // Keep slots out of the batch until a repeated budget query needs them.
    slots: Box<[OnceLock<BudgetEntry>; 16]>,
}

#[derive(Clone)]
struct BudgetEntry {
    caller: bool,
    name: Arc<str>,
    tokens: u64,
    // Preserve event order: summing batch subtotals can change the result of
    // the exact >= comparison at a monthly USD limit.
    costs: Vec<f64>,
}

impl WindowBatch {
    fn summary(&self) -> Option<&BatchSummary> {
        if self.events.len() < WINDOW_BATCH_SIZE {
            return None;
        }
        Some(self.summary.get_or_init(|| {
            let mut window = WindowBucketsOwned::default();
            let mut burn = BurnRateWindow::new(0);
            burn.since = 0;
            burn.day_start = 0;
            let mut max_ms = 0;
            for ev in &self.events {
                max_ms = max_ms.max(ev.time_unix_ms);
                window.apply(ev);
                burn.record(ev);
            }
            BatchSummary {
                min_ms: self.min_ms,
                max_ms,
                window,
                burn,
            }
        }))
    }
}

impl BudgetSummary {
    fn lookup(
        &self,
        events: &[Arc<LedgerEvent>],
        name: &str,
        caller: bool,
        shared_name: &mut Option<Arc<str>>,
    ) -> Option<&BudgetEntry> {
        for slot in self.slots.iter() {
            // Racing readers can initialize the slot with a different key.
            // Always check the published value before using it.
            let entry = slot.get_or_init(|| {
                let mut entry = BudgetEntry {
                    caller,
                    name: Arc::clone(shared_name.get_or_insert_with(|| Arc::from(name))),
                    tokens: 0,
                    costs: Vec::new(),
                };
                for ev in events {
                    let key = if caller {
                        ev.caller.as_deref()
                    } else {
                        Some(ev.provider.as_str())
                    };
                    if key == Some(name) {
                        entry.tokens = entry
                            .tokens
                            .saturating_add(ev.input_tokens.saturating_add(ev.output_tokens));
                        if caller && ev.cost_usd != 0.0 {
                            entry.costs.push(ev.cost_usd);
                        }
                    }
                }
                entry
            });
            if entry.caller == caller && entry.name.as_ref() == name {
                return Some(entry);
            }
        }
        None
    }
}

enum WindowPart<'a> {
    Batch(&'a BatchSummary),
    Event(&'a LedgerEvent),
}

/// Keep every event needed by the rolling windows. Sharing complete batches
/// lets readers snapshot the history without cloning each event under the lock.
#[derive(Clone, Default)]
struct WindowHistory {
    days: BTreeMap<u128, Vec<UsageBatch>>,
}

impl WindowHistory {
    fn batches_since(&self, since: u128) -> impl Iterator<Item = &WindowBatch> {
        self.days
            .range((since / DAY_MS)..)
            .flat_map(|(_, batches)| batches.iter().map(Arc::as_ref))
    }

    /// Visits every event at or after `since`. A full batch that lies entirely
    /// after `since` and that `accept` approves is passed as one summary.
    fn fold_since(
        &self,
        since: u128,
        accept: impl Fn(&BatchSummary) -> bool,
        mut visit: impl FnMut(WindowPart<'_>),
    ) {
        for batch in self.batches_since(since) {
            if let Some(summary) = batch.summary()
                && summary.min_ms >= since
                && accept(summary)
            {
                visit(WindowPart::Batch(summary));
                continue;
            }
            for ev in &batch.events {
                if ev.time_unix_ms >= since {
                    visit(WindowPart::Event(ev));
                }
            }
        }
    }

    fn push(&mut self, event: Arc<LedgerEvent>, now: u128) {
        let oldest = (now / DAY_MS).saturating_sub(35);
        while let Some(day) = self.days.first_entry() {
            if *day.key() >= oldest {
                break;
            }
            day.remove_entry();
        }
        let day = event.time_unix_ms / DAY_MS;
        if day < oldest {
            return;
        }
        let batches = self.days.entry(day).or_default();
        if let Some(tail) = batches.last_mut()
            && tail.events.len() < WINDOW_BATCH_SIZE
        {
            let tail = Arc::make_mut(tail);
            tail.min_ms = tail.min_ms.min(event.time_unix_ms);
            tail.events.push(event);
        } else {
            let mut events = Vec::with_capacity(WINDOW_BATCH_SIZE);
            events.push(event);
            batches.push(Arc::new(WindowBatch {
                min_ms: events[0].time_unix_ms,
                events,
                ..Default::default()
            }));
        }
    }

    // The snapshot is the read's linearization point. A concurrent push uses
    // Arc::make_mut for a shared tail, and reset replaces the entire history.
    fn budget_batches(&self, since: u128) -> Vec<UsageBatch> {
        let mut batches = Vec::new();
        for (_, day) in self.days.range((since / DAY_MS)..) {
            batches.extend_from_slice(day);
        }
        batches
    }

    fn budget_since(batches: &[UsageBatch], since: u128, name: &str, caller: bool) -> (u64, f64) {
        let mut total = (0u64, 0.0f64);
        // Share long keys across batches and allocate only on a cache miss.
        let mut shared_name = None;
        for batch in batches {
            // One-off reads use the original scan. Only a repeat whole-batch
            // lookup pays for the bounded index, never for status or burn rate.
            if batch.events.len() == WINDOW_BATCH_SIZE
                && batch.min_ms >= since
                && (caller || !name.is_empty())
                && (batch.budget_seen.get().is_some() || batch.budget_seen.set(()).is_err())
                && let Some(entry) = batch.budget.get_or_init(BudgetSummary::default).lookup(
                    &batch.events,
                    name,
                    caller,
                    &mut shared_name,
                )
            {
                total.0 = total.0.saturating_add(entry.tokens);
                for cost in &entry.costs {
                    total.1 += cost;
                }
                continue;
            }
            for ev in &batch.events {
                if ev.time_unix_ms < since {
                    continue;
                }
                let key = if caller {
                    ev.caller.as_deref()
                } else {
                    Some(ev.provider.as_str())
                };
                if key == Some(name) {
                    total.0 = total
                        .0
                        .saturating_add(ev.input_tokens.saturating_add(ev.output_tokens));
                    if caller {
                        total.1 += ev.cost_usd;
                    }
                }
            }
        }
        total
    }

    fn since(&self, since: u128) -> impl Iterator<Item = &LedgerEvent> {
        self.batches_since(since)
            .flat_map(|batch| batch.events.iter().map(Arc::as_ref))
            .filter(move |event| event.time_unix_ms >= since)
    }
}

struct QueuedRecord {
    epoch: u64,
    event: Arc<LedgerEvent>,
    line: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlushStatus {
    /// All queued events and `usage-state.json` were durably persisted on disk.
    Persisted,
    /// A flush attempt ran, but disk writes failed or pending/dirty state remains
    /// queued in memory for retry (for example, a read-only config directory).
    PendingRetry,
    /// At least one record was evicted before it could be persisted in this epoch.
    Dropped,
    /// Disk persistence is unavailable (intentional in-memory ledger or degraded worker).
    Unavailable,
}

impl FlushStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Persisted => "persisted",
            Self::PendingRetry => "pending_retry",
            Self::Dropped => "dropped",
            Self::Unavailable => "unavailable",
        }
    }
}

/// An explicit flush can fail with events still in the retry buffer or queue.
/// Report only aggregates, keyed to the disk prefix observed by that flush.
#[derive(Debug, Serialize, Deserialize)]
struct PendingUsage {
    epoch: u64,
    jsonl_bytes: u64,
    windows: BTreeMap<String, LedgerSnapshot>,
}

impl PendingUsage {
    fn collect(epoch: u64, jsonl_bytes: u64, events: &[Arc<LedgerEvent>]) -> Self {
        let now = now_ms();
        let mut windows = BTreeMap::new();
        for window in [
            TimeWindow::All,
            TimeWindow::Today,
            TimeWindow::Days7,
            TimeWindow::Days30,
        ] {
            let since = window.since_ms(now);
            let mut snap = LedgerSnapshot::default();
            for event in events {
                if since.is_none_or(|cutoff| event.time_unix_ms >= cutoff) {
                    snap.apply(event);
                }
            }
            windows.insert(window.as_str().to_owned(), snap);
        }
        Self {
            epoch,
            jsonl_bytes,
            windows,
        }
    }
}

#[derive(Debug, Clone)]
pub struct FlushOutcome {
    pub status: FlushStatus,
    pub pending_events: usize,
    pub state_dirty: bool,
    pub degraded: bool,
    pub dropped_events: usize,
    pending: Option<Arc<PendingUsage>>,
}

impl FlushOutcome {
    pub fn unavailable(degraded: bool) -> Self {
        Self {
            status: FlushStatus::Unavailable,
            pending_events: 0,
            state_dirty: false,
            degraded,
            dropped_events: 0,
            pending: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test(
        status: FlushStatus,
        pending_events: usize,
        state_dirty: bool,
        degraded: bool,
        dropped_events: usize,
    ) -> Self {
        Self {
            status,
            pending_events,
            state_dirty,
            degraded,
            dropped_events,
            pending: None,
        }
    }

    pub fn is_persisted(&self) -> bool {
        self.status == FlushStatus::Persisted
    }

    pub fn check_shutdown(&self) -> Result<(), String> {
        // An intentional in-memory ledger has no worker or disk writes to drain.
        if self.is_persisted() || (self.status == FlushStatus::Unavailable && !self.degraded) {
            return Ok(());
        }
        Err(format!(
            "usage ledger shutdown failed after retry (status={}, pending_events={}, state_dirty={}, dropped_events={})",
            self.status.as_str(),
            self.pending_events,
            self.state_dirty,
            self.dropped_events,
        ))
    }

    pub fn to_json(&self) -> Value {
        let mut value = json!({
            "status": self.status.as_str(),
            "persisted": self.is_persisted(),
            "pending_events": self.pending_events,
            "state_dirty": self.state_dirty,
            "degraded": self.degraded,
            "dropped_events": self.dropped_events,
        });
        if let Some(pending) = &self.pending {
            value["pending"] = json!(pending.as_ref());
        }
        value
    }
}

struct FlusherQueueState {
    /// Single strict-FIFO queue of unflushed records.
    pending: VecDeque<QueuedRecord>,
    // Loss is irreversible within an epoch, even after a successful disk replay.
    dropped_epoch: u64,
    dropped_events: usize,
    flush_gen: u64,
    completed_flush_gen: u64,
    last_flush_outcome: FlushOutcome,
    poke: bool,
    shutdown: bool,
    exited: bool,
}

impl Default for FlusherQueueState {
    fn default() -> Self {
        Self {
            pending: VecDeque::new(),
            dropped_epoch: 0,
            dropped_events: 0,
            flush_gen: 0,
            completed_flush_gen: 0,
            last_flush_outcome: FlushOutcome {
                status: FlushStatus::Persisted,
                pending_events: 0,
                state_dirty: false,
                degraded: false,
                dropped_events: 0,
                pending: None,
            },
            poke: false,
            shutdown: false,
            exited: false,
        }
    }
}

struct FlusherQueue {
    mu: Mutex<FlusherQueueState>,
    cv: Condvar,
    done_cv: Condvar,
}

impl FlusherQueue {
    fn new() -> Self {
        Self {
            mu: Mutex::new(FlusherQueueState::default()),
            cv: Condvar::new(),
            done_cv: Condvar::new(),
        }
    }
}

struct LedgerFlusher {
    jsonl_path: PathBuf,
    state_path: PathBuf,
    epoch_path: PathBuf,
    lock_path: PathBuf,
    state: Arc<Mutex<LedgerState>>,
    queue: Arc<FlusherQueue>,
    has_pending_io: Arc<AtomicBool>,
    last_flush_failed: Arc<AtomicBool>,
    lock_state: Arc<AtomicU8>,
    /// Unflushed records held locally across write failures (drained strictly BEFORE `queue.pending`).
    retry_buf: VecDeque<QueuedRecord>,
    /// Snapshot tracking ONLY events actually committed to `usage.jsonl` (exact prefix match).
    flushed_snapshot: LedgerSnapshot,
    seen_epoch: u64,
    last_written_jsonl_len: Option<u64>,
    // Consecutive headers can be the same size after another writer rotates.
    last_file_id: Option<u64>,
    tail_newline_verified: bool,
    state_dirty: bool,
    last_state_flush: Option<Instant>,
    last_err_logged: Option<Instant>,
    last_write_failed: bool,
}

fn acquire_flusher_lock<'a>(
    cached: &'a mut Option<fs::File>,
    path: &Path,
) -> io::Result<FileLockGuard<'a>> {
    // Reuse the descriptor for ordinary batches, but never lock an unlinked
    // inode after usage.lock was replaced. Follow supported symlinks as on open.
    #[cfg(unix)]
    let current = cached.as_ref().is_some_and(|file| {
        use std::os::unix::fs::MetadataExt;
        let Ok(meta) = fs::metadata(path) else {
            return false;
        };
        meta.is_file()
            && !meta.permissions().readonly()
            && file
                .metadata()
                .is_ok_and(|fd| fd.dev() == meta.dev() && fd.ino() == meta.ino())
    });
    #[cfg(not(unix))]
    let current = false;
    if !current {
        *cached = None;
    }
    if cached.is_none() {
        *cached = Some(open_lock_file(path)?);
    }
    FileLockGuard::lock_exclusive(cached.as_ref().expect("opened usage.lock"))
}

impl LedgerFlusher {
    fn should_log_error(&mut self, force_log: bool) -> bool {
        if !force_log {
            return false;
        }
        let now = Instant::now();
        let allow = self
            .last_err_logged
            .is_none_or(|prev| now.duration_since(prev) >= ERROR_LOG_INTERVAL);
        if allow {
            self.last_err_logged = Some(now);
        }
        allow
    }

    fn sync_epoch_under_lock(&mut self) {
        let disk_epoch = read_reset_epoch(Some(&self.epoch_path));
        if disk_epoch > self.seen_epoch {
            self.retry_buf.retain(|r| r.epoch >= disk_epoch);
            self.flushed_snapshot = LedgerSnapshot::default();
            self.seen_epoch = disk_epoch;
            self.last_written_jsonl_len = Some(0);
            self.last_file_id = None;
            self.tail_newline_verified = false;
            if let Ok(mut q) = self.queue.mu.lock() {
                q.pending.retain(|r| r.epoch >= disk_epoch);
                if q.dropped_epoch < disk_epoch {
                    q.dropped_events = 0;
                }
            }
            if self.retry_buf.is_empty() {
                self.state_dirty = false;
                self.last_state_flush = None;
            }
            let stamp = stat_epoch_file(&self.epoch_path);
            if let Ok(mut state) = self.state.lock()
                && disk_epoch > state.seen_epoch
            {
                state.snapshot = LedgerSnapshot::default();
                state.window_events = WindowHistory::default();
                state.seen_epoch = disk_epoch;
                state.epoch_stamp = stamp;
            }
        }
    }

    /// Pulls up to `FLUSHER_MAX_BATCH` records in strict FIFO order (draining `retry_buf`
    /// first, then the front of `queue.pending`).
    fn pop_next_batch(&mut self) -> Vec<QueuedRecord> {
        let mut batch = Vec::with_capacity(FLUSHER_MAX_BATCH.min(256));
        while batch.len() < FLUSHER_MAX_BATCH {
            if let Some(rec) = self.retry_buf.pop_front() {
                batch.push(rec);
            } else {
                break;
            }
        }
        if batch.len() < FLUSHER_MAX_BATCH
            && let Ok(mut q) = self.queue.mu.lock()
        {
            while batch.len() < FLUSHER_MAX_BATCH {
                if let Some(rec) = q.pending.pop_front() {
                    batch.push(rec);
                } else {
                    break;
                }
            }
        }
        batch
    }

    /// Only one batch can fail before the loop stops. Drain it before newer records.
    fn requeue_failed_batch(&mut self, batch: Vec<QueuedRecord>) {
        for rec in batch.into_iter().rev() {
            self.retry_buf.push_front(rec);
        }
    }

    fn has_queued_events(&self) -> bool {
        if !self.retry_buf.is_empty() {
            return true;
        }
        self.queue.mu.lock().is_ok_and(|q| !q.pending.is_empty())
    }

    /// Flushes a single batch (or all queued batches when `drain_all` is true).
    /// Returns `true` if disk writes succeeded (or nothing needed writing), `false` on I/O error.
    fn flush_cycle(
        &mut self,
        lock_file: &mut Option<fs::File>,
        drain_all: bool,
        log_errors: bool,
    ) -> bool {
        let _lock = match acquire_flusher_lock(lock_file, &self.lock_path) {
            Ok(guard) => {
                self.lock_state
                    .store(LockState::Locked as u8, Ordering::Release);
                guard
            }
            Err(err) => {
                let classified = classify_lock_error(&self.lock_path, &err);
                self.lock_state.store(classified as u8, Ordering::Release);
                self.last_write_failed = true;
                self.last_flush_failed.store(true, Ordering::Release);
                if self.should_log_error(true) {
                    crate::paths::write_stderr_line(json!({
                        "event": "usage_ledger_write_failed",
                        "file": "usage.lock",
                        "path": self.lock_path.display().to_string(),
                        "lock_status": classified.as_str(),
                        "error": ledger_write_error(&err),
                    }));
                }
                return false;
            }
        };
        self.sync_epoch_under_lock();
        self.last_write_failed = false;

        let mut io_ok = true;
        loop {
            let mut batch = self.pop_next_batch();
            if batch.is_empty() {
                break;
            }
            // Discard any stale records from before the latest reset epoch.
            let cur_epoch = self.seen_epoch;
            batch.retain(|r| r.epoch >= cur_epoch);
            if batch.is_empty() {
                if !drain_all {
                    break;
                }
                continue;
            }

            match open_jsonl_for_append(&self.jsonl_path) {
                Ok(mut file) => {
                    let meta = file.metadata().ok();
                    let orig_len = meta.as_ref().map(fs::Metadata::len);
                    let file_id = meta.as_ref().map(rotation::identity);
                    let external_modified = orig_len.unwrap_or(0)
                        != self.last_written_jsonl_len.unwrap_or(0)
                        || (self.last_file_id.is_some() && self.last_file_id != file_id);
                    self.last_file_id = file_id;
                    if external_modified {
                        self.tail_newline_verified = false;
                    }
                    let need_leading_nl = !self.tail_newline_verified
                        && file_missing_trailing_newline(&mut file, orig_len);
                    let total_bytes: usize = usize::from(need_leading_nl)
                        + batch.iter().map(|r| r.line.len() + 1).sum::<usize>();
                    let mut buf = Vec::with_capacity(total_bytes);
                    if need_leading_nl {
                        buf.push(b'\n');
                    }
                    for r in &batch {
                        buf.extend_from_slice(r.line.as_bytes());
                        buf.push(b'\n');
                    }
                    match file
                        .write_all(&buf)
                        .and_then(|()| file.flush())
                        .and_then(|()| sync_jsonl_data(&file))
                    {
                        Ok(()) => {
                            self.tail_newline_verified = true;
                            self.last_write_failed = false;
                            self.last_err_logged = None;
                            self.state_dirty = true;
                            if let Some(len) = orig_len {
                                self.last_written_jsonl_len =
                                    Some(len.saturating_add(buf.len() as u64));
                            }
                            if external_modified {
                                // One-shot reconcile from disk so multi-process totals are exact,
                                // then immediately resume O(batch) incremental updates on future batches.
                                if let Some(replayed) = replay_jsonl(&self.jsonl_path) {
                                    self.flushed_snapshot = replayed;
                                } else {
                                    for r in &batch {
                                        self.flushed_snapshot.apply(&r.event);
                                    }
                                }
                            } else {
                                for r in &batch {
                                    self.flushed_snapshot.apply(&r.event);
                                }
                            }
                        }
                        Err(err) => {
                            // Roll back any partial write (e.g. ENOSPC crossing a block
                            // boundary) so `usage.jsonl` never ends with a truncated line.
                            if let Some(len) = orig_len {
                                let _ = file.set_len(len);
                                self.last_written_jsonl_len = Some(len);
                            }
                            self.tail_newline_verified = false;
                            self.state_dirty = true;
                            self.last_write_failed = true;
                            let pending_count = batch.len() + self.retry_buf.len();
                            self.requeue_failed_batch(batch);
                            if self.should_log_error(log_errors) {
                                crate::paths::write_stderr_line(json!({
                                    "event": "usage_ledger_write_failed",
                                    "file": "usage.jsonl",
                                    "path": self.jsonl_path.display().to_string(),
                                    "error": ledger_write_error(&err),
                                    "pending_events": pending_count,
                                }));
                            }
                            io_ok = false;
                            break;
                        }
                    }
                }
                Err(err) => {
                    self.state_dirty = true;
                    self.last_write_failed = true;
                    let pending_count = batch.len() + self.retry_buf.len();
                    self.requeue_failed_batch(batch);
                    if self.should_log_error(log_errors) {
                        crate::paths::write_stderr_line(json!({
                            "event": "usage_ledger_write_failed",
                            "file": "usage.jsonl",
                            "path": self.jsonl_path.display().to_string(),
                            "error": ledger_write_error(&err),
                            "pending_events": pending_count,
                        }));
                    }
                    io_ok = false;
                    break;
                }
            }

            if !drain_all {
                break;
            }
        }

        let due_for_flush = drain_all
            || self
                .last_state_flush
                .is_none_or(|last| last.elapsed() >= STATE_FLUSH_INTERVAL);
        if io_ok && self.state_dirty && self.retry_buf.is_empty() && due_for_flush {
            let current_jsonl_len = fs::metadata(&self.jsonl_path).ok().map(|m| m.len());
            let external_changed =
                current_jsonl_len.unwrap_or(0) != self.last_written_jsonl_len.unwrap_or(0);
            if external_changed {
                // Reconcile once with disk so `usage-state.json` never diverges from `usage.jsonl`.
                if let Some(replayed) = replay_jsonl(&self.jsonl_path) {
                    self.flushed_snapshot = replayed;
                    self.last_written_jsonl_len = current_jsonl_len;
                    self.tail_newline_verified = false;
                }
            }
            if let Some(len) = self.last_written_jsonl_len
                && let Some(new_len) = rotation::maintain(&self.jsonl_path, len)
            {
                self.last_written_jsonl_len = Some(new_len);
                self.last_file_id = fs::metadata(&self.jsonl_path)
                    .ok()
                    .map(|meta| rotation::identity(&meta));
                self.tail_newline_verified = true;
            }
            let mut snap = self.flushed_snapshot.clone();
            snap.jsonl_bytes = self.last_written_jsonl_len;
            match write_snapshot(&self.state_path, &snap) {
                Ok(()) => {
                    self.state_dirty = false;
                    self.last_write_failed = false;
                    self.last_state_flush = Some(Instant::now());
                }
                Err(err) => {
                    self.state_dirty = true;
                    self.last_write_failed = true;
                    io_ok = false;
                    if self.should_log_error(log_errors) {
                        crate::paths::write_stderr_line(json!({
                            "event": "usage_ledger_write_failed",
                            "file": "usage-state.json",
                            "path": self.state_path.display().to_string(),
                            "error": ledger_write_error(&err),
                        }));
                    }
                }
            }
        }

        let still_pending = self.has_queued_events() || self.state_dirty;
        self.has_pending_io.store(still_pending, Ordering::Release);
        self.last_flush_failed
            .store(self.last_write_failed, Ordering::Release);
        io_ok
    }

    fn run(mut self, mut lock_file: Option<fs::File>) {
        loop {
            let (target_flush_gen, force_state, shutdown, had_new_events) = {
                let mut q = self.queue.mu.lock().expect("flusher queue poisoned");
                // New arrivals can wake the condvar repeatedly. Keep a fixed deadline
                // so sustained traffic cannot postpone a failed write indefinitely.
                let deadline = Instant::now()
                    + if self.last_write_failed {
                        RETRY_FLUSH_INTERVAL
                    } else {
                        STATE_FLUSH_INTERVAL
                    };
                loop {
                    let has_work = q.poke
                        || (!self.last_write_failed && !q.pending.is_empty())
                        || q.flush_gen > q.completed_flush_gen
                        || q.shutdown;
                    if has_work {
                        break;
                    }
                    if !q.pending.is_empty() || !self.retry_buf.is_empty() || self.state_dirty {
                        let wait = deadline.saturating_duration_since(Instant::now());
                        let (guard, timeout) = self
                            .queue
                            .cv
                            .wait_timeout(q, wait)
                            .expect("flusher condvar poisoned");
                        q = guard;
                        if timeout.timed_out() {
                            break;
                        }
                    } else {
                        q = self.queue.cv.wait(q).expect("flusher condvar poisoned");
                    }
                }
                let had_new = !q.pending.is_empty();
                let flush_gen = q.flush_gen;
                let force = q.shutdown || flush_gen > q.completed_flush_gen;
                let shutdown = q.shutdown;
                q.poke = false;
                (flush_gen, force, shutdown, had_new)
            };

            let mut io_ok = self.flush_cycle(&mut lock_file, force_state, had_new_events);
            if shutdown && !io_ok {
                // Retry while the worker still owns the complete FIFO. Only the
                // final attempt determines whether a graceful exit succeeded.
                io_ok = self.flush_cycle(&mut lock_file, true, true);
            }

            {
                let mut q = self.queue.mu.lock().expect("flusher queue poisoned");
                if target_flush_gen > q.completed_flush_gen {
                    let pending_events = self.retry_buf.len() + q.pending.len();
                    let state_dirty = self.state_dirty;
                    let dropped_events = q.dropped_events;
                    let pending = if pending_events > 0 && !shutdown {
                        let events: Vec<_> = self
                            .retry_buf
                            .iter()
                            .chain(&q.pending)
                            .filter(|record| record.epoch == self.seen_epoch)
                            .map(|record| Arc::clone(&record.event))
                            .collect();
                        drop(q);
                        let jsonl_bytes = fs::metadata(&self.jsonl_path).map_or(0, |m| m.len());
                        let pending = PendingUsage::collect(self.seen_epoch, jsonl_bytes, &events);
                        q = self.queue.mu.lock().expect("flusher queue poisoned");
                        Some(Arc::new(pending))
                    } else {
                        None
                    };
                    let status = if dropped_events > 0 {
                        FlushStatus::Dropped
                    } else if io_ok && pending_events == 0 && !state_dirty {
                        FlushStatus::Persisted
                    } else {
                        FlushStatus::PendingRetry
                    };
                    q.last_flush_outcome = FlushOutcome {
                        status,
                        pending_events,
                        state_dirty,
                        degraded: false,
                        dropped_events,
                        pending,
                    };
                    q.completed_flush_gen = target_flush_gen;
                    self.queue.done_cv.notify_all();
                }
                if shutdown {
                    q.exited = true;
                    self.queue.done_cv.notify_all();
                    break;
                }
            }
        }
    }
}

pub struct UsageLedger {
    storage_cache: tokio::sync::Mutex<Option<(Instant, Value)>>,
    jsonl_path: Option<PathBuf>,
    state_path: Option<PathBuf>,
    epoch_path: Option<PathBuf>,
    state: Arc<Mutex<LedgerState>>,
    has_pending_io: Arc<AtomicBool>,
    last_flush_failed: Arc<AtomicBool>,
    lock_state: Arc<AtomicU8>,
    queue: Option<Arc<FlusherQueue>>,
    flusher_handle: Mutex<Option<std::thread::JoinHandle<()>>>,
    persistence_degraded: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CompletionPolicy {
    Normal,
    ReportedOnly,
    Failover,
    WrappedError,
}

impl UsageLedger {
    /// Opens the usage ledger and returns an actionable error if disk persistence
    /// was configured (`Some(dir)` and usable) but the background flusher thread
    /// could not be started. Intentional in-memory configurations (`None` or
    /// unusable paths such as `/nonexistent`) succeed without spawning a thread.
    pub fn try_open(config_dir: Option<PathBuf>) -> Result<Self, String> {
        Self::try_open_with_spawner(config_dir, |task| {
            std::thread::Builder::new()
                .name("magpie-ledger".into())
                .spawn(task)
        })
    }

    /// Opens the usage ledger for non-critical/read-only callers. If disk
    /// persistence was configured but the flusher thread fails to start, clears
    /// persisted paths, marks `persistence_degraded = true`, and emits a
    /// structured secret-free warning instead of silently claiming persistence.
    pub fn open(config_dir: Option<PathBuf>) -> Self {
        Self::open_with_spawner(config_dir, |task| {
            std::thread::Builder::new()
                .name("magpie-ledger".into())
                .spawn(task)
        })
    }

    fn try_open_with_spawner<F>(
        config_dir: Option<PathBuf>,
        spawn_flusher: F,
    ) -> Result<Self, String>
    where
        F: FnOnce(Box<dyn FnOnce() + Send + 'static>) -> io::Result<std::thread::JoinHandle<()>>,
    {
        let (jsonl_path, state_path, epoch_path, lock_path, lock_file, mut initial_lock_state) =
            match config_dir {
                Some(dir) if dir_usable(&dir) => {
                    let lock_path = dir.join("usage.lock");
                    let (lock_file, lock_state) = match open_lock_file(&lock_path) {
                        Ok(f) => (Some(f), LockState::Locked),
                        Err(err) => (None, classify_lock_error(&lock_path, &err)),
                    };
                    (
                        Some(dir.join("usage.jsonl")),
                        Some(dir.join("usage-state.json")),
                        Some(dir.join("usage-reset.epoch")),
                        Some(lock_path),
                        lock_file,
                        lock_state,
                    )
                }
                _ => (None, None, None, None, None, LockState::Locked),
            };
        let _guard = match (&lock_file, &lock_path) {
            (Some(f), Some(lp)) => match FileLockGuard::lock_exclusive(f) {
                Ok(g) => Some(g),
                Err(err) => {
                    initial_lock_state = classify_lock_error(lp, &err);
                    None
                }
            },
            _ => None,
        };
        let seen_epoch = read_reset_epoch(epoch_path.as_deref());
        let epoch_stamp = epoch_path.as_deref().and_then(stat_epoch_file);
        if _guard.is_some()
            && let Some(path) = &jsonl_path
            && let Ok(meta) = fs::symlink_metadata(path)
        {
            rotation::maintain(path, meta.len());
        }
        let snapshot = load_snapshot(state_path.as_deref(), jsonl_path.as_deref());
        let window_events = load_window_events(jsonl_path.as_deref());
        let jsonl_bytes_on_disk = jsonl_path
            .as_deref()
            .and_then(|p| fs::metadata(p).ok())
            .map(|m| m.len());
        drop(_guard);

        let initial_lock_failed = initial_lock_state != LockState::Locked;
        let flushed_snapshot = snapshot.clone();
        let state = Arc::new(Mutex::new(LedgerState {
            snapshot,
            window_events,
            seen_epoch,
            epoch_stamp,
        }));
        let has_pending_io = Arc::new(AtomicBool::new(false));
        let last_flush_failed = Arc::new(AtomicBool::new(initial_lock_failed));
        let lock_state = Arc::new(AtomicU8::new(initial_lock_state as u8));

        let (queue, flusher_handle) = if let (Some(jp), Some(sp), Some(ep), Some(lp)) = (
            jsonl_path.clone(),
            state_path.clone(),
            epoch_path.clone(),
            lock_path,
        ) {
            let queue = Arc::new(FlusherQueue::new());
            if initial_lock_failed && let Ok(mut q) = queue.mu.lock() {
                q.last_flush_outcome.status = FlushStatus::PendingRetry;
            }
            let flusher = LedgerFlusher {
                jsonl_path: jp.clone(),
                state_path: sp,
                epoch_path: ep,
                lock_path: lp,
                state: Arc::clone(&state),
                queue: Arc::clone(&queue),
                has_pending_io: Arc::clone(&has_pending_io),
                last_flush_failed: Arc::clone(&last_flush_failed),
                lock_state: Arc::clone(&lock_state),
                retry_buf: VecDeque::new(),
                flushed_snapshot,
                seen_epoch,
                last_written_jsonl_len: jsonl_bytes_on_disk,
                last_file_id: fs::metadata(&jp).ok().map(|meta| rotation::identity(&meta)),
                tail_newline_verified: false,
                state_dirty: false,
                last_state_flush: None,
                last_err_logged: None,
                last_write_failed: initial_lock_failed,
            };
            match spawn_flusher(Box::new(move || flusher.run(lock_file))) {
                Ok(handle) => (Some(queue), Some(handle)),
                Err(err) => {
                    let clean = crate::paths::strip_temp_path(&err);
                    return Err(format!(
                        "cannot start usage ledger persistence worker (thread spawn failed: {clean}). Check OS thread/ulimit limits and retry; refusing to start silently without durable usage accounting."
                    ));
                }
            }
        } else {
            (None, None)
        };

        Ok(Self {
            storage_cache: Default::default(),
            jsonl_path,
            state_path,
            epoch_path,
            state,
            has_pending_io,
            last_flush_failed,
            lock_state,
            queue,
            flusher_handle: Mutex::new(flusher_handle),
            persistence_degraded: false,
        })
    }

    fn open_with_spawner<F>(config_dir: Option<PathBuf>, spawn_flusher: F) -> Self
    where
        F: FnOnce(Box<dyn FnOnce() + Send + 'static>) -> io::Result<std::thread::JoinHandle<()>>,
    {
        match Self::try_open_with_spawner(config_dir.clone(), spawn_flusher) {
            Ok(ledger) => ledger,
            Err(reason) => {
                crate::paths::write_stderr_line(json!({
                    "event": "usage_ledger_persistence_degraded",
                    "reason": "flusher_thread_spawn_failed",
                    "error": reason,
                }));
                let (snapshot, window_events) = match config_dir {
                    Some(dir) if dir.is_dir() => (
                        load_snapshot(
                            Some(&dir.join("usage-state.json")),
                            Some(&dir.join("usage.jsonl")),
                        ),
                        load_window_events(Some(&dir.join("usage.jsonl"))),
                    ),
                    _ => (LedgerSnapshot::default(), WindowHistory::default()),
                };
                Self {
                    storage_cache: Default::default(),
                    jsonl_path: None,
                    state_path: None,
                    epoch_path: None,
                    state: Arc::new(Mutex::new(LedgerState {
                        snapshot,
                        window_events,
                        seen_epoch: 0,
                        epoch_stamp: None,
                    })),
                    has_pending_io: Arc::new(AtomicBool::new(false)),
                    last_flush_failed: Arc::new(AtomicBool::new(false)),
                    lock_state: Arc::new(AtomicU8::new(LockState::Unsynchronized as u8)),
                    queue: None,
                    flusher_handle: Mutex::new(None),
                    persistence_degraded: true,
                }
            }
        }
    }

    /// Checks `usage-reset.epoch` using git-style "racily clean" stat-before-read:
    /// skips opening/reading when the file is absent or its `mtime` is at least 2s old
    /// and unchanged, while always re-reading edits within the 2s safety window so
    /// same-tick same-length in-place overwrites are never missed.
    fn lock_synced(&self, poke_flusher: bool) -> std::sync::MutexGuard<'_, LedgerState> {
        let current_stamp = self.epoch_path.as_deref().and_then(stat_epoch_file);
        let settled = epoch_stamp_is_settled(current_stamp);
        let mut state = self.state.lock().expect("usage ledger poisoned");
        if current_stamp != state.epoch_stamp || !settled {
            let disk_epoch = if current_stamp.is_some() {
                read_reset_epoch(self.epoch_path.as_deref())
            } else {
                0
            };
            Self::apply_epoch_reset(&mut state, current_stamp, disk_epoch);
        }
        if poke_flusher
            && self.has_pending_io.load(Ordering::Acquire)
            && let Some(queue) = &self.queue
            && let Ok(mut q) = queue.mu.lock()
        {
            q.poke = true;
            queue.cv.notify_one();
        }
        state
    }

    fn apply_epoch_reset(state: &mut LedgerState, stamp: Option<EpochStamp>, disk_epoch: u64) {
        if disk_epoch > state.seen_epoch {
            state.snapshot = LedgerSnapshot::default();
            state.window_events = WindowHistory::default();
            state.seen_epoch = disk_epoch;
        }
        state.epoch_stamp = stamp;
    }

    /// Requests a flush cycle on the background group-commit flusher and blocks
    /// until that cycle completes, returning a `FlushOutcome` that explicitly
    /// distinguishes durable persistence (`Persisted`), buffered/failed writes
    /// awaiting retry (`PendingRetry`), and non-persistent/degraded mode (`Unavailable`).
    pub fn flush(&self) -> FlushOutcome {
        let Some(queue) = &self.queue else {
            return FlushOutcome::unavailable(self.persistence_degraded);
        };
        let mut q = queue.mu.lock().expect("flusher queue poisoned");
        if q.shutdown || q.exited {
            return FlushOutcome::unavailable(true);
        }
        q.flush_gen += 1;
        let target_gen = q.flush_gen;
        queue.cv.notify_one();
        while q.completed_flush_gen < target_gen && !q.exited {
            q = queue.done_cv.wait(q).expect("flusher condvar poisoned");
        }
        if q.completed_flush_gen < target_gen {
            FlushOutcome::unavailable(true)
        } else {
            q.last_flush_outcome.clone()
        }
    }

    pub fn record_failover(&self, ctx: &RecordContext, status: u16) {
        self.record_failover_usage(ctx, status, crate::usage::Tokens::default());
    }

    pub(crate) fn record_failover_usage(
        &self,
        ctx: &RecordContext,
        status: u16,
        tokens: crate::usage::Tokens,
    ) {
        self.record_completion_with_policy(
            ctx,
            status,
            true,
            0,
            tokens,
            ctx.ttfb_ms,
            CompletionPolicy::Failover,
        );
    }

    pub fn record_completion(
        &self,
        ctx: &RecordContext,
        status: u16,
        failed: bool,
        output_bytes: u64,
        reported_input: Option<u64>,
        reported_output: Option<u64>,
    ) {
        let _ = self.record_completion_detailed(
            ctx,
            status,
            failed,
            output_bytes,
            reported_input,
            reported_output,
            None,
            None,
            None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_completion_detailed(
        &self,
        ctx: &RecordContext,
        status: u16,
        failed: bool,
        output_bytes: u64,
        reported_input: Option<u64>,
        reported_output: Option<u64>,
        reported_cache_read: Option<u64>,
        reported_cache_write: Option<u64>,
        duration_ms: Option<f64>,
    ) -> RecordedUsage {
        self.record_token_completion(
            ctx,
            status,
            failed,
            output_bytes,
            crate::usage::Tokens::from_counts(
                reported_input,
                reported_output,
                reported_cache_read,
                reported_cache_write,
            ),
            duration_ms,
        )
    }

    pub(crate) fn record_token_completion(
        &self,
        ctx: &RecordContext,
        status: u16,
        failed: bool,
        output_bytes: u64,
        tokens: crate::usage::Tokens,
        duration_ms: Option<f64>,
    ) -> RecordedUsage {
        self.record_completion_with_policy(
            ctx,
            status,
            failed,
            output_bytes,
            tokens,
            duration_ms,
            CompletionPolicy::Normal,
        )
    }

    /// Probes and final HTTP errors can be billed. Never estimate missing counters.
    pub(crate) fn record_reported_completion(
        &self,
        ctx: &RecordContext,
        status: u16,
        failed: bool,
        output_bytes: u64,
        tokens: crate::usage::Tokens,
        duration_ms: f64,
    ) -> RecordedUsage {
        self.record_completion_with_policy(
            ctx,
            status,
            failed,
            output_bytes,
            tokens,
            Some(duration_ms),
            CompletionPolicy::ReportedOnly,
        )
    }

    pub(crate) fn record_wrapped_error(
        &self,
        ctx: &RecordContext,
        output_bytes: u64,
        tokens: crate::usage::Tokens,
        duration_ms: f64,
    ) -> RecordedUsage {
        self.record_completion_with_policy(
            ctx,
            200,
            true,
            output_bytes,
            tokens,
            Some(duration_ms),
            CompletionPolicy::WrappedError,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn record_completion_with_policy(
        &self,
        ctx: &RecordContext,
        status: u16,
        failed: bool,
        output_bytes: u64,
        tokens: crate::usage::Tokens,
        duration_ms: Option<f64>,
        policy: CompletionPolicy,
    ) -> RecordedUsage {
        let reported_only = policy != CompletionPolicy::Normal;
        let failover = policy == CompletionPolicy::Failover;
        let completed_ok = (200..300).contains(&status) && !failed;
        let estimate = completed_ok && !reported_only;
        let keep_reported = completed_ok || reported_only;
        let count = |reported: Option<u64>, bytes| match (keep_reported, reported, estimate) {
            (true, Some(n), _) => (n, 0),
            (_, None, true) => {
                let est = estimate_tokens(bytes);
                (est, est)
            }
            _ => (0, 0),
        };
        let (input_tokens, estimated_input_tokens) = count(tokens.input(), ctx.input_bytes);
        let (output_tokens, estimated_output_tokens) = count(tokens.output(), output_bytes);
        let cache_read_tokens = if keep_reported {
            tokens.cache_read().unwrap_or(0).min(input_tokens)
        } else {
            0
        };
        let cache_write_tokens = if keep_reported {
            tokens
                .cache_write()
                .unwrap_or(0)
                .min(input_tokens.saturating_sub(cache_read_tokens))
        } else {
            0
        };
        let cache_write_1h_tokens = tokens.cache_write_1h().min(cache_write_tokens);
        let estimated = estimated_input_tokens > 0 || estimated_output_tokens > 0;
        let (cost_usd, cache_saved_usd, priced) =
            if keep_reported && (input_tokens > 0 || output_tokens > 0) {
                match ctx.price {
                    Some(p) => {
                        let rates = pricing::cache_multipliers(&ctx.provider, ctx.model.as_deref());
                        let (cost, saved) = p.cost_with_cache(
                            input_tokens,
                            output_tokens,
                            cache_read_tokens,
                            cache_write_tokens,
                            cache_write_1h_tokens,
                            rates,
                        );
                        (cost, saved, true)
                    }
                    None => (0.0, 0.0, false),
                }
            } else {
                (0.0, 0.0, failover || !reported_only || ctx.price.is_some())
            };
        let client = if ctx.client.is_empty() {
            observability::normalize_client(&ctx.agent, None).to_owned()
        } else {
            ctx.client.clone()
        };
        let ev = UsageEvent {
            time_unix_ms: now_ms(),
            provider: ctx.provider.clone(),
            group: ctx.group.clone(),
            agent: ctx.agent.clone(),
            client,
            caller: ctx.caller.clone(),
            model: ctx.model.clone(),
            request_model: ctx.request_model.clone(),
            account: ctx.account.clone(),
            route: ctx.route.clone(),
            status,
            failed,
            failover,
            input_bytes: ctx.input_bytes,
            output_bytes,
            input_tokens,
            output_tokens,
            reported_total_tokens: reported_only.then(|| tokens.total()).flatten(),
            cache_read_tokens,
            cache_write_tokens,
            estimated_input_tokens,
            estimated_output_tokens,
            estimated,
            cost_usd,
            cache_saved_usd,
            priced,
            ttfb_ms: ctx.ttfb_ms,
            duration_ms,
        };
        let usage_reported = !tokens.is_empty();
        let usage_complete = keep_reported && tokens.usage_complete();
        self.record_event(LedgerEvent {
            failure_reason: (policy == CompletionPolicy::WrappedError)
                .then(|| "upstream_error_in_200".to_owned()),
            usage_unknown_reason: (!completed_ok && !usage_complete).then(|| {
                tokens
                    .unknown_reason
                    .unwrap_or(if usage_reported {
                        "partial_usage"
                    } else {
                        "unreported_by_upstream"
                    })
                    .to_owned()
            }),
            observed_usage: (usage_reported && !usage_complete).then(|| ObservedUsage {
                input_tokens: tokens.input(),
                output_tokens: tokens.output(),
                total_tokens: tokens.total(),
                cache_read_tokens: tokens.cache_read(),
                cache_write_tokens: tokens.cache_write(),
            }),
            usage_reported,
            usage_complete,
            event: ev,
            cache_write_1h_tokens,
        });
        RecordedUsage {
            priced,
            input_tokens,
            output_tokens,
            cache_read_tokens,
            cache_write_tokens,
            cost_usd,
            cache_saved_usd,
        }
    }

    /// Returns `(total_tokens, total_requests)` for `<provider>/<model>` (used by `usage` routing).
    pub fn target_usage(&self, provider: &str, model: &str) -> (u64, u64) {
        let state = self.lock_synced(false);
        let total = provider.len() + 1 + model.len();
        if total <= 256 {
            let mut stack = [0u8; 256];
            let p = provider.as_bytes();
            let m = model.as_bytes();
            stack[..p.len()].copy_from_slice(p);
            stack[p.len()] = b'/';
            stack[p.len() + 1..total].copy_from_slice(m);
            let key = std::str::from_utf8(&stack[..total]).expect("valid utf-8 key");
            if let Some(b) = state.snapshot.by_target.get(key) {
                return (b.total_tokens(), b.requests);
            }
            return (0, 0);
        }
        let key = format!("{provider}/{model}");
        if let Some(b) = state.snapshot.by_target.get(&key) {
            return (b.total_tokens(), b.requests);
        }
        (0, 0)
    }

    /// Returns total tokens consumed by `provider` since `window_start_ms` (used by `pace` routing).
    pub fn provider_window_usage(&self, provider: &str, window_start_ms: u128) -> u64 {
        let batches = self
            .lock_synced(false)
            .window_events
            .budget_batches(window_start_ms);
        WindowHistory::budget_since(&batches, window_start_ms, provider, false).0
    }

    /// Returns `(total_tokens, total_cost_usd)` consumed by `caller` since `window_start_ms`.
    pub fn caller_window_usage(&self, caller: &str, window_start_ms: u128) -> (u64, f64) {
        let batches = self
            .lock_synced(false)
            .window_events
            .budget_batches(window_start_ms);
        WindowHistory::budget_since(&batches, window_start_ms, caller, true)
    }

    fn record_event(&self, ev: LedgerEvent) {
        // Serialize JSONL line outside the in-memory mutex to minimize critical section time.
        let new_line = self
            .queue
            .is_some()
            .then(|| serde_json::to_string(&ev).ok())
            .flatten();
        let ev = Arc::new(ev);
        let mut state = self.lock_synced(false);

        state.snapshot.apply(&ev);
        let ev_for_flusher = new_line.is_some().then(|| Arc::clone(&ev));
        let epoch = state.seen_epoch;
        let now = ev.time_unix_ms;
        state.window_events.push(ev, now);

        // Enqueue while holding `state` (same lock order `state -> queue.mu` as
        // `lock_synced`) so any event visible in `state.snapshot` / `/api/status`
        // is already queued before a concurrent `flush()` barrier can complete.
        if let (Some(line), Some(event), Some(queue)) = (new_line, ev_for_flusher, &self.queue) {
            let mut q = queue.mu.lock().expect("flusher queue poisoned");
            if q.pending.len() >= FLUSHER_QUEUE_CAP {
                q.pending.pop_front();
                if q.dropped_epoch != epoch {
                    q.dropped_epoch = epoch;
                    q.dropped_events = 0;
                }
                q.dropped_events = q.dropped_events.saturating_add(1);
            }
            q.pending.push_back(QueuedRecord { epoch, event, line });
            // A fresh record should prompt an immediate retry after permissions
            // recover, even if older entries are still waiting for usage.lock.
            q.poke = true;
            self.has_pending_io.store(true, Ordering::Release);
            queue.cv.notify_one();
        }
    }

    #[allow(dead_code)]
    pub fn snapshot(&self) -> LedgerSnapshot {
        let state = self.lock_synced(true);
        state.snapshot.clone()
    }

    pub fn window_snapshot(&self, window: TimeWindow, now_ms: u128) -> LedgerSnapshot {
        let Some(since) = window.since_ms(now_ms) else {
            return self.lock_synced(true).snapshot.clone();
        };
        let events = self.lock_synced(true).window_events.clone();
        let mut snap = LedgerSnapshot::default();
        for ev in events.since(since) {
            snap.apply(ev);
        }
        snap
    }

    fn collect_window_buckets(
        events: &WindowHistory,
        now_ms: u128,
    ) -> (WindowBucketsOwned, WindowBucketsOwned, WindowBucketsOwned) {
        let today_since = TimeWindow::Today.since_ms(now_ms).unwrap_or(0);
        let d7_since = TimeWindow::Days7.since_ms(now_ms).unwrap_or(0);
        let d30_since = TimeWindow::Days30.since_ms(now_ms).unwrap_or(0);

        let mut today = WindowBucketsOwned::default();
        let mut d7_only = WindowBucketsOwned::default();
        let mut d30_only = WindowBucketsOwned::default();

        // 0 = today, 1 = 7d only, 2 = 30d only.
        let slot = |ms: u128| {
            if ms >= today_since {
                0
            } else if ms >= d7_since {
                1
            } else {
                2
            }
        };
        let mut parts = [&mut today, &mut d7_only, &mut d30_only];
        events.fold_since(
            d30_since,
            |s| slot(s.min_ms) == slot(s.max_ms),
            |part| match part {
                WindowPart::Batch(s) => parts[slot(s.min_ms)].merge_from(&s.window),
                WindowPart::Event(ev) => parts[slot(ev.time_unix_ms)].apply(ev),
            },
        );
        (today, d7_only, d30_only)
    }

    fn windows_summary_from_parts(
        mut today: WindowBucketsOwned,
        d7_only: WindowBucketsOwned,
        d30_only: WindowBucketsOwned,
        all_snap: &LedgerSnapshot,
    ) -> Value {
        let today_json = today.to_json();
        let d7_json = if d7_only.totals.requests == 0 {
            today_json.clone()
        } else {
            today.merge_from(&d7_only);
            today.to_json()
        };
        let d30_json = if d30_only.totals.requests == 0 {
            d7_json.clone()
        } else {
            today.merge_from(&d30_only);
            today.to_json()
        };
        let mut all_json = bucket_with_cache_metrics(&all_snap.totals);
        all_json["by_provider"] = buckets_with_metrics(&all_snap.by_provider);
        all_json["by_model"] = buckets_with_metrics(&all_snap.by_model);
        all_json["by_client"] = buckets_with_metrics(&all_snap.by_client);

        json!({
            "today": today_json,
            "7d": d7_json,
            "30d": d30_json,
            "all": all_json,
        })
    }

    fn build_status_json_from_snapshot(&self, snap: &LedgerSnapshot, seen_epoch: u64) -> Value {
        let dropped_events = self
            .queue
            .as_ref()
            .and_then(|queue| {
                let q = queue.mu.lock().ok()?;
                (q.dropped_epoch == seen_epoch).then_some(q.dropped_events)
            })
            .unwrap_or(0);
        let lock_state = LockState::from_u8(self.lock_state.load(Ordering::Acquire));
        let lock_status = if self.persistence_degraded {
            "degraded"
        } else if self.queue.is_none() {
            "in_memory"
        } else {
            lock_state.as_str()
        };
        let flush_failed = self.last_flush_failed.load(Ordering::Acquire);
        let pending_io = self.has_pending_io.load(Ordering::Acquire);
        let persistence_status = if self.persistence_degraded {
            "degraded"
        } else if self.queue.is_none() {
            "in_memory"
        } else if dropped_events > 0 {
            "dropped"
        } else if flush_failed {
            "pending_retry"
        } else {
            "active"
        };
        let disk_synced = self.queue.is_some()
            && !self.persistence_degraded
            && dropped_events == 0
            && !flush_failed
            && !pending_io
            && lock_state == LockState::Locked;
        let mut out = json!({
            "totals": bucket_with_cache_metrics(&snap.totals),
            "by_provider": buckets_with_metrics(&snap.by_provider),
            "by_group": buckets_with_metrics(&snap.by_group),
            "by_agent": buckets_with_metrics(&snap.by_agent),
            "by_model": buckets_with_metrics(&snap.by_model),
            "by_client": buckets_with_metrics(&snap.by_client),
            "by_account": buckets_with_metrics(&snap.by_account),
            "by_target": buckets_with_metrics(&snap.by_target),
            "by_caller": buckets_with_metrics(&snap.by_caller),
            "cache": cache_summary_json(&snap.totals),
            "jsonl_path": self.jsonl_path.as_ref().map(|p| p.display().to_string()),
            "state_path": self.state_path.as_ref().map(|p| p.display().to_string()),
            "persistence_status": persistence_status,
            "lock_status": lock_status,
            "disk_synced": disk_synced,
            "dropped_events": dropped_events,
        });
        if self.persistence_degraded {
            out["persistence_degraded"] = json!(true);
        }
        out
    }

    pub fn windows_summary_json(&self, now_ms: u128) -> Value {
        let (events, all_snap) = {
            let state = self.lock_synced(true);
            (state.window_events.clone(), state.snapshot.clone())
        };
        let (today, d7_only, d30_only) = Self::collect_window_buckets(&events, now_ms);
        Self::windows_summary_from_parts(today, d7_only, d30_only, &all_snap)
    }

    /// Capture totals and shared event references under one lock and epoch check.
    /// Window aggregation and serialization run after releasing the writer mutex.
    pub fn status_bundle(
        &self,
        reg: &crate::registry::Registry,
        upstream_quotas: &[UpstreamQuotaResult],
        now_ms: u128,
    ) -> (Value, Value, BurnRate) {
        let (snap, seen_epoch, events) = {
            let state = self.lock_synced(true);
            (
                state.snapshot.clone(),
                state.seen_epoch,
                state.window_events.clone(),
            )
        };
        let (today, d7_only, d30_only) = Self::collect_window_buckets(&events, now_ms);
        let burn_rate = burn_rate_from_history(&events, reg, upstream_quotas, now_ms);
        let mut usage_ledger = self.build_status_json_from_snapshot(&snap, seen_epoch);
        if let Some(obj) = usage_ledger.as_object_mut() {
            let by_auth = by_auth_breakdown(reg, &snap);
            obj.insert("by_auth".to_owned(), buckets_with_metrics(&by_auth));
        }
        let usage_windows = Self::windows_summary_from_parts(today, d7_only, d30_only, &snap);
        (usage_ledger, usage_windows, burn_rate)
    }

    pub fn burn_rate(
        &self,
        reg: &crate::registry::Registry,
        upstream_quotas: &[UpstreamQuotaResult],
        now_ms: u128,
    ) -> BurnRate {
        let events = self.lock_synced(true).window_events.clone();
        burn_rate_from_history(&events, reg, upstream_quotas, now_ms)
    }

    // Verify the committed archive and scan only the unsealed tail off the
    // async executor. Management reads must never trigger compaction.
    pub async fn storage_json(&self) -> Value {
        let Some(path) = self.jsonl_path.clone() else {
            return Value::Null;
        };
        // Coalesce simultaneous status/quota polls across dashboard tabs.
        let mut cache = self.storage_cache.lock().await;
        if let Some((at, value)) = cache.as_ref()
            && at.elapsed() < Duration::from_secs(2)
        {
            return value.clone();
        }
        let result = tokio::task::spawn_blocking(move || {
            scan_rows(rotation::health(&path), |_| {}).storage_json()
        })
        .await
        .unwrap_or(Value::Null);
        *cache = Some((Instant::now(), result.clone()));
        result
    }

    #[allow(dead_code)]
    pub fn status_json(&self) -> Value {
        let (snap, seen_epoch) = {
            let state = self.lock_synced(true);
            (state.snapshot.clone(), state.seen_epoch)
        };
        self.build_status_json_from_snapshot(&snap, seen_epoch)
    }

    /// After the server drains, give the worker a final retry and wait for its
    /// actual result before deciding the process exit status.
    pub fn shutdown(&self) -> FlushOutcome {
        let Some(queue) = &self.queue else {
            return FlushOutcome::unavailable(self.persistence_degraded);
        };
        let mut slot = self.flusher_handle.lock().expect("flusher handle poisoned");
        if let Some(handle) = slot.take() {
            {
                let mut q = queue.mu.lock().expect("flusher queue poisoned");
                q.shutdown = true;
                q.flush_gen += 1;
                queue.cv.notify_one();
            }
            if handle.join().is_err() {
                return FlushOutcome::unavailable(true);
            }
        }
        let q = queue.mu.lock().expect("flusher queue poisoned");
        q.last_flush_outcome.clone()
    }
}

impl Drop for UsageLedger {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub fn cache_summary_json(b: &Bucket) -> Value {
    json!({
        "cache_read_tokens": b.cache_read_tokens,
        "cache_write_tokens": b.cache_write_tokens,
        "cache_write_1h_tokens": b.cache_write_1h_tokens,
        "hit_rate_pct": b.cache_hit_rate_pct(),
        "saved_usd": (b.cache_saved_usd * 1_000_000.0).round() / 1_000_000.0,
    })
}

pub(crate) fn bucket_with_cache_metrics(b: &Bucket) -> Value {
    let mut value = json!(b);
    value["total_tokens"] = json!(b.total_tokens());
    value["client_requests"] = json!(b.client_requests());
    value["upstream_attempts"] = json!(b.requests);
    value["cache_hit_rate_pct"] = json!(b.cache_hit_rate_pct());
    value
}

pub(crate) fn buckets_with_metrics(map: &BTreeMap<String, Bucket>) -> Value {
    let mut obj = serde_json::Map::with_capacity(map.len());
    for (k, v) in map {
        obj.insert(k.clone(), bucket_with_cache_metrics(v));
    }
    Value::Object(obj)
}

#[derive(Clone, Default)]
struct WindowBucketsOwned {
    totals: Bucket,
    by_provider: BTreeMap<String, Bucket>,
    by_model: BTreeMap<String, Bucket>,
    by_client: BTreeMap<String, Bucket>,
}

impl WindowBucketsOwned {
    fn apply(&mut self, ev: &LedgerEvent) {
        self.totals.apply_event(ev);
        if !ev.provider.is_empty() {
            apply_to_map(&mut self.by_provider, &ev.provider, ev);
        }
        if let Some(model) = ev.model.as_deref().filter(|s| !s.is_empty()) {
            apply_to_map(&mut self.by_model, model, ev);
        }
        let client_label = if ev.client.is_empty() {
            observability::normalize_client(&ev.agent, None)
        } else {
            ev.client.as_str()
        };
        apply_to_map(&mut self.by_client, client_label, ev);
    }

    fn merge_from(&mut self, other: &Self) {
        self.totals.merge_from(&other.totals);
        for (k, v) in &other.by_provider {
            if let Some(dst) = self.by_provider.get_mut(k) {
                dst.merge_from(v);
            } else {
                self.by_provider.insert(k.clone(), v.clone());
            }
        }
        for (k, v) in &other.by_model {
            if let Some(dst) = self.by_model.get_mut(k) {
                dst.merge_from(v);
            } else {
                self.by_model.insert(k.clone(), v.clone());
            }
        }
        for (k, v) in &other.by_client {
            if let Some(dst) = self.by_client.get_mut(k) {
                dst.merge_from(v);
            } else {
                self.by_client.insert(k.clone(), v.clone());
            }
        }
    }

    fn to_json(&self) -> Value {
        let mut v = bucket_with_cache_metrics(&self.totals);
        v["by_provider"] = buckets_with_metrics(&self.by_provider);
        v["by_model"] = buckets_with_metrics(&self.by_model);
        v["by_client"] = buckets_with_metrics(&self.by_client);
        v
    }
}

const BURN_RATE_WINDOW_MINS: u64 = 60;
const BURN_RATE_WINDOW_MS: u128 = BURN_RATE_WINDOW_MINS as u128 * 60_000;

fn burn_rate_cutoff(now: u128) -> u128 {
    crate::share::utc_day_window(now)
        .0
        .min(now.saturating_sub(BURN_RATE_WINDOW_MS))
}

/// Shared live and disk accounting. Keep totals and per-dimension counters so
/// disk replay can account for every relevant event without retaining the rows.
#[derive(Clone, Serialize, Deserialize)]
struct BurnRateWindow {
    now_ms: u128,
    since: u128,
    day_start: u128,
    recent_usd: f64,
    samples: u64,
    unpriced_requests: u64,
    recent_tokens: u64,
    earliest_recent_ms: Option<u128>,
    provider_today_tokens: BTreeMap<String, u64>,
    caller_today_tokens: BTreeMap<String, u64>,
}

impl BurnRateWindow {
    fn new(now_ms: u128) -> Self {
        Self {
            now_ms,
            since: now_ms.saturating_sub(BURN_RATE_WINDOW_MS),
            day_start: crate::share::utc_day_window(now_ms).0,
            recent_usd: 0.0,
            samples: 0,
            unpriced_requests: 0,
            recent_tokens: 0,
            earliest_recent_ms: None,
            provider_today_tokens: BTreeMap::new(),
            caller_today_tokens: BTreeMap::new(),
        }
    }

    fn record(&mut self, ev: &LedgerEvent) {
        let toks = ev.input_tokens.saturating_add(ev.output_tokens);
        if ev.time_unix_ms >= self.since {
            self.samples += u64::from(!ev.failover);
            self.unpriced_requests += u64::from(ev.is_unpriced_usage());
            self.recent_usd += ev.cost_usd;
            self.recent_tokens = self.recent_tokens.saturating_add(toks);
            self.earliest_recent_ms = Some(
                self.earliest_recent_ms
                    .map_or(ev.time_unix_ms, |prev| prev.min(ev.time_unix_ms)),
            );
        }
        if ev.time_unix_ms >= self.day_start {
            if !ev.provider.is_empty() {
                Self::add_tokens(&mut self.provider_today_tokens, &ev.provider, toks);
            }
            if let Some(caller) = ev.caller.as_deref() {
                Self::add_tokens(&mut self.caller_today_tokens, caller, toks);
            }
        }
    }

    /// Adds a batch summary recorded with zero cutoffs. The caller must ensure
    /// every event in the batch is inside this window's recent span and day.
    fn merge_all(&mut self, other: &Self) {
        self.samples += other.samples;
        self.unpriced_requests += other.unpriced_requests;
        self.recent_usd += other.recent_usd;
        self.recent_tokens = self.recent_tokens.saturating_add(other.recent_tokens);
        if let Some(first) = other.earliest_recent_ms {
            self.earliest_recent_ms = Some(self.earliest_recent_ms.map_or(first, |p| p.min(first)));
        }
        for (key, tokens) in &other.provider_today_tokens {
            Self::add_tokens(&mut self.provider_today_tokens, key, *tokens);
        }
        for (key, tokens) in &other.caller_today_tokens {
            Self::add_tokens(&mut self.caller_today_tokens, key, *tokens);
        }
    }

    fn add_tokens(totals: &mut BTreeMap<String, u64>, key: &str, tokens: u64) {
        if let Some(total) = totals.get_mut(key) {
            *total = total.saturating_add(tokens);
        } else {
            totals.insert(key.to_owned(), tokens);
        }
    }

    fn report(
        self,
        reg: &crate::registry::Registry,
        upstream_quotas: &[UpstreamQuotaResult],
    ) -> BurnRate {
        let Self {
            now_ms,
            recent_usd,
            samples,
            unpriced_requests,
            recent_tokens,
            earliest_recent_ms,
            provider_today_tokens,
            caller_today_tokens,
            ..
        } = self;

        // A single short request is not a sustained rate. Keep the actual span
        // for display and use a one-minute floor for burst estimates.
        let elapsed_mins = match earliest_recent_ms {
            Some(first) => {
                let span_ms = now_ms.saturating_sub(first);
                (span_ms as f64 / 60_000.0).clamp(1.0, BURN_RATE_WINDOW_MINS as f64)
            }
            None => BURN_RATE_WINDOW_MINS as f64,
        };
        let observed_seconds = earliest_recent_ms.map_or(0, |first| {
            now_ms.saturating_sub(first).div_ceil(1000) as u64
        });
        let enough_data = samples >= 2 || observed_seconds >= 60;
        let tokens_per_minute = if enough_data && recent_tokens > 0 {
            ((recent_tokens as f64 / elapsed_mins) * 10.0).round() / 10.0
        } else {
            0.0
        };
        let usd_per_hour = if enough_data && recent_usd > 0.0 {
            (((recent_usd / elapsed_mins) * 60.0) * 10_000.0).round() / 10_000.0
        } else {
            0.0
        };

        // Estimate shortest time until any configured daily limit is hit at the current burn rate.
        let mut best_eta: Option<(u64, String)> = None;
        let mut consider = |eta_secs: u64, target: String| {
            if best_eta.as_ref().is_none_or(|(cur, _)| eta_secs < *cur) {
                best_eta = Some((eta_secs, target));
            }
        };

        if tokens_per_minute > 0.0 {
            for p in reg.providers.values().filter(|p| p.enabled) {
                if p.quota_reset == Some(crate::registry::QuotaReset::Daily)
                    && let Some(limit) = p.quota_limit
                {
                    let used = provider_today_tokens
                        .get(p.name.as_str())
                        .copied()
                        .unwrap_or(0);
                    let rem = limit.saturating_sub(used);
                    let eta = if rem == 0 {
                        0
                    } else {
                        ((rem as f64 / tokens_per_minute) * 60.0).round() as u64
                    };
                    consider(eta, format!("provider:{}", p.name));
                }
            }
            for c in reg.caller_keys.values() {
                if let Some(limit) = c.daily_tokens {
                    let used = caller_today_tokens
                        .get(c.name.as_str())
                        .copied()
                        .unwrap_or(0);
                    let rem = limit.saturating_sub(used);
                    let eta = if rem == 0 {
                        0
                    } else {
                        ((rem as f64 / tokens_per_minute) * 60.0).round() as u64
                    };
                    consider(eta, format!("caller:{}", c.name));
                }
            }
        }
        if usd_per_hour > 0.0 {
            for q in upstream_quotas {
                if q.ok
                    && q.unit
                        .as_deref()
                        .is_some_and(|u| u.eq_ignore_ascii_case("USD"))
                    && let Some(rem) = q.remaining
                {
                    let eta = if rem <= 0.0 {
                        0
                    } else {
                        ((rem / usd_per_hour) * 3600.0).round() as u64
                    };
                    consider(eta, format!("{}/{}", q.provider, q.group));
                }
            }
        }

        BurnRate {
            window_minutes: BURN_RATE_WINDOW_MINS,
            samples,
            observed_seconds,
            unpriced_requests,
            usd_per_hour,
            tokens_per_minute,
            estimated_daily_limit_eta_seconds: best_eta.as_ref().map(|(s, _)| *s),
            estimated_daily_limit_target: best_eta.map(|(_, t)| t),
        }
    }
}

fn burn_rate_from_history(
    events: &WindowHistory,
    reg: &crate::registry::Registry,
    upstream_quotas: &[UpstreamQuotaResult],
    now_ms: u128,
) -> BurnRate {
    let mut window = BurnRateWindow::new(now_ms);
    let (recent, day) = (window.since, window.day_start);
    // A batch summary counts every event as recent and as today, so use it only
    // when the whole batch is past both cutoffs.
    events.fold_since(
        burn_rate_cutoff(now_ms),
        |s| s.min_ms >= recent && s.min_ms >= day,
        |part| match part {
            WindowPart::Batch(s) => window.merge_all(&s.burn),
            WindowPart::Event(ev) => window.record(ev),
        },
    );
    window.report(reg, upstream_quotas)
}

#[cfg(test)]
pub fn compute_burn_rate<'a>(
    events: impl Iterator<Item = &'a LedgerEvent>,
    reg: &crate::registry::Registry,
    upstream_quotas: &[UpstreamQuotaResult],
    now_ms: u128,
) -> BurnRate {
    let mut window = BurnRateWindow::new(now_ms);
    for event in events {
        window.record(event);
    }
    window.report(reg, upstream_quotas)
}

fn csv_escape(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_owned()
    }
}

pub fn export_csv(
    window: TimeWindow,
    snap: &LedgerSnapshot,
    by_model: bool,
    by_client: bool,
    by_account: bool,
) -> String {
    export_csv_with_privacy(window, snap, by_model, by_client, by_account, None)
}

pub fn export_csv_with_privacy(
    window: TimeWindow,
    snap: &LedgerSnapshot,
    by_model: bool,
    by_client: bool,
    by_account: bool,
    privacy: Option<&crate::privacy::PrivacyVault>,
) -> String {
    let mut out = String::from(
        "window,dimension,name,requests,success,errors,status_429,status_503,failovers,input_tokens,output_tokens,cache_read_tokens,cache_write_tokens,cache_hit_rate_pct,cost_usd,cache_saved_usd\n",
    );
    let mut push_row = |dim: &str, name: &str, b: &Bucket| {
        use std::fmt::Write;
        let display_name = privacy.map(|vault| vault.redact_display(name));
        let name = display_name.as_deref().unwrap_or(name);
        let _ = writeln!(
            out,
            "{},{},{},{},{},{},{},{},{},{},{},{},{},{:.1},{:.6},{:.6}",
            window.as_str(),
            csv_escape(dim),
            csv_escape(name),
            b.requests,
            b.success,
            b.errors,
            b.status_429,
            b.status_503,
            b.failovers,
            b.input_tokens,
            b.output_tokens,
            b.cache_read_tokens,
            b.cache_write_tokens,
            b.cache_hit_rate_pct(),
            b.cost_usd,
            b.cache_saved_usd,
        );
    };
    let explicit_filter = by_model || by_client || by_account;
    if !explicit_filter {
        push_row("totals", "all", &snap.totals);
        for (k, v) in &snap.by_provider {
            push_row("provider", k, v);
        }
        for (k, v) in &snap.by_model {
            push_row("model", k, v);
        }
        for (k, v) in &snap.by_client {
            push_row("client", k, v);
        }
        for (k, v) in &snap.by_account {
            push_row("account", k, v);
        }
        for (k, v) in &snap.by_group {
            push_row("group", k, v);
        }
        for (k, v) in &snap.by_caller {
            push_row("caller", k, v);
        }
    } else {
        if by_model {
            for (k, v) in &snap.by_model {
                push_row("model", k, v);
            }
        }
        if by_client {
            for (k, v) in &snap.by_client {
                push_row("client", k, v);
            }
        }
        if by_account {
            for (k, v) in &snap.by_account {
                push_row("account", k, v);
            }
        }
    }
    out
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct LiveGatewayEndpoint {
    pid: u32,
    address: String,
    token: String,
    #[serde(default)]
    online_provider_test: bool,
}

/// Registers a running gateway instance (both managed `up` and foreground `serve`)
/// under `<config_dir>/live-gateways/` with an OS-locked sidecar so local CLI tools
/// such as `magpie-rust quota` can discover and flush the active gateway even on
/// ephemeral/custom ports (`--listen 127.0.0.1:0`) or under `share --require-key-local`.
pub struct LiveEndpointGuard {
    json_path: Option<PathBuf>,
    lock_path: Option<PathBuf>,
    _lock_file: Option<fs::File>,
}

fn normalize_loopback_probe_addr(addr: SocketAddr) -> Option<SocketAddr> {
    if addr.ip().is_unspecified() {
        Some(if addr.is_ipv6() {
            SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], addr.port()))
        } else {
            SocketAddr::from(([127, 0, 0, 1], addr.port()))
        })
    } else if addr.ip().is_loopback() {
        Some(addr)
    } else {
        None
    }
}

impl LiveEndpointGuard {
    pub fn register(
        config_dir: Option<PathBuf>,
        listen: SocketAddr,
        token: &str,
        online_provider_test: bool,
    ) -> Self {
        let Some(probe_addr) = normalize_loopback_probe_addr(listen) else {
            return Self {
                json_path: None,
                lock_path: None,
                _lock_file: None,
            };
        };
        let Some(dir) = config_dir.filter(|d| dir_usable(d)) else {
            return Self {
                json_path: None,
                lock_path: None,
                _lock_file: None,
            };
        };
        let live_dir = dir.join("live-gateways");
        if fs::create_dir_all(&live_dir).is_err() {
            return Self {
                json_path: None,
                lock_path: None,
                _lock_file: None,
            };
        }
        let pid = std::process::id();
        let stem = format!("{pid}-{}", probe_addr.port());
        let lock_path = live_dir.join(format!("{stem}.lock"));
        let json_path = live_dir.join(format!("{stem}.json"));

        let Ok(lock_file) = open_lock_file(&lock_path) else {
            return Self {
                json_path: None,
                lock_path: None,
                _lock_file: None,
            };
        };
        let mut locked = false;
        for attempt in 0..10 {
            if fs2::FileExt::try_lock_exclusive(&lock_file).is_ok() {
                locked = true;
                break;
            }
            if attempt < 9 {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        if !locked {
            return Self {
                json_path: None,
                lock_path: None,
                _lock_file: None,
            };
        }
        let rec = LiveGatewayEndpoint {
            pid,
            address: probe_addr.to_string(),
            token: token.to_owned(),
            online_provider_test,
        };
        let Ok(bytes) = serde_json::to_vec(&rec) else {
            return Self {
                json_path: None,
                lock_path: None,
                _lock_file: None,
            };
        };
        // Ephemeral runtime endpoint file: atomic temp+rename with 0600 permissions,
        // intentionally omitting `sync_all()` so cold startup stays ~2ms without fsync cost.
        let Ok(mut tmp) = tempfile::NamedTempFile::new_in(&live_dir) else {
            let _ = fs::remove_file(&lock_path);
            return Self {
                json_path: None,
                lock_path: None,
                _lock_file: None,
            };
        };
        if tmp.write_all(&bytes).is_err() {
            let _ = fs::remove_file(&lock_path);
            return Self {
                json_path: None,
                lock_path: None,
                _lock_file: None,
            };
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = tmp
                .as_file()
                .set_permissions(fs::Permissions::from_mode(0o600));
        }
        if tmp.persist(&json_path).is_err() {
            let _ = fs::remove_file(&lock_path);
            return Self {
                json_path: None,
                lock_path: None,
                _lock_file: None,
            };
        }
        Self {
            json_path: Some(json_path),
            lock_path: Some(lock_path),
            _lock_file: Some(lock_file),
        }
    }

    pub fn supports_online_test(&self) -> bool {
        self.json_path
            .as_deref()
            .is_some_and(private_runtime_record)
    }
}

impl Drop for LiveEndpointGuard {
    fn drop(&mut self) {
        if let Some(p) = self.json_path.take() {
            let _ = fs::remove_file(p);
        }
        drop(self._lock_file.take());
        if let Some(p) = self.lock_path.take() {
            let _ = fs::remove_file(p);
        }
    }
}

fn live_endpoint_lock_contended(error: &io::Error) -> bool {
    // Windows reports ERROR_LOCK_VIOLATION, which need not map to WouldBlock.
    // Do not treat unrelated open or locking failures as a live gateway.
    error.kind() == io::ErrorKind::WouldBlock
        || error
            .raw_os_error()
            .is_some_and(|code| fs2::lock_contended_error().raw_os_error() == Some(code))
}

fn discover_live_endpoints(dir: &Path) -> Vec<(PathBuf, LiveGatewayEndpoint)> {
    let live_dir = dir.join("live-gateways");
    let Ok(entries) = fs::read_dir(&live_dir) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let lock_path = path.with_extension("lock");
        if !fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file())
            || !fs::symlink_metadata(&lock_path).is_ok_and(|meta| meta.is_file())
        {
            continue;
        }
        let is_alive = OpenOptions::new()
            .write(true)
            .open(&lock_path)
            .ok()
            .is_some_and(|f| {
                fs2::FileExt::try_lock_exclusive(&f)
                    .is_err_and(|error| live_endpoint_lock_contended(&error))
            });
        if !is_alive {
            continue;
        }
        if let Ok(text) = fs::read_to_string(&path)
            && let Ok(ep) = serde_json::from_str::<LiveGatewayEndpoint>(&text)
            && let Ok(addr) = ep.address.parse::<SocketAddr>()
            && normalize_loopback_probe_addr(addr).is_some()
        {
            found.push((path, ep));
        }
    }
    found
}

#[cfg(unix)]
fn private_runtime_record(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;

    // SAFETY: geteuid has no arguments and does not modify memory.
    let uid = unsafe { libc::geteuid() };
    let Some(dir) = path.parent() else {
        return false;
    };
    let Some(profile) = dir.parent() else {
        return false;
    };
    [profile, dir].iter().all(|parent| {
        fs::symlink_metadata(parent)
            .is_ok_and(|meta| meta.is_dir() && meta.uid() == uid && meta.mode() & 0o022 == 0)
    }) && fs::symlink_metadata(path).is_ok_and(|meta| {
        meta.is_file() && meta.uid() == uid && meta.mode() & 0o077 == 0 && meta.nlink() == 1
    })
}

#[cfg(not(unix))]
fn private_runtime_record(_: &Path) -> bool {
    false
}

/// A legacy, ambiguous or insecure registration is never a candidate for a POST.
pub(crate) fn online_test_endpoint() -> Option<(SocketAddr, String)> {
    let dir = ledger_dir()?;
    let mut endpoints = discover_live_endpoints(&dir);
    let (path, ep) = endpoints.pop()?;
    let address = ep.address.parse::<SocketAddr>().ok()?;
    if !endpoints.is_empty()
        || !ep.online_provider_test
        || !address.ip().is_loopback()
        || path.file_name()?.to_str()? != format!("{}-{}.json", ep.pid, address.port())
        || !private_runtime_record(&path)
    {
        return None;
    }
    Some((address, ep.token))
}

/// Resolves the local gateway probe address from the active managed gateway lease,
/// `MAGPIE_RUST_LISTEN`, or `magpie.json`.
pub fn local_gateway_probe_addr() -> Option<SocketAddr> {
    let addr: SocketAddr = crate::background::active_managed_listen().or_else(|| {
        std::env::var("MAGPIE_RUST_LISTEN")
            .ok()
            .or_else(|| {
                crate::registry::load()
                    .ok()
                    .filter(|r| r.share.enabled)
                    .and_then(|r| r.share.listen)
            })
            .unwrap_or_else(|| "127.0.0.1:8787".into())
            .parse()
            .ok()
    })?;
    normalize_loopback_probe_addr(addr)
}

/// Best-effort probe of running gateway(s)' `/api/status?flush=true` so live ledger
/// entries are flushed to disk before `quota` reads aggregates or window events.
pub fn query_live_status() -> Option<Value> {
    probe_live_status().0
}

#[derive(Debug, Default)]
struct LiveFlushSummary {
    pending_events: usize,
    dropped_events: usize,
    unpersisted: bool,
}

fn probe_live_status() -> (Option<Value>, Vec<PendingUsage>, LiveFlushSummary) {
    let mut targets: Vec<(SocketAddr, Option<String>)> = ledger_dir()
        .map(|d| {
            let _ = crate::background::cleanup_stale_live_gateways_in(&d);
            discover_live_endpoints(&d)
                .into_iter()
                .filter_map(|(_, ep)| {
                    let addr = normalize_loopback_probe_addr(ep.address.parse().ok()?)?;
                    Some((addr, Some(ep.token)))
                })
                .collect()
        })
        .unwrap_or_default();
    if let Some(fallback) = local_gateway_probe_addr()
        && !targets.iter().any(|(a, _)| *a == fallback)
    {
        targets.push((fallback, None));
    }
    if targets.is_empty() {
        return (None, Vec::new(), LiveFlushSummary::default());
    }
    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return (None, Vec::new(), LiveFlushSummary::default());
    };
    let Ok(client) = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_millis(150))
        .timeout(Duration::from_millis(2_000))
        .build()
    else {
        return (None, Vec::new(), LiveFlushSummary::default());
    };
    let expected_state_path =
        ledger_dir().map(|d| d.join("usage-state.json").display().to_string());
    rt.block_on(async {
        let mut matched: Vec<Value> = Vec::new();
        let mut pending = Vec::new();
        let mut summary = LiveFlushSummary::default();
        let mut fallback_any: Option<Value> = None;
        for (probe_addr, token) in targets {
            let mut req = client.get(format!("http://{probe_addr}/api/status?flush=true"));
            if let Some(tok) = token {
                req = req.header(LOCAL_CONTROL_TOKEN_HEADER, tok);
            }
            let Ok(resp) = req.send().await else {
                continue;
            };
            let Ok(resp) = resp.error_for_status() else {
                continue;
            };
            let Ok(bytes) = resp.bytes().await else {
                continue;
            };
            let Ok(mut val) = serde_json::from_slice::<Value>(&bytes) else {
                continue;
            };
            let matches_home = expected_state_path.as_deref().is_some_and(|exp| {
                val.get("usage_ledger")
                    .and_then(|ul| ul.get("state_path"))
                    .and_then(Value::as_str)
                    == Some(exp)
            });
            if matches_home {
                if let Some(flush) = val.pointer("/usage_ledger/flush") {
                    let status = flush.get("status").and_then(Value::as_str);
                    let persisted = flush.get("persisted").and_then(Value::as_bool);
                    let degraded = flush
                        .get("degraded")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let pe = flush
                        .get("pending_events")
                        .and_then(Value::as_u64)
                        .unwrap_or(0) as usize;
                    let de = flush
                        .get("dropped_events")
                        .and_then(Value::as_u64)
                        .unwrap_or(0) as usize;
                    summary.pending_events = summary.pending_events.saturating_add(pe);
                    summary.dropped_events = summary.dropped_events.saturating_add(de);
                    if persisted == Some(false) && (status != Some("unavailable") || degraded) {
                        summary.unpersisted = true;
                    }
                }
                if let Some(overlay) = val.pointer_mut("/usage_ledger/flush/pending")
                    && let Ok(usage) = serde_json::from_value::<PendingUsage>(overlay.take())
                {
                    pending.push(usage);
                }
                matched.push(val);
            } else if fallback_any.is_none() {
                fallback_any = Some(val);
            }
        }
        let status = match matched.len() {
            0 => fallback_any,
            1 => matched.pop(),
            _ => None,
        };
        (status, pending, summary)
    })
}

/// Best-effort probe of running gateway's `/api/status` to read in-memory privacy stats.
pub fn query_live_privacy() -> Option<Value> {
    let data = query_live_status()?;
    let privacy = data.get("privacy")?.clone();
    privacy.is_object().then_some(privacy)
}

pub fn ledger_dir() -> Option<PathBuf> {
    let config = setup::config_path()?;
    Some(config.parent().unwrap_or(Path::new(".")).to_path_buf())
}

fn dir_usable(dir: &Path) -> bool {
    if dir.is_dir() {
        return true;
    }
    // Never create `/nonexistent` or unwritable roots used by isolated mock tests.
    if dir.file_name().is_some_and(|n| n == "nonexistent") {
        return false;
    }
    fs::create_dir_all(dir).is_ok()
}

fn replay_jsonl(jsonl_path: &Path) -> Option<LedgerSnapshot> {
    replay_jsonl_since(jsonl_path, None)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct JsonlReadStats {
    exists: bool,
    unreadable: bool,
    valid_lines: usize,
    corrupt_lines: usize,
    active_bytes: u64,
    rollup_records: usize,
    rollup_days: usize,
    rollup_bytes: u64,
    archive_bytes: u64,
    backup_degraded: bool,
    skipped: usize,
    slot: bool,
    recovered: bool,
}

impl JsonlReadStats {
    fn storage_json(&self) -> Value {
        json!({
            "active_bytes": self.active_bytes,
            "rotated_segments": 0,
            "rollup_days": self.rollup_days,
            "rollup_records": self.rollup_records,
            "rollup_bytes": self.rollup_bytes,
            "total_bytes": self.active_bytes.saturating_add(self.archive_bytes),
            "skipped_lines": self.skipped + self.corrupt_lines,
            "backup_used": self.recovered,
            "backup_degraded": self.backup_degraded,
            "unreadable": self.unreadable,
            "rotation_pending": self.active_bytes > rotation::limit(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiskReadHealth {
    Healthy,
    Unreadable,
    LogMissing {
        snapshot_requests: u64,
    },
    Corrupt {
        corrupt_lines: usize,
    },
    PartialRecovery {
        valid_lines: usize,
        corrupt_lines: usize,
    },
    SnapshotMismatch {
        snapshot_requests: u64,
        replayed_requests: u64,
    },
}

impl DiskReadHealth {
    fn as_str(self) -> &'static str {
        match self {
            Self::Healthy => "ok",
            Self::Unreadable => "unreadable",
            Self::LogMissing { .. } => "log_missing",
            Self::Corrupt { .. } => "corrupt",
            Self::PartialRecovery { .. } => "partial_recovery",
            Self::SnapshotMismatch { .. } => "snapshot_mismatch",
        }
    }

    fn corrupt_lines(self) -> usize {
        match self {
            Self::Healthy
            | Self::Unreadable
            | Self::LogMissing { .. }
            | Self::SnapshotMismatch { .. } => 0,
            Self::Corrupt { corrupt_lines } | Self::PartialRecovery { corrupt_lines, .. } => {
                corrupt_lines
            }
        }
    }
}

fn same_usage(a: &LedgerSnapshot, b: &LedgerSnapshot, legacy_dimensions: bool) -> bool {
    // JSON conversion and summing individual prices can round the last few bits.
    // Never apply that tolerance to integer counters, timestamps or labels.
    fn matches(a: &Bucket, b: &Bucket) -> bool {
        if a == b {
            return true;
        }
        let close = |x: f64, y: f64| (x - y).abs() <= 1e-12 * x.abs().max(y.abs());
        close(a.cost_usd, b.cost_usd)
            && close(a.cache_saved_usd, b.cache_saved_usd)
            && *a
                == Bucket {
                    cost_usd: a.cost_usd,
                    cache_saved_usd: a.cache_saved_usd,
                    ..b.clone()
                }
    }
    fn same_map(left: &BTreeMap<String, Bucket>, right: &BTreeMap<String, Bucket>) -> bool {
        left.len() == right.len()
            && left
                .iter()
                .zip(right)
                .all(|((k, x), (l, y))| k == l && matches(x, y))
    }
    matches(&a.totals, &b.totals)
        && same_map(&a.by_provider, &b.by_provider)
        && same_map(&a.by_group, &b.by_group)
        && same_map(&a.by_agent, &b.by_agent)
        && same_map(&a.by_target, &b.by_target)
        && same_map(&a.by_caller, &b.by_caller)
        && (legacy_dimensions
            || (same_map(&a.by_model, &b.by_model)
                && same_map(&a.by_client, &b.by_client)
                && same_map(&a.by_account, &b.by_account)))
}

fn scan_jsonl_events(jsonl_path: &Path, visit: impl FnMut(LedgerEvent)) -> JsonlReadStats {
    scan_rows(rotation::read(jsonl_path), visit)
}

fn scan_rows(
    data: io::Result<rotation::Disk>,
    mut visit: impl FnMut(LedgerEvent),
) -> JsonlReadStats {
    let rotation::Disk {
        rows: bytes,
        mut stats,
        ..
    } = match data {
        Ok(data) => data,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return JsonlReadStats::default(),
        Err(_) => {
            return JsonlReadStats {
                exists: true,
                unreadable: true,
                ..Default::default()
            };
        }
    };
    for raw_line in bytes.split(|&b| b == b'\n') {
        let line = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
        if line.is_empty() {
            continue;
        }
        match serde_json::from_slice::<LedgerEvent>(line) {
            Ok(ev) => {
                stats.valid_lines += 1;
                visit(ev);
            }
            Err(_) => {
                stats.corrupt_lines += 1;
            }
        }
    }
    stats
}

fn for_each_jsonl_event(jsonl_path: &Path, visit: impl FnMut(LedgerEvent)) -> bool {
    let stats = scan_jsonl_events(jsonl_path, visit);
    stats.exists && !stats.unreadable
}

fn replay_jsonl_since_with_stats(
    jsonl_path: &Path,
    since_ms: Option<u128>,
) -> (LedgerSnapshot, JsonlReadStats) {
    let mut snap = LedgerSnapshot::default();
    let mut disk = rotation::read_since(jsonl_path, since_ms);
    if let Ok(data) = &mut disk
        && let Some(summary) = data.summary.take()
    {
        if let Some(cutoff) = since_ms {
            for (day, total) in summary.daily {
                if day.parse::<u128>().is_ok_and(|d| d * 86_400_000 >= cutoff) {
                    snap.merge_from(&total);
                }
            }
            data.stats.valid_lines = summary.retired.totals.requests as usize;
        } else {
            snap = summary.all;

            data.stats.valid_lines = data.stats.rollup_records;
        }
    }
    let stats = scan_rows(disk, |ev| {
        if since_ms.is_none_or(|cutoff| ev.time_unix_ms >= cutoff) {
            snap.apply(&ev);
        }
    });
    (snap, stats)
}

pub fn replay_jsonl_since(jsonl_path: &Path, since_ms: Option<u128>) -> Option<LedgerSnapshot> {
    let (snap, stats) = replay_jsonl_since_with_stats(jsonl_path, since_ms);
    if !stats.exists || stats.unreadable {
        return None;
    }
    Some(snap)
}

pub fn load_recent_usage_events(jsonl_path: &Path, limit: usize) -> Vec<LedgerEvent> {
    if limit == 0 {
        return Vec::new();
    }
    let mut buf = VecDeque::with_capacity(limit.min(512));
    for_each_jsonl_event(jsonl_path, |ev| {
        if buf.len() == limit {
            buf.pop_front();
        }
        buf.push_back(ev);
    });
    buf.into_iter().collect()
}

enum SnapshotLoad {
    Missing,
    Valid {
        saved: Box<LedgerSnapshot>,
        legacy_dimensions: bool,
    },
    Invalid,
}

fn read_snapshot_file(state_path: Option<&Path>) -> SnapshotLoad {
    let Some(path) = state_path else {
        return SnapshotLoad::Missing;
    };
    match fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str::<LedgerSnapshot>(&text) {
            Ok(snap) => {
                // All three dimensions were added together after v0.11.0.
                // Serde defaults missing maps to empty, so check key presence
                // only for a possible legacy snapshot. Explicit {} is evidence
                // and must still be compared with the log prefix.
                let legacy_dimensions = snap.totals.requests > 0
                    && snap.by_model.is_empty()
                    && snap.by_client.is_empty()
                    && snap.by_account.is_empty()
                    && serde_json::from_str::<BTreeMap<String, serde::de::IgnoredAny>>(&text)
                        .is_ok_and(|keys| {
                            ["by_model", "by_client", "by_account"]
                                .iter()
                                .all(|key| !keys.contains_key(*key))
                        });
                SnapshotLoad::Valid {
                    saved: Box::new(snap),
                    legacy_dimensions,
                }
            }
            Err(_) => SnapshotLoad::Invalid,
        },
        Err(err) if err.kind() == io::ErrorKind::NotFound => SnapshotLoad::Missing,
        Err(_) => SnapshotLoad::Invalid,
    }
}

struct QuotaDiskScan {
    snapshot: SnapshotLoad,
    prefix_matches: bool,
    all_replayed: LedgerSnapshot,
    window_replayed: Option<LedgerSnapshot>,
    burn_window: BurnRateWindow,
    today_totals: Bucket,
    stats: JsonlReadStats,
}

fn scan_ledger_for_quota(
    state_path: Option<&Path>,
    jsonl_path: Option<&Path>,
    window: TimeWindow,
    now: u128,
) -> QuotaDiskScan {
    let mut all_replayed = LedgerSnapshot::default();
    let snapshot = read_snapshot_file(state_path);
    // Compare at the snapshot boundary. A legitimately appended tail can
    // increase totals, but cannot account for a changed historical breakdown.
    let matches_prefix = |prefix: &LedgerSnapshot| {
        matches!(&snapshot, SnapshotLoad::Valid { saved, legacy_dimensions }
            if saved.totals.requests == prefix.totals.requests && same_usage(saved, prefix, *legacy_dimensions))
    };
    let mut prefix_matches = matches_prefix(&all_replayed);
    let window_since = window.since_ms(now);
    let mut window_replayed = window_since.map(|_| LedgerSnapshot::default());
    let mut burn_window = BurnRateWindow::new(now);
    let mut today_totals = Bucket::default();
    let today_since = TimeWindow::Today.since_ms(now).unwrap_or_default();

    let stats = if let Some(path) = jsonl_path {
        let earliest = burn_rate_cutoff(now).min(window_since.unwrap_or(now));
        let mut disk = rotation::quota(path, earliest, now, window);
        let mut history_count = 0;
        if let Ok(data) = &mut disk
            && let Some(summary) = data.summary.take()
        {
            // A cache hit elides the whole sealed suffix. A real empty
            // suffix also has no recent rows, so the same totals apply.
            if data.tail == 0
                && let Some(hot) = summary.hot
            {
                burn_window = hot.burn;
                burn_window.now_ms = now;
                burn_window.since = now.saturating_sub(BURN_RATE_WINDOW_MS);
                today_totals = hot.today;
            }
            all_replayed = summary.all;
            prefix_matches |= matches_prefix(&all_replayed);
            history_count = data.rows[..data.tail]
                .iter()
                .filter(|b| **b == b'\n')
                .count();
            data.stats.valid_lines = data.stats.rollup_records.saturating_sub(history_count);
        }
        let mut pos = 0;
        scan_rows(disk, |ev| {
            if pos >= history_count {
                all_replayed.apply(&ev);
                prefix_matches |= matches_prefix(&all_replayed);
            }
            pos += 1;
            if let (Some(since), Some(ws)) = (window_since, window_replayed.as_mut())
                && ev.time_unix_ms >= since
            {
                ws.apply(&ev);
            }
            if ev.time_unix_ms >= today_since {
                today_totals.apply_event(&ev);
            }
            burn_window.record(&ev);
        })
    } else {
        JsonlReadStats::default()
    };

    QuotaDiskScan {
        snapshot,
        prefix_matches,
        all_replayed,
        window_replayed,
        burn_window,
        today_totals,
        stats,
    }
}

fn resolve_quota_snapshot_and_health(
    scan: QuotaDiskScan,
) -> (LedgerSnapshot, BurnRateWindow, Bucket, DiskReadHealth) {
    let state_load = scan.snapshot;
    let stats = scan.stats;

    // Evaluate disk health identically across all-time and windowed queries so
    // snapshot fast paths or snapshot refreshes never hide log corruption/loss.
    let disk_health = if stats.unreadable {
        DiskReadHealth::Unreadable
    } else if stats.corrupt_lines > 0 && stats.valid_lines == 0 {
        DiskReadHealth::Corrupt {
            corrupt_lines: stats.corrupt_lines,
        }
    } else if stats.corrupt_lines > 0 {
        DiskReadHealth::PartialRecovery {
            valid_lines: stats.valid_lines,
            corrupt_lines: stats.corrupt_lines,
        }
    } else {
        match &state_load {
            SnapshotLoad::Valid { saved: snap, .. } => {
                if !stats.exists {
                    if snap.totals.requests > 0 {
                        DiskReadHealth::LogMissing {
                            snapshot_requests: snap.totals.requests,
                        }
                    } else {
                        DiskReadHealth::Healthy
                    }
                } else if scan.prefix_matches {
                    DiskReadHealth::Healthy
                } else {
                    DiskReadHealth::SnapshotMismatch {
                        snapshot_requests: snap.totals.requests,
                        replayed_requests: scan.all_replayed.totals.requests,
                    }
                }
            }
            SnapshotLoad::Invalid => {
                if !stats.exists {
                    DiskReadHealth::Unreadable
                } else {
                    DiskReadHealth::Healthy
                }
            }
            SnapshotLoad::Missing => DiskReadHealth::Healthy,
        }
    };

    let selected = if let Some(ws) = scan.window_replayed {
        ws
    } else {
        match state_load {
            SnapshotLoad::Valid { saved: snap, .. } => {
                let replay_supersedes = !stats.unreadable
                    && stats.exists
                    && (scan.all_replayed.totals.requests > snap.totals.requests
                        || (stats.corrupt_lines == 0
                            && scan.all_replayed.totals.requests == snap.totals.requests));
                if replay_supersedes {
                    scan.all_replayed
                } else {
                    // Preserve recoverable snapshot totals when log is missing,
                    // unreadable, corrupt, partially corrupt, or truncated.
                    *snap
                }
            }
            SnapshotLoad::Missing | SnapshotLoad::Invalid => scan.all_replayed,
        }
    };

    (selected, scan.burn_window, scan.today_totals, disk_health)
}

/// Doctor only needs persisted totals, without probing providers or exposing account names.
pub(crate) fn doctor_usage_totals() -> Option<Bucket> {
    let dir = ledger_dir()?;
    let state = dir.join("usage-state.json");
    let log = dir.join("usage.jsonl");
    let totals = load_snapshot(Some(&state), Some(&log)).totals;
    (totals.requests > 0).then_some(totals)
}

fn load_snapshot(state_path: Option<&Path>, jsonl_path: Option<&Path>) -> LedgerSnapshot {
    if let Some(path) = state_path
        && let Ok(text) = fs::read_to_string(path)
        && let Ok(snap) = serde_json::from_str::<LedgerSnapshot>(&text)
    {
        // If `usage.jsonl` grew after `usage-state.json` was written (e.g. burst
        // coalescing interrupted by SIGKILL, or atomic temp-file replacement failed
        // in a read-only dir), or if an older state file lacks `by_client`/`by_model`
        // dimensions, replay `usage.jsonl`.
        if let Some(jsonl) = jsonl_path
            && let (Ok(state_meta), Ok(jsonl_meta)) = (fs::metadata(path), fs::metadata(jsonl))
        {
            let bytes_behind = snap
                .jsonl_bytes
                .is_some_and(|recorded| jsonl_meta.len() != recorded);
            let mtime_newer = state_meta
                .modified()
                .ok()
                .zip(jsonl_meta.modified().ok())
                .is_some_and(|(sm, jm)| jm > sm);
            let missing_new_dims = snap.totals.requests > 0 && snap.by_client.is_empty();
            if (bytes_behind || mtime_newer || missing_new_dims)
                && let Some(replayed) = replay_jsonl(jsonl)
                && replayed.totals.requests >= snap.totals.requests
            {
                return replayed;
            }
        }
        return snap;
    }
    jsonl_path.and_then(replay_jsonl).unwrap_or_default()
}

fn write_snapshot(path: &Path, snap: &LedgerSnapshot) -> io::Result<()> {
    let mut data = serde_json::to_vec_pretty(snap).map_err(io::Error::other)?;
    data.push(b'\n');
    crate::paths::write_atomic(path, &data, false, Some(0o600))
}

fn load_window_events(jsonl_path: Option<&Path>) -> WindowHistory {
    let mut out = WindowHistory::default();
    let now = now_ms();
    if let Some(path) = jsonl_path {
        for_each_jsonl_event(path, |ev| {
            out.push(Arc::new(ev), now);
        });
    }
    out
}

fn now_ms() -> u128 {
    crate::share::now_unix_ms()
}

/// Aggregates usage by authentication mode (`subscription`, `api_key`, `passthrough`)
/// from per-account buckets and the active provider registry.
pub fn by_auth_breakdown(
    reg: &crate::registry::Registry,
    snap: &LedgerSnapshot,
) -> BTreeMap<String, Bucket> {
    let mut out: BTreeMap<String, Bucket> = BTreeMap::new();
    for (account_key, bucket) in &snap.by_account {
        let provider_name = account_key
            .split_once(" (")
            .map_or(account_key.as_str(), |(p, _)| p);
        let auth_class = if account_key.contains("(oauth:")
            || reg
                .providers
                .get(provider_name)
                .is_some_and(|p| p.auth == crate::registry::AuthMode::Oauth)
        {
            "subscription"
        } else if reg
            .providers
            .get(provider_name)
            .is_some_and(|p| p.auth == crate::registry::AuthMode::Passthrough)
        {
            "passthrough"
        } else {
            "api_key"
        };
        out.entry(auth_class.to_owned())
            .or_default()
            .merge_from(bucket);
    }
    out
}

struct QuotaReport {
    storage: JsonlReadStats,
    window: TimeWindow,
    snap: LedgerSnapshot,
    by_auth: BTreeMap<String, Bucket>,
    today_totals: Bucket,
    burn_rate: BurnRate,
    upstream_quotas: Vec<UpstreamQuotaResult>,
    rate_limits: Vec<RateLimitWindow>,
    cooldowns: Vec<CooldownStatus>,
    alerts: Vec<QuotaAlert>,
    oauth_providers: Vec<Value>,
    privacy_json: Value,
    live_privacy: bool,
    live_status: Option<Value>,
    jsonl: Option<PathBuf>,
    state: Option<PathBuf>,
    ledger_sync: &'static str,
    lock_status: &'static str,
    disk_read_status: &'static str,
    disk_health: DiskReadHealth,
    disk_synced: bool,
    pending_events: usize,
    corrupt_lines: usize,
    in_memory_totals: Option<Value>,
    antigravity: crate::antigravity_usage::Report,
}

fn collect_quota_report(
    reg: &crate::registry::Registry,
    window: TimeWindow,
    query_upstream: bool,
    query_antigravity: bool,
) -> Result<QuotaReport, String> {
    let now = now_ms();
    let dir = ledger_dir();
    let jsonl = dir.as_ref().map(|d| d.join("usage.jsonl"));
    let state = dir.as_ref().map(|d| d.join("usage-state.json"));

    let upstream_quotas = if query_upstream {
        crate::upstream_quota::fetch_all(reg)
    } else {
        Vec::new()
    };
    let antigravity = if query_antigravity {
        crate::antigravity_usage::fetch()
    } else {
        crate::antigravity_usage::Report::disabled()
    };

    // Flush before taking usage.lock. A gateway's in-memory snapshot can omit
    // other writers, so use the shared disk prefix plus only uncommitted events.
    let mut attempts = 0;
    let mut storage = JsonlReadStats::default();
    let (
        live_status,
        snap,
        today_totals,
        burn_window,
        dir_exists,
        lock_state,
        live_flush,
        disk_health,
    ) = loop {
        let (live_status, pending, live_flush) = probe_live_status();
        let dir_exists = dir.as_deref().is_some_and(Path::is_dir);
        let (lock_file, mut lock_state) = if let Some(d) = dir.as_deref().filter(|d| d.is_dir()) {
            let lp = d.join("usage.lock");
            match open_lock_file(&lp) {
                Ok(f) => (Some(f), LockState::Locked),
                Err(err) => (None, classify_lock_error(&lp, &err)),
            }
        } else {
            (None, LockState::Locked)
        };
        let _guard = match (&lock_file, dir.as_deref()) {
            (Some(f), Some(d)) => match FileLockGuard::lock_exclusive(f) {
                Ok(g) => Some(g),
                Err(err) => {
                    lock_state = classify_lock_error(&d.join("usage.lock"), &err);
                    None
                }
            },
            _ => None,
        };
        // A retry may have committed the overlay after the HTTP response.
        // Re-probe instead of adding the same events to the newer disk prefix.
        if !pending.is_empty() {
            let epoch =
                read_reset_epoch(dir.as_ref().map(|d| d.join("usage-reset.epoch")).as_deref());
            let bytes = jsonl
                .as_ref()
                .and_then(|p| fs::metadata(p).ok())
                .map_or(0, |m| m.len());
            if pending
                .iter()
                .any(|p| p.epoch != epoch || p.jsonl_bytes != bytes)
            {
                attempts += 1;
                if attempts >= 3 {
                    return Err("usage ledger changed during quota read, retry the command".into());
                }
                continue;
            }
        }
        let (mut snap, burn_window, mut today_totals, disk_health) = if !dir_exists {
            (
                LedgerSnapshot::default(),
                BurnRateWindow::new(now),
                Bucket::default(),
                DiskReadHealth::Healthy,
            )
        } else {
            if _guard.is_some()
                && pending.is_empty()
                && let Some(path) = &jsonl
                && let Ok(meta) = fs::symlink_metadata(path)
            {
                rotation::maintain(path, meta.len());
            }
            let scan = scan_ledger_for_quota(state.as_deref(), jsonl.as_deref(), window, now);
            storage = scan.stats;
            resolve_quota_snapshot_and_health(scan)
        };
        for overlay in pending {
            if let Some(delta) = overlay.windows.get(window.as_str()) {
                snap.merge_from(delta);
            }
            if let Some(today) = overlay.windows.get(TimeWindow::Today.as_str()) {
                today_totals.merge_from(&today.totals);
            }
        }
        if window == TimeWindow::Today {
            today_totals = snap.totals.clone();
        }
        break (
            live_status,
            snap,
            today_totals,
            burn_window,
            dir_exists,
            lock_state,
            live_flush,
            disk_health,
        );
    };
    let in_memory_live = (!dir_exists)
        .then(|| {
            live_status.as_ref().filter(|s| {
                s.get("usage_ledger").is_some_and(|ul| {
                    ul.get("persistence_status").and_then(Value::as_str) == Some("in_memory")
                        && ul.get("state_path").is_none_or(Value::is_null)
                })
            })
        })
        .flatten();
    let in_memory_totals = in_memory_live.and_then(|s| {
        s.pointer(&format!("/usage_windows/{}", window.as_str()))
            .filter(|v| v.is_object())
            .or_else(|| s.pointer("/usage_ledger/totals").filter(|v| v.is_object()))
            .cloned()
    });
    let lock_status = if dir_exists {
        lock_state.as_str()
    } else {
        "not_configured"
    };
    let disk_read_status = if dir_exists {
        disk_health.as_str()
    } else {
        "not_configured"
    };
    let corrupt_lines = disk_health.corrupt_lines();
    let disk_synced = dir_exists
        && lock_state == LockState::Locked
        && disk_health == DiskReadHealth::Healthy
        && !live_flush.unpersisted
        && live_flush.pending_events == 0
        && live_flush.dropped_events == 0;
    let ledger_sync = if !dir_exists {
        if in_memory_live.is_some() {
            "in_memory"
        } else {
            "not_configured"
        }
    } else if live_flush.unpersisted
        || live_flush.pending_events > 0
        || live_flush.dropped_events > 0
        || lock_state == LockState::Unsynchronized
        || matches!(
            disk_health,
            DiskReadHealth::Unreadable
                | DiskReadHealth::LogMissing { .. }
                | DiskReadHealth::Corrupt { .. }
                | DiskReadHealth::SnapshotMismatch { .. }
        )
    {
        "unsynchronized"
    } else if matches!(disk_health, DiskReadHealth::PartialRecovery { .. }) {
        "partial_recovery"
    } else if lock_state == LockState::ReadOnlyRecoverable {
        "readonly_unlocked"
    } else {
        "synced"
    };
    let expected_state_path = state.as_ref().map(|p| p.display().to_string());
    let live_matches_home = live_status
        .as_ref()
        .and_then(|s| s.get("usage_ledger"))
        .is_some_and(|ul| {
            expected_state_path.is_some()
                && ul.get("state_path").and_then(Value::as_str) == expected_state_path.as_deref()
        });

    let rate_limits: Vec<RateLimitWindow> = if live_matches_home {
        live_status
            .as_ref()
            .and_then(|s| s.get("rate_limits"))
            .and_then(|v| serde_json::from_value::<Vec<RateLimitWindow>>(v.clone()).ok())
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let cooldowns: Vec<CooldownStatus> = if live_matches_home {
        live_status
            .as_ref()
            .and_then(|s| s.get("cooldowns"))
            .and_then(|v| serde_json::from_value::<Vec<CooldownStatus>>(v.clone()).ok())
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let burn_rate = if live_matches_home
        && upstream_quotas.is_empty()
        && let Some(br) = live_status
            .as_ref()
            .and_then(|s| s.get("burn_rate"))
            .and_then(|v| serde_json::from_value::<BurnRate>(v.clone()).ok())
    {
        br
    } else {
        burn_window.report(reg, &upstream_quotas)
    };

    // Build a temporary ledger view only when local provider/caller limits exist so alerts
    // include local daily/weekly/monthly provider and caller budgets even when offline.
    let has_local_limits = reg
        .providers
        .values()
        .any(|p| p.enabled && p.quota_limit.is_some())
        || reg
            .caller_keys
            .values()
            .any(|c| c.daily_tokens.is_some() || c.monthly_usd.is_some());
    let local_ledger = has_local_limits.then(|| UsageLedger::open(dir.clone()));
    let alerts = observability::evaluate_alerts(
        reg,
        local_ledger.as_ref(),
        &upstream_quotas,
        &rate_limits,
        now,
    );

    let live_privacy_val = live_status
        .as_ref()
        .filter(|_| live_matches_home)
        .and_then(|s| s.get("privacy"))
        .filter(|p| p.is_object())
        .cloned();
    let live_privacy = live_privacy_val.is_some();
    let privacy_json = live_privacy_val.unwrap_or_else(|| {
        json!({
            "enabled": reg.privacy_enabled,
            "redacted_count": 0,
            "restored_count": 0,
            "unique_values": 0,
        })
    });

    let live_providers_map: BTreeMap<String, Value> = live_status
        .as_ref()
        .filter(|_| live_matches_home)
        .and_then(|s| s["providers"].as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|p| Some((p["name"].as_str()?.to_owned(), p.clone())))
                .collect()
        })
        .unwrap_or_default();
    let now_s = crate::oauth::now_unix_s();
    let oauth_providers: Vec<Value> = reg
        .providers
        .values()
        .filter(|p| p.auth == crate::registry::AuthMode::Oauth)
        .map(|p| {
            let mut pub_p = p.public_json();
            if let Some(live_oa) = live_providers_map
                .get(&p.name)
                .and_then(|lp| lp.get("oauth"))
                .filter(|v| v.is_object())
            {
                pub_p["oauth"] = live_oa.clone();
            } else if let Some(cfg) = p.oauth.as_ref() {
                pub_p["oauth"]["refresh_health"] =
                    crate::oauth::OAuthRefreshHealth::default().to_json(cfg, now_s);
            }
            pub_p
        })
        .collect();

    let by_auth = by_auth_breakdown(reg, &snap);

    Ok(QuotaReport {
        storage,
        window,
        snap,
        by_auth,
        today_totals,
        burn_rate,
        upstream_quotas,
        rate_limits,
        cooldowns,
        alerts,
        oauth_providers,
        privacy_json,
        live_privacy,
        live_status: live_matches_home.then_some(live_status).flatten(),
        jsonl,
        state,
        ledger_sync,
        lock_status,
        disk_read_status,
        disk_health,
        disk_synced,
        pending_events: live_flush.pending_events,
        corrupt_lines,
        in_memory_totals,
        antigravity,
    })
}

pub fn run_quota(args: QuotaArgs) -> Result<(), String> {
    let reg = crate::registry::load()?;
    let dir = ledger_dir();
    if args.reset {
        if let Some(dir) = dir.as_deref() {
            reset_ledger_dir(dir)?;
        }
        println!("Cleared local usage ledger.");
        return Ok(());
    }
    if args.watch {
        return run_quota_watch(&args);
    }

    let window = args.window();
    let report = collect_quota_report(&reg, window, !args.offline, args.antigravity_usage)?;

    if let Some(ExportFormat::Csv) = args.export {
        print!(
            "{}",
            export_csv(
                window,
                &report.snap,
                args.by_model,
                args.by_client,
                args.by_account,
            )
        );
        return Ok(());
    }

    if args.json || matches!(args.export, Some(ExportFormat::Json)) {
        let tasks_val = report
            .live_status
            .as_ref()
            .and_then(|s| s.get("tasks"))
            .cloned()
            .unwrap_or_else(|| json!([]));
        let current_provider = report
            .live_status
            .as_ref()
            .and_then(|s| s.get("current_provider"))
            .cloned()
            .unwrap_or(Value::Null);
        let in_flight = report
            .live_status
            .as_ref()
            .and_then(|s| s.get("in_flight"))
            .cloned()
            .unwrap_or_else(|| json!(0));
        let in_flight_breakdown = report
            .live_status
            .as_ref()
            .and_then(|s| s.get("in_flight_breakdown"))
            .cloned()
            .unwrap_or_else(|| json!({"by_provider": {}, "by_client": {}}));
        let mut out = json!({
            "ledger_storage": report.storage.storage_json(),
            "window": report.window.as_str(),
            "current_provider": current_provider,
            "in_flight": in_flight,
            "in_flight_breakdown": in_flight_breakdown,
            "totals": bucket_with_cache_metrics(&report.snap.totals),
            "by_provider": buckets_with_metrics(&report.snap.by_provider),
            "by_group": buckets_with_metrics(&report.snap.by_group),
            "by_agent": buckets_with_metrics(&report.snap.by_agent),
            "by_model": buckets_with_metrics(&report.snap.by_model),
            "by_client": buckets_with_metrics(&report.snap.by_client),
            "by_account": buckets_with_metrics(&report.snap.by_account),
            "by_auth": buckets_with_metrics(&report.by_auth),
            "by_target": buckets_with_metrics(&report.snap.by_target),
            "by_caller": buckets_with_metrics(&report.snap.by_caller),
            "cache": cache_summary_json(&report.snap.totals),
            "burn_rate": report.burn_rate,
            "upstream_quotas": report.upstream_quotas,
            "antigravity": report.antigravity,
            "rate_limits": report.rate_limits,
            "cooldowns": report.cooldowns,
            "oauth_providers": report.oauth_providers,
            "tasks": tasks_val,
            "alerts": report.alerts,
            "privacy": report.privacy_json,
            "jsonl_path": report.jsonl.as_ref().map(|p| p.display().to_string()),
            "state_path": report.state.as_ref().map(|p| p.display().to_string()),
            "ledger_sync": report.ledger_sync,
            "lock_status": report.lock_status,
            "disk_read_status": report.disk_read_status,
            "disk_synced": report.disk_synced,
            "pending_events": report.pending_events,
            "corrupt_lines": report.corrupt_lines,
        });
        if let Some(in_mem) = &report.in_memory_totals {
            let in_mem_requests = in_mem.get("requests").and_then(Value::as_u64).unwrap_or(0);
            out["in_memory_only"] = json!(true);
            out["in_memory_requests"] = json!(in_mem_requests);
            out["in_memory_totals"] = in_mem.clone();
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?
        );
        return Ok(());
    }

    print_quota_human(&report, &args);
    Ok(())
}

fn print_quota_human(report: &QuotaReport, args: &QuotaArgs) {
    let snap = &report.snap;
    let tty = io::stdout().is_terminal();
    let in_flight = report
        .live_status
        .as_ref()
        .and_then(|s| s.get("in_flight"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    println!("In-flight requests: {in_flight}");
    if let Some(dist) = report
        .live_status
        .as_ref()
        .and_then(|s| s.get("in_flight_breakdown"))
    {
        if let Some(map) = dist
            .get("by_provider")
            .and_then(Value::as_object)
            .filter(|m| !m.is_empty())
        {
            println!(
                "  by provider: {}",
                map.iter()
                    .map(|(k, v)| format!("{k}={}", v.as_u64().unwrap_or(0)))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        if let Some(map) = dist
            .get("by_client")
            .and_then(Value::as_object)
            .filter(|m| !m.is_empty())
        {
            println!(
                "  by client: {}",
                map.iter()
                    .map(|(k, v)| format!("{k}={}", v.as_u64().unwrap_or(0)))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
    }

    match report.disk_health {
        DiskReadHealth::Unreadable => {
            println!(
                "! Usage ledger log is unreadable (ledger_sync={}, disk_read_status=unreadable, disk_synced=false); counts below may be incomplete.",
                report.ledger_sync
            );
            println!();
        }
        DiskReadHealth::LogMissing { snapshot_requests } => {
            println!(
                "! Usage ledger log is missing while snapshot records {snapshot_requests} request(s) (ledger_sync={}, disk_read_status=log_missing, disk_synced=false).",
                report.ledger_sync
            );
            println!();
        }
        DiskReadHealth::Corrupt { corrupt_lines } => {
            println!(
                "! Usage ledger log is corrupt ({corrupt_lines} invalid line(s), 0 readable; ledger_sync={}, disk_synced=false).",
                report.ledger_sync
            );
            println!();
        }
        DiskReadHealth::PartialRecovery {
            valid_lines,
            corrupt_lines,
        } => {
            println!(
                "! Usage ledger partially recovered ({valid_lines} readable, {corrupt_lines} corrupt line(s) skipped; ledger_sync={}, disk_synced=false).",
                report.ledger_sync
            );
            println!();
        }
        DiskReadHealth::SnapshotMismatch {
            snapshot_requests,
            replayed_requests,
        } => {
            println!(
                "! Usage ledger snapshot and log disagree (snapshot requests={snapshot_requests}, replayed requests={replayed_requests}; ledger_sync={}, disk_read_status=snapshot_mismatch, disk_synced=false).",
                report.ledger_sync
            );
            println!();
        }
        DiskReadHealth::Healthy => {
            if report.ledger_sync == "in_memory" {
                let in_mem_req = report
                    .in_memory_totals
                    .as_ref()
                    .and_then(|v| v.get("requests"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                println!(
                    "! Usage ledger is running in-memory only (disk_synced=false; live in-memory requests: {in_mem_req}, disk requests: {}).",
                    snap.totals.requests
                );
                println!();
            } else if report.ledger_sync == "not_configured" {
                println!(
                    "! Usage ledger directory is not configured on disk (lock_status=not_configured, disk_synced=false)."
                );
                println!();
            } else if report.ledger_sync == "unsynchronized" {
                println!(
                    "! Usage ledger is unsynchronized (lock_status={}, pending_events={}, disk_synced=false).",
                    report.lock_status, report.pending_events
                );
                println!();
            } else if report.ledger_sync == "readonly_unlocked" {
                println!(
                    "! Usage ledger opened read-only without lock (lock_status=readonly_recoverable, disk_synced=false)."
                );
                println!();
            }
        }
    }

    if !report.alerts.is_empty() {
        for alert in &report.alerts {
            if tty {
                let color = if alert.severity == AlertSeverity::Critical {
                    "\x1b[31;1m"
                } else {
                    "\x1b[33;1m"
                };
                println!("{color}! {}\x1b[0m", alert.message);
            } else {
                println!("! {}", alert.message);
            }
        }
        println!();
    }

    let print_section = |title: &str, rows: Vec<(&str, &Bucket)>| {
        println!("{title}");
        println!(
            "  {:<22} {:>5} {:>5} {:>5} {:>4} {:>4} {:>8} {:>10} {:>10} {:>9} {:>9} {:>10} {:>10} {:>9} {:>4}",
            "NAME",
            "ATTEMPTS",
            "OK",
            "ERR",
            "429",
            "503",
            "FAILOVER",
            "IN TOK",
            "OUT TOK",
            "CACHE RD",
            "CACHE WR",
            "TOTAL",
            "COST",
            "SAVED",
            "EST"
        );
        if rows.is_empty() {
            println!("  (no traffic recorded)");
            return;
        }
        for (name, b) in rows {
            let in_tok = if b.estimated_input_tokens > 0 {
                format!("{}~", b.input_tokens)
            } else {
                b.input_tokens.to_string()
            };
            let out_tok = if b.estimated_output_tokens > 0 {
                format!("{}~", b.output_tokens)
            } else {
                b.output_tokens.to_string()
            };
            let cost_str = b.display_cost();
            let saved_str = if b.cache_saved_usd > 0.0 {
                pricing::format_usd(b.cache_saved_usd)
            } else {
                "-".to_owned()
            };
            let est_label = if b.estimated || b.estimated_requests > 0 {
                format!("{}", b.estimated_requests.max(1))
            } else {
                "-".to_owned()
            };
            println!(
                "  {:<22} {:>5} {:>5} {:>5} {:>4} {:>4} {:>8} {:>10} {:>10} {:>9} {:>9} {:>10} {:>10} {:>9} {:>4}",
                name,
                b.requests,
                b.success,
                b.errors,
                b.status_429,
                b.status_503,
                b.failovers,
                in_tok,
                out_tok,
                b.cache_read_tokens,
                b.cache_write_tokens,
                b.total_tokens(),
                cost_str,
                saved_str,
                est_label
            );
        }
    };

    let totals_title = match report.window {
        TimeWindow::Today => "Totals (today):",
        TimeWindow::Days7 => "Totals (7d):",
        TimeWindow::Days30 => "Totals (30d):",
        TimeWindow::All => "Totals:",
    };
    print_section(totals_title, vec![("all", &snap.totals)]);
    println!(
        "  {} client requests · {} upstream attempts",
        snap.totals.client_requests(),
        snap.totals.requests
    );
    println!("  Costs are estimates for reference only and may differ from actual billing.");
    println!(
        "  Prompt Cache: hit {:.1}%  ·  read {} / write {}  ·  est. saved {}",
        snap.totals.cache_hit_rate_pct(),
        observability::format_tokens_short(snap.totals.cache_read_tokens),
        observability::format_tokens_short(snap.totals.cache_write_tokens),
        pricing::format_usd(snap.totals.cache_saved_usd),
    );
    let eta_part = match (
        report.burn_rate.estimated_daily_limit_eta_seconds,
        report.burn_rate.estimated_daily_limit_target.as_deref(),
    ) {
        (Some(secs), Some(target)) => format!(
            "  ·  daily limit ETA: {} ({target})",
            observability::format_countdown(secs)
        ),
        _ => String::new(),
    };
    println!(
        "  Burn Rate (observed {}s): {}{eta_part}",
        report.burn_rate.observed_seconds,
        report.burn_rate.display_rate(),
    );

    let explicit_dim = args.by_model || args.by_client || args.by_account;
    if args.by_model || (!explicit_dim && !snap.by_model.is_empty()) {
        println!();
        print_section(
            "By Model:",
            snap.by_model.iter().map(|(k, v)| (k.as_str(), v)).collect(),
        );
    }
    if args.by_client || (!explicit_dim && !snap.by_client.is_empty()) {
        println!();
        print_section(
            "By Client:",
            snap.by_client
                .iter()
                .map(|(k, v)| (k.as_str(), v))
                .collect(),
        );
    }
    if args.by_account {
        println!();
        print_section(
            "By Provider / Account:",
            snap.by_account
                .iter()
                .map(|(k, v)| (k.as_str(), v))
                .collect(),
        );
    }
    if !explicit_dim {
        if !report.by_auth.is_empty()
            && (report.by_auth.contains_key("subscription") || !report.oauth_providers.is_empty())
        {
            println!();
            print_section(
                "By Auth Mode (subscription vs api_key):",
                report
                    .by_auth
                    .iter()
                    .map(|(k, v)| (k.as_str(), v))
                    .collect(),
            );
        }
        println!();
        print_section(
            "By Provider:",
            snap.by_provider
                .iter()
                .map(|(k, v)| (k.as_str(), v))
                .collect(),
        );
        println!();
        print_section(
            "By Group:",
            snap.by_group.iter().map(|(k, v)| (k.as_str(), v)).collect(),
        );
        println!();
        print_section(
            "By Agent:",
            snap.by_agent.iter().map(|(k, v)| (k.as_str(), v)).collect(),
        );
        if !snap.by_caller.is_empty() {
            println!();
            print_section(
                "By Caller:",
                snap.by_caller
                    .iter()
                    .map(|(k, v)| (k.as_str(), v))
                    .collect(),
            );
        }
    }
    if !report.upstream_quotas.is_empty() {
        println!();
        println!("Upstream Quotas:");
        println!(
            "  {:<20} {:<16} {:>12} {:>12} {:>12} {:>7} STATUS",
            "PROVIDER", "GROUP", "USED", "LIMIT", "REMAINING", "PCT"
        );
        for q in &report.upstream_quotas {
            let unit = q.unit.as_deref();
            let used = crate::upstream_quota::format_amount(q.used, unit);
            let limit = crate::upstream_quota::format_amount(q.limit, unit);
            let rem = crate::upstream_quota::format_amount(q.remaining, unit);
            let pct = q
                .used_percent
                .map(|p| format!("{p:.1}%"))
                .unwrap_or_else(|| "-".to_owned());
            let status = if q.ok {
                "ok".to_owned()
            } else {
                format!(
                    "unavailable ({})",
                    q.error.as_deref().unwrap_or("unknown error")
                )
            };
            println!(
                "  {:<20} {:<16} {:>12} {:>12} {:>12} {:>7} {}",
                q.provider, q.group, used, limit, rem, pct, status
            );
        }
    }
    if report.antigravity.status != crate::antigravity_usage::Status::Disabled {
        println!(
            "\nAntigravity account quota [{}] (source: agy usage --json; scope: external account; excluded from gateway ledger)",
            report.antigravity.status.as_str()
        );
        if let Some(groups) = &report.antigravity.groups {
            for group in groups {
                println!("  {}", group.name);
                for bucket in &group.buckets {
                    println!(
                        "    {:<16} {:>6.2}%  resets {}",
                        bucket.window, bucket.remaining_percent, bucket.reset_time
                    );
                }
            }
        } else if let Some(message) = report.antigravity.message {
            println!("  {message}");
        }
    }
    if !report.rate_limits.is_empty() {
        println!();
        println!("Upstream Rate-Limit Windows (captured passively):");
        println!(
            "  {:<20} {:<16} {:>14} {:>7} {:>12} BAR",
            "PROVIDER", "WINDOW", "REMAINING", "USED%", "RESETS IN"
        );
        for w in &report.rate_limits {
            let rem = match (w.remaining, w.limit, w.unit.as_deref()) {
                (Some(r), Some(l), Some("%")) => format!("{r:.1}/{l:.0}%"),
                (Some(r), Some(l), _) => format!("{r:.0}/{l:.0}"),
                (Some(r), None, _) => format!("{r:.0}"),
                _ => "-".to_owned(),
            };
            let pct_val = w.used_percent.unwrap_or(0.0);
            let pct_str = w
                .used_percent
                .map(|p| format!("{p:.1}%"))
                .unwrap_or_else(|| "-".to_owned());
            let reset_str = w
                .reset_in_seconds
                .map(observability::format_countdown)
                .unwrap_or_else(|| "-".to_owned());
            println!(
                "  {:<20} {:<16} {:>14} {:>7} {:>12} {}",
                w.provider,
                w.window,
                rem,
                pct_str,
                reset_str,
                observability::ascii_bar(pct_val, 14)
            );
        }
    }
    if !report.cooldowns.is_empty() {
        println!();
        println!("Account Cooldowns (active 429 Retry-After backoff):");
        println!(
            "  {:<24} {:<16} {:<12} {:>12}",
            "ACCOUNT", "GROUP", "REASON", "REMAINING"
        );
        for cd in &report.cooldowns {
            println!(
                "  {:<24} {:<16} {:<12} {:>12}",
                cd.key,
                cd.group.as_deref().unwrap_or("-"),
                cd.reason,
                observability::format_countdown(cd.remaining_seconds),
            );
        }
    }
    if !report.oauth_providers.is_empty() {
        println!();
        println!("OAuth Subscription Accounts:");
        println!(
            "  {:<18} {:<8} {:<8} {:<15} {:<12} {:<16} PLAN",
            "PROVIDER", "KIND", "SOURCE", "STATUS", "EXPIRES", "REFRESH HEALTH"
        );
        for p in &report.oauth_providers {
            let oa = &p["oauth"];
            let src = oa["import_source"]
                .as_str()
                .or_else(|| oa["provider"].as_str())
                .unwrap_or("-");
            let exp = crate::oauth::format_expires_in(oa["expires_in_seconds"].as_i64());
            let health = oa["refresh_health"]["state"].as_str().unwrap_or("ready");
            let health_cell = match oa["refresh_health"]["last_error_code"].as_str() {
                Some(code) => format!("{health} ({code})"),
                None => health.to_owned(),
            };
            println!(
                "  {:<18} {:<8} {:<8} {:<15} {:<12} {:<16} {}",
                p["name"].as_str().unwrap_or("-"),
                oa["provider"].as_str().unwrap_or("oauth"),
                src,
                oa["status"].as_str().unwrap_or("unknown"),
                exp,
                health_cell,
                oa["plan"].as_str().unwrap_or("-"),
            );
        }
    }
    if let Some(tasks) = report
        .live_status
        .as_ref()
        .and_then(|s| s["tasks"].as_array())
        && !tasks.is_empty()
    {
        println!();
        println!("Active Task Budgets:");
        println!(
            "  {:<20} {:<16} {:>7} {:>12} {:>10} BAR",
            "TASK", "REQUESTS", "PCT", "TOKENS", "COST"
        );
        for task in tasks {
            let id = task["id"].as_str().unwrap_or("-");
            let u = task["requests"]["used"].as_u64().unwrap_or(0);
            let l = task["requests"]["limit"].as_u64().unwrap_or(0);
            let pct = task["requests_used_percent"].as_f64().unwrap_or(0.0);
            let tot = task["total_tokens"].as_u64().unwrap_or(0);
            let cost_usd = task["cost_usd"].as_f64().unwrap_or(0.0);
            println!(
                "  {:<20} {:<16} {:>6.1}% {:>12} {:>10} {}",
                id,
                format!("{u}/{l}"),
                pct,
                observability::format_tokens_short(tot),
                pricing::format_usd(cost_usd),
                observability::ascii_bar(pct, 14),
            );
        }
    }
    println!();
    let priv_enabled = report.privacy_json["enabled"].as_bool().unwrap_or(false);
    let priv_redacted = report.privacy_json["redacted_count"].as_u64().unwrap_or(0);
    let priv_restored = report.privacy_json["restored_count"].as_u64().unwrap_or(0);
    if priv_enabled {
        if report.live_privacy {
            println!(
                "Privacy (this session): ON  ({priv_redacted} redacted, {priv_restored} restored; in-memory only)"
            );
        } else {
            println!("Privacy (this session): ON  (gateway stopped — start with `magpie-rust up`)");
        }
    } else {
        println!("Privacy (this session): OFF (enable with `magpie-rust privacy on`)");
    }
    if snap.totals.estimated || snap.totals.estimated_requests > 0 {
        println!("Note: ~ indicates bytes/4 estimated tokens where upstream omitted usage.");
    }
    if snap.totals.unpriced_requests > 0 {
        println!(
            "Note: Unpriced models are excluded from the estimate. Override rates with `magpie-rust price set <provider/model> --input $/M --output $/M`."
        );
    }
}

fn render_watch_frame(report: &QuotaReport, interval_secs: f64) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(2048);
    let tty = io::stdout().is_terminal();
    if tty {
        out.push_str("\x1b[2J\x1b[H");
    }
    let listen = report
        .live_status
        .as_ref()
        .and_then(|s| s["config"]["listen"].as_str())
        .unwrap_or("offline");
    let uptime = report
        .live_status
        .as_ref()
        .and_then(|s| s["uptime_s"].as_u64())
        .map(observability::format_countdown)
        .unwrap_or_else(|| "-".to_owned());
    let serving = report
        .live_status
        .as_ref()
        .and_then(|s| s["current_provider"].as_str())
        .map(|p| format!("  |  serving {p}"))
        .unwrap_or_default();
    let _ = writeln!(
        out,
        "Magpie-Rust Live Quota Monitor  |  {listen}  |  uptime {uptime}{serving}  |  refresh {interval_secs:.1}s  (Ctrl+C to exit)"
    );
    let _ = writeln!(out, "{}", "=".repeat(96));

    if !report.alerts.is_empty() {
        for alert in &report.alerts {
            if tty {
                let color = if alert.severity == AlertSeverity::Critical {
                    "\x1b[31;1m"
                } else {
                    "\x1b[33;1m"
                };
                let _ = writeln!(out, "{color}! {}\x1b[0m", alert.message);
            } else {
                let _ = writeln!(out, "! {}", alert.message);
            }
        }
        let _ = writeln!(out, "{}", "-".repeat(96));
    }

    let _ = writeln!(
        out,
        "Costs are estimates for reference only and may differ from actual billing."
    );
    let t = &report.today_totals;
    let a = &report.snap.totals;
    let _ = writeln!(
        out,
        "Today:  {} client requests / {} attempts ({} ok / {} err / {} 429)  |  in {}  out {}  cache {} ({:.1}%)  |  cost {}  saved {}",
        t.client_requests(),
        t.requests,
        t.success,
        t.errors,
        t.status_429,
        observability::format_tokens_short(t.input_tokens),
        observability::format_tokens_short(t.output_tokens),
        observability::format_tokens_short(t.cache_read_tokens),
        t.cache_hit_rate_pct(),
        t.display_cost(),
        pricing::format_usd(t.cache_saved_usd),
    );
    let _ = writeln!(
        out,
        "Total:  {} client requests / {} attempts  |  in {}  out {}  cache rd {} / wr {} ({:.1}%)  |  cost {}  saved {}",
        a.client_requests(),
        a.requests,
        observability::format_tokens_short(a.input_tokens),
        observability::format_tokens_short(a.output_tokens),
        observability::format_tokens_short(a.cache_read_tokens),
        observability::format_tokens_short(a.cache_write_tokens),
        a.cache_hit_rate_pct(),
        a.display_cost(),
        pricing::format_usd(a.cache_saved_usd),
    );
    let eta = match (
        report.burn_rate.estimated_daily_limit_eta_seconds,
        report.burn_rate.estimated_daily_limit_target.as_deref(),
    ) {
        (Some(secs), Some(target)) => format!(
            "  |  daily limit ETA: {} ({target})",
            observability::format_countdown(secs)
        ),
        _ => String::new(),
    };
    let _ = writeln!(
        out,
        "Burn (observed {}s): {}{eta}",
        report.burn_rate.observed_seconds,
        report.burn_rate.display_rate(),
    );

    if !report.cooldowns.is_empty() {
        let _ = writeln!(out, "\nActive Cooldowns (429 Retry-After):");
        for cd in &report.cooldowns {
            let grp = cd
                .group
                .as_deref()
                .map(|g| format!(" [group/{g}]"))
                .unwrap_or_default();
            let _ = writeln!(
                out,
                "  ! {:<22}{}  {}  ({} remaining)",
                cd.key,
                grp,
                cd.reason,
                observability::format_countdown(cd.remaining_seconds),
            );
        }
    }

    if !report.upstream_quotas.is_empty() || !report.rate_limits.is_empty() {
        let _ = writeln!(out, "\nQuotas & Rate-Limit Windows:");
        for q in &report.upstream_quotas {
            if !q.ok {
                continue;
            }
            let pct = q.used_percent.unwrap_or(0.0);
            let rem = crate::upstream_quota::format_amount(q.remaining, q.unit.as_deref());
            let _ = writeln!(
                out,
                "  {:<22} {} {:>5.1}%  ({rem} left)",
                format!("{}/{}", q.provider, q.group),
                observability::ascii_bar(pct, 18),
                pct,
            );
        }
        for w in &report.rate_limits {
            let pct = w.used_percent.unwrap_or(0.0);
            let reset = w
                .reset_in_seconds
                .map(|s| format!("resets in {}", observability::format_countdown(s)))
                .unwrap_or_default();
            let _ = writeln!(
                out,
                "  {:<22} {} {:>5.1}%  {reset}",
                format!("{} {}", w.provider, w.window),
                observability::ascii_bar(pct, 18),
                pct,
            );
        }
    }

    if let Some(recent) = report
        .live_status
        .as_ref()
        .and_then(|s| s["recent_requests"].as_array())
        && !recent.is_empty()
    {
        let _ = writeln!(out, "\nRecent Requests (last {}):", recent.len().min(8));
        for row in recent.iter().rev().take(8) {
            let _ = writeln!(out, "  {}", crate::status::format_trace_line(row));
        }
    }
    out
}

fn run_quota_watch(args: &QuotaArgs) -> Result<(), String> {
    let interval_secs = if args.interval.is_finite() {
        args.interval.max(0.5)
    } else {
        2.0
    };
    let sleep_dur = Duration::from_secs_f64(interval_secs);
    let window = args.window();
    let max_iters = args.iterations;
    let mut iter = 0u32;
    loop {
        let reg = crate::registry::load()?;
        let report = collect_quota_report(&reg, window, !args.offline, false)?;
        let frame = render_watch_frame(&report, interval_secs);
        let mut stdout = io::stdout().lock();
        let _ = stdout.write_all(frame.as_bytes());
        let _ = stdout.flush();
        iter += 1;
        if let Some(limit) = max_iters
            && iter >= limit
        {
            break;
        }
        std::thread::sleep(sleep_dur);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_and_hourly_writes_replay_without_double_counting() {
        let dir = tempfile::tempdir().unwrap();
        let model = "claude-sonnet-4-6";
        let mut ctx = test_ctx(
            "anthropic",
            None,
            "claude",
            None,
            Some(model),
            pricing::resolve_price(&BTreeMap::new(), "anthropic", Some(model)),
        );
        ctx.account = Some("a".into());
        let ledger = UsageLedger::open(Some(dir.path().to_owned()));
        for (hour, cost) in [(0, 3.75), (500_000, 4.875), (1_000_000, 6.0)] {
            let mut body = json!({"usage":{"input_tokens":0,"output_tokens":0,"cache_creation_input_tokens":1_000_000}});
            if hour != 0 {
                body["usage"]["cache_creation"] = json!({"ephemeral_5m_input_tokens":1_000_000-hour,"ephemeral_1h_input_tokens":hour});
            }
            let t = crate::usage::Tokens::from_json(&body);
            assert_eq!(
                ledger
                    .record_token_completion(&ctx, 200, false, 0, t, None)
                    .cost_usd,
                cost
            );
        }
        ledger.flush();
        let snap = ledger.snapshot();
        drop(ledger);
        let path = dir.path().join("usage.jsonl");
        let lines = fs::read_to_string(&path).unwrap();
        assert!(
            !lines
                .lines()
                .next()
                .unwrap()
                .contains("cache_write_1h_tokens")
        );
        assert_eq!(lines.matches("cache_write_1h_tokens").count(), 2);
        for line in lines.lines() {
            serde_json::from_str::<LedgerEvent>(line).unwrap();
        }
        fs::remove_file(dir.path().join("usage-state.json")).unwrap();
        let reopened = UsageLedger::open(Some(dir.path().to_owned()));
        let replay = reopened.snapshot();
        assert_eq!(snap.totals, replay.totals);
        for b in [
            &replay.totals,
            &replay.by_provider["anthropic"],
            &replay.by_client[&ctx.client],
            &replay.by_account["anthropic (a)"],
            &replay.by_model[model],
        ] {
            assert_eq!(
                (
                    b.requests,
                    b.input_tokens,
                    b.cache_write_tokens,
                    b.cache_write_1h_tokens,
                    b.cost_usd
                ),
                (3, 3_000_000, 3_000_000, 1_500_000, 14.625)
            );
        }
    }

    #[test]
    fn live_endpoint_discovery_requires_actual_lock_contention() {
        let dir = tempfile::tempdir().unwrap();
        let address = SocketAddr::from(([127, 0, 0, 1], 12345));
        let guard = LiveEndpointGuard::register(
            Some(dir.path().to_owned()),
            address,
            "synthetic-control-token",
            false,
        );
        let endpoints = discover_live_endpoints(dir.path());
        assert_eq!(endpoints.len(), 1);
        assert_eq!(endpoints[0].1.address, address.to_string());
        assert!(!endpoints[0].1.online_provider_test);
        #[cfg(windows)]
        assert!(!guard.supports_online_test());

        // The registration still exists, but without its lock it is stale.
        fs2::FileExt::unlock(guard._lock_file.as_ref().unwrap()).unwrap();
        assert!(guard.json_path.as_ref().unwrap().is_file());
        assert!(discover_live_endpoints(dir.path()).is_empty());
        assert!(live_endpoint_lock_contended(&fs2::lock_contended_error()));
        for kind in [
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::NotFound,
            io::ErrorKind::Other,
        ] {
            assert!(!live_endpoint_lock_contended(&io::Error::from(kind)));
        }
    }

    fn test_ctx(
        provider: &str,
        group: Option<&str>,
        agent: &str,
        caller: Option<&str>,
        model: Option<&str>,
        price: Option<pricing::ModelPrice>,
    ) -> RecordContext {
        RecordContext {
            provider: provider.into(),
            group: group.map(str::to_owned),
            agent: agent.into(),
            client: observability::normalize_client(agent, None).into(),
            caller: caller.map(str::to_owned),
            model: model.map(str::to_owned),
            request_model: model.map(str::to_owned),
            account: None,
            route: "/v1/messages".into(),
            input_bytes: 120,
            price,
            ttfb_ms: Some(12.5),
        }
    }

    /// Cached batch summaries must give exactly the same windows and burn rate
    /// as a plain scan, including batches that straddle the today, 7d, 30d,
    /// and one-hour cutoffs.
    #[test]
    fn batch_summaries_match_full_scan_across_window_cutoffs() {
        let now: u128 = 1_798_600_000_000 + 7 * 3_600_000;
        let day_start = crate::share::utc_day_window(now).0;
        let mut history = WindowHistory::default();
        let providers = ["alpha", "beta", ""];
        let callers = [Some("ann"), None, Some("bob")];
        // Dense runs around each cutoff force straddling batches; the sparse
        // runs between them fill whole batches that can use their summary.
        let mut stamps = Vec::new();
        for (center, spread) in [
            (now - 31 * DAY_MS, DAY_MS),
            (now - 30 * DAY_MS, 600_000),
            (now - 7 * DAY_MS, 600_000),
            (now - 3 * DAY_MS, DAY_MS),
            (day_start, 600_000),
            (now - BURN_RATE_WINDOW_MS, 300_000),
            (now - 60_000, 60_000),
        ] {
            for i in 0..300u128 {
                stamps.push(center - spread + 2 * spread * i / 300);
            }
        }
        stamps.sort_unstable();
        for (i, ms) in stamps.into_iter().enumerate() {
            let ev: LedgerEvent = serde_json::from_value(json!({
                "time_unix_ms": ms,
                "provider": providers[i % 3],
                "agent": "claude",
                "client": if i % 4 == 0 { "" } else { "Codex" },
                "caller": callers[i % 3],
                "model": if i % 5 == 0 { None } else { Some(format!("m{}", i % 3)) },
                "route": "/v1/messages",
                "status": ([200, 429, 503, 200])[i % 4],
                "failed": i % 7 == 0,
                "failover": i % 6 == 0,
                "input_bytes": 100,
                "output_bytes": 70,
                "input_tokens": 10 + i as u64 % 13,
                "output_tokens": 3 + i as u64 % 5,
                "cache_read_tokens": i as u64 % 3,
                "estimated_input_tokens": 0,
                "estimated_output_tokens": u64::from(i % 9 == 0),
                "cost_usd": (i % 11) as f64 * 0.000_125,
                "priced": i % 8 != 0,
            }))
            .unwrap();
            history.push(Arc::new(ev), now);
        }
        assert!(
            history
                .batches_since(0)
                .filter(|b| b.summary().is_some())
                .count()
                > 10,
            "fixture must contain full batches"
        );

        let slow_windows = {
            let since = |w: TimeWindow| w.since_ms(now).unwrap();
            let mut parts: [WindowBucketsOwned; 3] = Default::default();
            for ev in history.since(since(TimeWindow::Days30)) {
                let slot = if ev.time_unix_ms >= since(TimeWindow::Today) {
                    0
                } else if ev.time_unix_ms >= since(TimeWindow::Days7) {
                    1
                } else {
                    2
                };
                parts[slot].apply(ev);
            }
            let [a, b, c] = parts;
            UsageLedger::windows_summary_from_parts(a, b, c, &LedgerSnapshot::default())
        };
        let (a, b, c) = UsageLedger::collect_window_buckets(&history, now);
        let fast_windows =
            UsageLedger::windows_summary_from_parts(a, b, c, &LedgerSnapshot::default());
        // USD sums may differ in the last bit because addition order changes.
        assert_json_close(&fast_windows, &slow_windows, "");

        let reg = crate::registry::Registry::default();
        let slow = compute_burn_rate(history.since(burn_rate_cutoff(now)), &reg, &[], now);
        let fast = burn_rate_from_history(&history, &reg, &[], now);
        assert_eq!(fast.samples, slow.samples);
        assert_eq!(fast.unpriced_requests, slow.unpriced_requests);
        assert_eq!(fast.observed_seconds, slow.observed_seconds);
        assert_eq!(fast.tokens_per_minute, slow.tokens_per_minute);
        assert!((fast.usd_per_hour - slow.usd_per_hour).abs() < 1e-9);
        assert!(slow.samples > 0);

        // Repeated reads reuse the cached summaries and stay identical.
        let (a, b, c) = UsageLedger::collect_window_buckets(&history, now);
        let again = UsageLedger::windows_summary_from_parts(a, b, c, &LedgerSnapshot::default());
        assert_eq!(again, fast_windows);
    }

    #[test]
    fn budget_snapshot_does_not_block_writes_during_index_build() {
        let ledger = UsageLedger::open(None);
        let ctx = test_ctx("p", None, "claude", Some("bob"), Some("m"), None);
        for _ in 0..=WINDOW_BATCH_SIZE {
            ledger.record_completion(&ctx, 200, false, 1, Some(1), Some(1));
        }
        let batch = ledger
            .lock_synced(false)
            .window_events
            .budget_batches(0)
            .remove(0);
        let expected = 2 * (WINDOW_BATCH_SIZE as u64 + 1);
        assert_eq!(ledger.caller_window_usage("bob", 0).0, expected);
        assert!(batch.budget.get().is_none());
        std::thread::scope(|scope| {
            let mut reader = None;
            batch.budget.get_or_init(|| {
                // Hold the initializer open until the real query has pinned
                // this batch. It cannot return until we publish the index.
                let refs = Arc::strong_count(&batch);
                reader = Some(scope.spawn(|| ledger.caller_window_usage("bob", 0)));
                let deadline = Instant::now() + Duration::from_secs(5);
                while Arc::strong_count(&batch) == refs {
                    assert!(Instant::now() < deadline);
                    std::thread::yield_now();
                }
                let (tx, rx) = std::sync::mpsc::channel();
                let writer = &ledger;
                let context = &ctx;
                scope.spawn(move || {
                    writer.record_completion(context, 200, false, 1, Some(2), Some(1));
                    tx.send(()).unwrap();
                });
                rx.recv_timeout(Duration::from_secs(5))
                    .expect("writer blocked behind budget reader");
                BudgetSummary::default()
            });
            assert_eq!(reader.unwrap().join().unwrap().0, expected);
        });
        assert_eq!(ledger.caller_window_usage("bob", 0).0, expected + 3);
        assert!(batch.summary.get().is_none());
    }

    #[test]
    fn budget_differential_across_days_and_saturated_indexes() {
        let long = "名".repeat(1700);
        let names = ["", "bob", "中文", long.as_str(), "missing", "guest29"];
        let mut comparisons = 0;
        for saturated in [false, true] {
            let mut history = WindowHistory::default();
            let now = 20 * DAY_MS;
            for i in 0..2051usize {
                let guest = format!("guest{}", i % 31);
                let key = if i % 2 == 0 {
                    names[(i / 2) % 4]
                } else {
                    &guest
                };
                let caller = (i % 13 != 0).then_some(key);
                let tokens = if saturated {
                    [0, u64::MAX, 1 << 63, 1][i % 4]
                } else {
                    i as u64
                };
                let ev: LedgerEvent = serde_json::from_value(json!({
                    "time_unix_ms":now - (i % 3) as u128 * DAY_MS + (i * 7919 % 541) as u128,
                    "provider":key,"caller":caller,"agent":"claude","route":"/v1/messages",
                    "status":200,"failed":false,"failover":false,"input_bytes":1,"output_bytes":1,
                    "input_tokens":tokens,"output_tokens":i % 7,"estimated_input_tokens":0,
                    "estimated_output_tokens":0,"cost_usd":([0.0,-0.0,0.1,1e-18,1e9,-1e9,-0.3,1e-300,1.25][i % 9])
                })).unwrap();
                history.push(Arc::new(ev), now);
            }
            let mut cuts = std::collections::BTreeSet::from([0, u128::MAX]);
            let batches = history.budget_batches(0);
            for batch in &batches {
                let max = batch.events.iter().map(|e| e.time_unix_ms).max().unwrap();
                for t in [batch.min_ms, max] {
                    cuts.extend(t - 2..=t + 2);
                }
                for _ in 0..2 {
                    WindowHistory::budget_since(
                        std::slice::from_ref(batch),
                        batch.min_ms + 1,
                        "bob",
                        true,
                    );
                    WindowHistory::budget_since(std::slice::from_ref(batch), 0, "", false);
                }
                assert!(batch.budget_seen.get().is_none());
                assert!(batch.budget.get().is_none());
            }
            // Fill a subset of the indexes to exercise overflow scans as well.
            for batch in batches.iter().step_by(2) {
                for i in 0..18 {
                    WindowHistory::budget_since(
                        std::slice::from_ref(batch),
                        0,
                        &format!("guest{i}"),
                        true,
                    );
                }
            }
            for since in cuts {
                let snapshot = history.budget_batches(since);
                for name in names {
                    let mut expected = (0u64, 0u64, 0.0f64);
                    for ev in history.since(since) {
                        let n = ev.input_tokens.saturating_add(ev.output_tokens);
                        if ev.provider == name {
                            expected.0 = expected.0.saturating_add(n);
                        }
                        if ev.caller.as_deref() == Some(name) {
                            expected.1 = expected.1.saturating_add(n);
                            expected.2 += ev.cost_usd;
                        }
                    }
                    let p = WindowHistory::budget_since(&snapshot, since, name, false);
                    let c = WindowHistory::budget_since(&snapshot, since, name, true);
                    assert_eq!(
                        (p.0, c.0, c.1.to_bits()),
                        (expected.0, expected.1, expected.2.to_bits())
                    );
                    comparisons += 1;
                }
            }
            assert!(batches.iter().all(|b| b.summary.get().is_none()));
            assert!(
                batches
                    .iter()
                    .all(|b| b.budget.get().is_some() == (b.events.len() == WINDOW_BATCH_SIZE))
            );
        }
        assert!(comparisons >= 830, "{comparisons}");
        println!("{comparisons} budget comparisons");
    }

    /// Cached per-batch budget totals must match a plain event scan for any
    /// cutoff, including cutoffs inside a batch and out-of-order timestamps.
    #[test]
    fn budget_totals_match_plain_scan_for_every_cutoff() {
        let now: u128 = 1_798_600_000_000 + 7 * 3_600_000;
        let mut history = WindowHistory::default();
        let mut events = Vec::new();
        for i in 0..(WINDOW_BATCH_SIZE * 9 + 37) {
            // Jitter keeps timestamps out of order inside each batch.
            let ms = now - 3 * DAY_MS + (i as u128) * 60_000 - (i as u128 % 7) * 90_000;
            let provider = ["alpha", "beta", ""][i % 3];
            let caller = [Some("ann"), None, Some("bob"), Some("")][i % 4];
            let ev: LedgerEvent = serde_json::from_value(json!({
                "time_unix_ms": ms,
                "provider": provider,
                "caller": caller,
                "agent": "claude",
                "route": "/v1/messages",
                "status": 200,
                "failed": false,
                "failover": false,
                "input_bytes": 1,
                "output_bytes": 1,
                "input_tokens": if i == 150 || i == 152 { u64::MAX } else { 10 + i as u64 },
                "output_tokens": 3,
                "estimated_input_tokens": 0,
                "estimated_output_tokens": 0,
                "cost_usd": 0.1,
            }))
            .unwrap();
            let ev = Arc::new(ev);
            events.push(Arc::clone(&ev));
            history.push(ev, now);
        }
        let first = events.iter().map(|e| e.time_unix_ms).min().unwrap();
        let last = events.iter().map(|e| e.time_unix_ms).max().unwrap();
        for since in [
            0,
            first,
            first + 1,
            first + 4_567_891,
            now - DAY_MS,
            last,
            last + 1,
        ] {
            for provider in ["alpha", "beta", "", "missing"] {
                let plain: u64 = events
                    .iter()
                    .filter(|e| e.time_unix_ms >= since && e.provider == provider)
                    .fold(0u64, |n, e| {
                        n.saturating_add(e.input_tokens.saturating_add(e.output_tokens))
                    });
                let got = WindowHistory::budget_since(
                    &history.budget_batches(since),
                    since,
                    provider,
                    false,
                );
                assert_eq!(got.0, plain);
            }
            for caller in ["ann", "bob", "", "missing"] {
                let hits: Vec<_> = events
                    .iter()
                    .filter(|e| e.time_unix_ms >= since && e.caller.as_deref() == Some(caller))
                    .collect();
                let tokens: u64 = hits.iter().fold(0u64, |n, e| {
                    n.saturating_add(e.input_tokens.saturating_add(e.output_tokens))
                });
                let (got_tokens, got_cost) = WindowHistory::budget_since(
                    &history.budget_batches(since),
                    since,
                    caller,
                    true,
                );
                assert_eq!(got_tokens, tokens, "caller={caller} since={since}");
                assert_eq!(
                    got_cost,
                    hits.iter().map(|e| e.cost_usd).sum::<f64>(),
                    "caller={caller}"
                );
            }
        }
    }

    #[test]
    fn budget_rebuilds_after_same_length_replacement_truncation_and_reset() {
        let dir = tempfile::tempdir().unwrap();
        let open = || UsageLedger::open(Some(dir.path().to_path_buf()));
        let path = dir.path().join("usage.jsonl");
        let ledger = open();
        let ctx = test_ctx("mock", None, "claude", Some("ann"), Some("m"), None);
        for _ in 0..WINDOW_BATCH_SIZE {
            ledger.record_completion(&ctx, 200, false, 32, Some(10), Some(5));
        }
        assert!(ledger.flush().is_persisted());
        let tokens = 15 * WINDOW_BATCH_SIZE as u64;
        assert_eq!(ledger.caller_window_usage("ann", 0).0, tokens);
        drop(ledger);

        let data = fs::read_to_string(&path).unwrap();
        let replacement = dir.path().join("replacement");
        fs::write(
            &replacement,
            data.replace("ann", "bob").replace("mock", "peer"),
        )
        .unwrap();
        fs::rename(replacement, &path).unwrap();
        let ledger = open();
        assert_eq!(ledger.caller_window_usage("ann", 0).0, 0);
        assert_eq!(ledger.caller_window_usage("bob", 0).0, tokens);
        assert_eq!(ledger.provider_window_usage("peer", 0), tokens);
        drop(ledger);

        fs::write(&path, data.lines().next().unwrap()).unwrap();
        let ledger = open();
        assert_eq!(ledger.provider_window_usage("mock", 0), 15);
        assert_eq!(ledger.caller_window_usage("bob", 0).0, 0);
        assert_eq!(ledger.caller_window_usage("ann", 0).0, 15);
        reset_ledger_dir(dir.path()).unwrap();
        assert_eq!(ledger.caller_window_usage("ann", 0).0, 0);
    }

    fn assert_json_close(a: &Value, b: &Value, path: &str) {
        match (a, b) {
            (Value::Object(x), Value::Object(y)) => {
                assert_eq!(
                    x.keys().collect::<Vec<_>>(),
                    y.keys().collect::<Vec<_>>(),
                    "{path}"
                );
                for (k, v) in x {
                    assert_json_close(v, &y[k], &format!("{path}.{k}"));
                }
            }
            (Value::Number(x), Value::Number(y)) if x.is_f64() || y.is_f64() => {
                let (x, y) = (x.as_f64().unwrap(), y.as_f64().unwrap());
                assert!(
                    (x - y).abs() <= 1e-12 * x.abs().max(1.0),
                    "{path}: {x} vs {y}"
                );
            }
            _ => assert_eq!(a, b, "{path}"),
        }
    }

    #[test]
    fn burn_rate_retains_all_8300_samples_after_persisting() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = UsageLedger::try_open(Some(dir.path().to_path_buf())).unwrap();
        let reg = crate::registry::Registry::default();
        // Freeze both the event and report timestamps so disk I/O or UTC midnight
        // cannot change the measured window.
        let now = now_ms();
        let entry: LedgerEvent = serde_json::from_value(json!({
            "time_unix_ms": now,
            "provider": "fixture",
            "agent": "claude",
            "client": "claude",
            "caller": "example",
            "route": "/v1/messages",
            "status": 200,
            "failed": false,
            "failover": false,
            "input_bytes": 100,
            "output_bytes": 70,
            "input_tokens": 11,
            "output_tokens": 7,
            "estimated_input_tokens": 0,
            "estimated_output_tokens": 0,
        }))
        .unwrap();
        for _ in 0..8_300 {
            ledger.record_event(entry.clone());
        }
        let live = ledger.burn_rate(&reg, &[], now);
        assert_eq!((live.samples, live.tokens_per_minute), (8_300, 149_400.0));
        assert!(ledger.shutdown().is_persisted());
        drop(ledger);

        let path = dir.path().join("usage.jsonl");
        rotation::compact(&path).unwrap();
        let scan = scan_ledger_for_quota(
            Some(&dir.path().join("usage-state.json")),
            Some(&dir.path().join("usage.jsonl")),
            TimeWindow::Today,
            now,
        );
        let (snapshot, burn_window, _, health) = resolve_quota_snapshot_and_health(scan);
        assert_eq!(health, DiskReadHealth::Healthy);
        assert_eq!(snapshot.totals.requests, 8_300);
        assert_eq!(snapshot.totals.total_tokens(), 149_400);
        let disk = burn_window.report(&reg, &[]);
        let reopened = UsageLedger::try_open(Some(dir.path().to_path_buf())).unwrap();
        let after_restart = reopened.burn_rate(&reg, &[], now);
        assert_eq!(reopened.status_json()["totals"]["requests"], 8300);
        assert_eq!(
            reopened
                .window_snapshot(TimeWindow::Today, now)
                .totals
                .requests,
            8300
        );
        for burn in [disk, after_restart] {
            assert_eq!(serde_json::to_value(burn).unwrap(), json!(live));
        }
    }

    #[test]
    fn final_error_requires_complete_bounded_protocol_usage() {
        use crate::usage::{Chunk, Report, Tokens};
        use axum::{body::Bytes, http::StatusCode};

        let ledger = Arc::new(UsageLedger::open(None));
        let json = br#"{"usage":{"input_tokens":11}}"#;
        let mut oversized = json.to_vec();
        oversized.resize(crate::routes::MAX_ERROR_PEEK_BYTES + 1, b' ');
        for (body, length, eof, failed) in [
            (&json[..], None, false, false), // pending stream dropped by the client
            (json, Some(json.len() as u64 + 1), true, false),
            (json, None, true, true),
            (&oversized, None, true, false),
            (br#"{"usage":{"input_tokens":11}}junk"#, None, true, false),
            (br#"{"usage":{"prompt_tokens":11}}"#, None, true, false),
            (br#"{"usage":{"total_tokens":11}}"#, None, true, false),
        ] {
            let ctx = test_ctx("anthropic", None, "claude", None, None, None);
            let mut report = Report::new(
                "/v1/messages",
                StatusCode::TOO_MANY_REQUESTS,
                None,
                length,
                true,
            )
            .with_usage_ledger(ledger.clone(), ctx, Tokens::default());
            report.observe(&Chunk::from(Bytes::copy_from_slice(body)));
            if eof {
                report.eof();
            }
            if failed {
                report.failed();
            }
        }
        let totals = ledger.snapshot().totals;
        assert_eq!(totals.requests, 7);
        assert_eq!(totals.errors, 7);
        assert_eq!(totals.total_tokens(), 0);
        assert_eq!(totals.estimated_requests, 0);
        assert_eq!(totals.cost_usd, 0.0);
    }

    #[test]
    fn truncated_stream_preserves_provisional_counters_without_final_charges() {
        use crate::usage::{Chunk, Report, Tokens};
        let ledger = Arc::new(UsageLedger::open(None));
        let ctx = test_ctx("anthropic", None, "claude", None, None, None);
        let mut report = Report::new(
            "/v1/messages",
            axum::http::StatusCode::OK,
            None,
            None,
            false,
        )
        .with_usage_ledger(
            ledger.clone(),
            ctx,
            Tokens::from_counts(Some(11), None, None, None),
        );
        let mut frame = Chunk::from(axum::body::Bytes::from_static(b"data: {}\n\n"));
        frame.tokens = Tokens::from_counts(None, Some(3), None, None);
        report.observe(&frame);
        report.failed();
        drop(report);
        let totals = ledger.snapshot().totals;
        assert_eq!(totals.failed_usage_unknown, 1);
        assert_eq!(totals.failed_usage_zero, 0);
        assert_eq!(totals.total_tokens(), 0);
        let state = ledger.lock_synced(false);
        let event = state.window_events.since(0).next().unwrap();
        assert!(event.usage_reported && !event.usage_complete);
        assert_eq!(
            event.usage_unknown_reason.as_deref(),
            Some("truncated_stream")
        );
        let observed = event.observed_usage.as_ref().unwrap();
        assert_eq!(
            (observed.input_tokens, observed.output_tokens),
            (Some(11), Some(3))
        );
    }

    #[test]
    fn failed_attempt_usage_charges_provider_and_caller_without_estimates() {
        use crate::usage::{Chunk, Report};
        use axum::{body::Bytes, http::StatusCode};

        let dir = tempfile::tempdir().unwrap();
        let ledger = Arc::new(UsageLedger::open(Some(dir.path().to_path_buf())));
        let ctx = test_ctx(
            "anthropic",
            Some("pool"),
            "claude",
            Some("alice"),
            Some("claude-opus-5-5"),
            pricing::resolve_price(&BTreeMap::new(), "anthropic", Some("claude-opus-5-5")),
        );
        let tokens = crate::usage::Tokens::from_failed_json(
            "/v1/messages",
            br#"{"usage":{"input_tokens":3,"cache_creation_input_tokens":90000}}"#,
        )
        .unwrap();
        ledger.record_failover_usage(&ctx, 429, tokens);
        let totals = ledger.snapshot().totals;
        assert_eq!(totals.estimated_requests, 0);
        assert_eq!(totals.output_tokens, 0);
        assert_eq!(totals.cache_write_tokens, 90000);
        assert!(totals.cost_usd > 0.0);
        assert_eq!(ledger.provider_window_usage("anthropic", 0), 90003);
        assert_eq!(
            ledger.caller_window_usage("alice", 0),
            (90003, totals.cost_usd)
        );
        // A final refusal after the failed attempt charges only its own usage.
        let mut report = Report::new(
            "/v1/messages",
            StatusCode::TOO_MANY_REQUESTS,
            None,
            None,
            true,
        )
        .with_usage_ledger(ledger.clone(), ctx, crate::usage::Tokens::default());
        report.observe(&Chunk::from(Bytes::from_static(
            br#"{"usage":{"input_tokens":11}}"#,
        )));
        report.eof();
        drop(report);
        let combined = ledger.snapshot().totals;
        assert_eq!(
            (combined.requests, combined.failovers, combined.errors),
            (2, 1, 2)
        );
        assert_eq!(combined.estimated_requests, 0);
        assert_eq!(combined.output_tokens, 0);
        assert_eq!(combined.cache_write_tokens, 90000);
        assert!(combined.cost_usd > totals.cost_usd);
        assert_eq!(ledger.provider_window_usage("anthropic", 0), 90014);
        assert_eq!(
            ledger.caller_window_usage("alice", 0),
            (90014, combined.cost_usd)
        );
    }

    #[test]
    fn persists_jsonl_and_aggregates_failovers_and_tokens() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = UsageLedger::open(Some(dir.path().to_path_buf()));
        let fail_ctx = test_ctx(
            "anthropic",
            Some("opus-pool"),
            "claude",
            Some("alice"),
            Some("claude-opus-5-5"),
            pricing::resolve_price(&BTreeMap::new(), "anthropic", Some("claude-opus-5-5")),
        );
        ledger.record_failover(&fail_ctx, 429);

        let ok_ctx = test_ctx(
            "openai",
            Some("opus-pool"),
            "claude",
            Some("alice"),
            Some("gpt-5.2"),
            pricing::resolve_price(&BTreeMap::new(), "openai", Some("gpt-5.2")),
        );
        ledger.record_completion(&ok_ctx, 200, false, 400, Some(50), Some(120));
        ledger.flush();

        // Reopen from disk to prove persistence.
        let reloaded = UsageLedger::open(Some(dir.path().to_path_buf())).snapshot();
        assert_eq!(reloaded.totals.requests, 2);
        assert_eq!(reloaded.totals.success, 1);
        assert_eq!(reloaded.totals.errors, 1);
        assert_eq!(reloaded.totals.status_429, 1);
        assert_eq!(reloaded.totals.failovers, 1);
        assert_eq!(reloaded.totals.input_tokens, 50);
        assert_eq!(reloaded.totals.output_tokens, 120);
        assert_eq!(reloaded.by_provider["anthropic"].status_429, 1);
        assert_eq!(reloaded.by_provider["openai"].success, 1);
        assert_eq!(reloaded.by_group["opus-pool"].failovers, 1);
        assert_eq!(reloaded.by_agent["claude"].output_tokens, 120);
        assert_eq!(reloaded.by_client["Claude Code"].output_tokens, 120);
        assert_eq!(reloaded.by_model["gpt-5.2"].success, 1);

        // Also test JSONL replay when state file is deleted.
        fs::remove_file(dir.path().join("usage-state.json")).unwrap();
        let replayed = UsageLedger::open(Some(dir.path().to_path_buf())).snapshot();
        assert_eq!(replayed.totals.requests, 2);
        assert_eq!(replayed.by_group["opus-pool"].failovers, 1);
    }

    #[test]
    fn tracks_cache_savings_windows_burn_rate_and_csv_export() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = UsageLedger::open(Some(dir.path().to_path_buf()));
        let mut ctx = test_ctx(
            "anthropic",
            None,
            "claude",
            None,
            Some("claude-sonnet-4-6"),
            pricing::resolve_price(&BTreeMap::new(), "anthropic", Some("claude-sonnet-4-6")),
        );
        ctx.account = Some("key1/2".into());
        // 100k total input, 80k cache_read, 10k cache_write, 5k output @ $3/$15 per M
        let rec = ledger.record_completion_detailed(
            &ctx,
            200,
            false,
            1024,
            Some(100_000),
            Some(5_000),
            Some(80_000),
            Some(10_000),
            Some(420.0),
        );
        // Baseline input cost: 0.1M * $3 = $0.30
        // Actual input cost: (10k + 80k*0.1 + 10k*1.25)/1M * $3 = 30.5k/1M * $3 = $0.0915
        // Saved: $0.30 - $0.0915 = $0.2085
        assert!(
            (rec.cache_saved_usd - 0.2085).abs() < 1e-6,
            "saved={}",
            rec.cache_saved_usd
        );

        let snap = ledger.snapshot();
        assert_eq!(snap.totals.cache_read_tokens, 80_000);
        assert_eq!(snap.totals.cache_write_tokens, 10_000);
        assert_eq!(snap.totals.cache_hit_rate_pct(), 80.0);
        assert!(snap.by_account.contains_key("anthropic (key1/2)"));

        let csv = export_csv(TimeWindow::Today, &snap, true, false, false);
        assert!(csv.starts_with("window,dimension,name,requests,"));
        assert!(
            csv.contains("today,model,claude-sonnet-4-6,1,1,0,0,0,0,100000,5000,80000,10000,80.0,")
        );
    }

    #[test]
    fn embeddings_count_toward_usage_but_not_prompt_cache_rates() {
        let ledger = UsageLedger::open(None);
        let mut ctx = test_ctx("p", None, "cli", None, Some("m"), None);
        ctx.route = "/v1/embeddings".into();
        ledger.record_completion_detailed(
            &ctx,
            200,
            false,
            0,
            Some(900),
            Some(0),
            Some(90),
            None,
            None,
        );
        let mut combined = ledger.snapshot().totals;
        assert_eq!(combined.cache_hit_rate_pct(), 0.0);
        ctx.route = "/v1/chat/completions".into();
        ledger.record_completion_detailed(
            &ctx,
            200,
            false,
            0,
            Some(100),
            Some(1),
            Some(80),
            None,
            None,
        );
        let snap = ledger.snapshot();
        for bucket in [&snap.totals, &snap.by_provider["p"]] {
            assert_eq!(bucket.input_tokens, 1000);
            assert_eq!(bucket.cache_hit_rate_pct(), 80.0);
        }
        combined.merge_from(&snap.totals);
        assert_eq!(combined.cache_hit_rate_pct(), 80.0);
    }

    #[cfg(unix)]
    #[test]
    fn linked_ledger_preserves_targets_and_modes_through_record_and_reset() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let targets = root.join("中文 路径");
        fs::create_dir(&targets).unwrap();
        let names = [
            "usage.lock",
            "usage.jsonl",
            "usage-state.json",
            "usage-reset.epoch",
        ];
        for name in names {
            let target = targets.join(name);
            fs::write(&target, b"").unwrap();
            fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
            symlink(name, targets.join(format!("{name}.link"))).unwrap();
            symlink(format!("中文 路径/{name}.link"), root.join(name)).unwrap();
        }
        let ledger = UsageLedger::open(Some(root.to_path_buf()));
        let ctx = test_ctx("mock", None, "claude", None, Some("m"), None);
        ledger.record_completion(&ctx, 200, false, 32, Some(10), Some(5));
        ledger.flush();
        assert_eq!(
            fs::read_to_string(targets.join("usage.jsonl"))
                .unwrap()
                .lines()
                .count(),
            1
        );
        assert_eq!(
            load_snapshot(Some(&targets.join("usage-state.json")), None)
                .totals
                .requests,
            1
        );

        reset_ledger_dir(root).unwrap();
        assert_eq!(
            fs::read_to_string(targets.join("usage-reset.epoch")).unwrap(),
            "1\n"
        );
        assert!(fs::read(targets.join("usage.jsonl")).unwrap().is_empty());
        assert_eq!(ledger.snapshot().totals.requests, 0);
        assert_eq!(
            UsageLedger::open(Some(root.to_path_buf()))
                .snapshot()
                .totals
                .requests,
            0
        );
        ledger.record_completion(&ctx, 200, false, 32, Some(10), Some(5));
        drop(ledger);
        assert_eq!(
            UsageLedger::open(Some(root.to_path_buf()))
                .snapshot()
                .totals
                .requests,
            1
        );
        for name in names {
            assert!(root.join(name).is_symlink());
            assert!(targets.join(format!("{name}.link")).is_symlink());
            assert_eq!(
                fs::metadata(targets.join(name))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o640
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn reset_rejects_invalid_links_before_changing_any_ledger_data() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        for name in [
            "usage.lock",
            "usage.jsonl",
            "usage-state.json",
            "usage-reset.epoch",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let path = root.join(name);
            let target = root.join("target");
            symlink("target", &path).unwrap();
            for other in ["usage.jsonl", "usage-state.json", "usage-reset.epoch"] {
                if other != name {
                    fs::write(root.join(other), b"9\n").unwrap();
                }
            }
            for message in ["dangling symlink", "read-only"] {
                if message == "read-only" {
                    fs::write(&target, b"9\n").unwrap();
                    fs::set_permissions(&target, fs::Permissions::from_mode(0o444)).unwrap();
                }
                let err = reset_ledger_dir(root).unwrap_err();
                assert!(err.contains(message), "{err}");
                assert!(path.is_symlink());
                if name == "usage.jsonl" {
                    assert!(
                        open_jsonl_for_append(&path)
                            .unwrap_err()
                            .to_string()
                            .contains(message)
                    );
                }
                if name == "usage-state.json" {
                    assert!(
                        write_snapshot(&path, &LedgerSnapshot::default())
                            .unwrap_err()
                            .to_string()
                            .contains(message)
                    );
                }
                assert_eq!(target.exists(), message == "read-only");
                for other in ["usage.jsonl", "usage-state.json", "usage-reset.epoch"] {
                    if other != name || target.exists() {
                        assert_eq!(fs::read(root.join(other)).unwrap(), b"9\n");
                    }
                }
            }
        }
    }

    #[test]
    fn live_ledger_observes_external_reset_without_resurrecting_old_counts() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = UsageLedger::open(Some(dir.path().to_path_buf()));
        let ctx = test_ctx(
            "anthropic",
            None,
            "claude",
            Some("bob"),
            Some("claude-opus-5-5"),
            None,
        );

        ledger.record_completion(&ctx, 502, true, 0, None, None);
        ledger.record_completion(&ctx, 502, true, 0, None, None);
        assert_eq!(ledger.snapshot().totals.requests, 2);
        assert_eq!(ledger.snapshot().totals.errors, 2);

        // External CLI `quota --reset` while ledger is alive.
        reset_ledger_dir(dir.path()).unwrap();
        assert_eq!(ledger.snapshot().totals.requests, 0);
        assert_eq!(ledger.target_usage("anthropic", "claude-opus-5-5"), (0, 0));
        assert_eq!(ledger.provider_window_usage("anthropic", 0), 0);
        assert_eq!(ledger.caller_window_usage("bob", 0), (0, 0.0));

        // Next event must start cleanly from 1 without resurrecting old errors.
        ledger.record_completion(&ctx, 200, false, 80, Some(10), Some(5));
        ledger.flush();
        let snap = ledger.snapshot();
        assert_eq!(snap.totals.requests, 1);
        assert_eq!(snap.totals.success, 1);
        assert_eq!(snap.totals.errors, 0);
        assert_eq!(snap.totals.input_tokens, 10);
        assert_eq!(snap.totals.output_tokens, 5);
        assert_eq!(
            fs::read_to_string(dir.path().join("usage.jsonl"))
                .unwrap()
                .lines()
                .count(),
            1
        );
    }

    #[test]
    fn concurrent_records_interleaved_with_resets_stay_consistent() {
        use std::sync::Arc;
        let dir = tempfile::tempdir().unwrap();
        let ledger = Arc::new(UsageLedger::open(Some(dir.path().to_path_buf())));
        let ctx = test_ctx("mock", None, "claude", None, Some("m"), None);

        let mut handles = Vec::new();
        for _ in 0..8 {
            let l = Arc::clone(&ledger);
            let c = ctx.clone();
            handles.push(std::thread::spawn(move || {
                for _ in 0..25 {
                    l.record_completion(&c, 200, false, 32, Some(10), Some(5));
                }
            }));
        }
        let reset_dir = dir.path().to_path_buf();
        handles.push(std::thread::spawn(move || {
            for _ in 0..5 {
                reset_ledger_dir(&reset_dir).unwrap();
                std::thread::yield_now();
            }
        }));
        for h in handles {
            h.join().unwrap();
        }

        // Snapshot, usage-state.json, and usage.jsonl must all agree exactly.
        ledger.flush();
        let mem = ledger.snapshot();
        let disk = load_snapshot(
            Some(&dir.path().join("usage-state.json")),
            Some(&dir.path().join("usage.jsonl")),
        );
        let jsonl_count = fs::read_to_string(dir.path().join("usage.jsonl"))
            .map(|s| s.lines().count() as u64)
            .unwrap_or(0);
        assert_eq!(mem.totals.requests, disk.totals.requests);
        assert_eq!(mem.totals.requests, jsonl_count);
        assert_eq!(mem.totals.input_tokens, mem.totals.requests * 10);
        assert_eq!(mem.totals.output_tokens, mem.totals.requests * 5);
    }

    #[cfg(unix)]
    #[test]
    fn read_only_dir_preserves_existing_files_and_recovers_pending_jsonl_and_lock() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let ctx = test_ctx("mock", None, "claude", None, Some("m"), None);

        // Case 1: Start ledger while directory is already read-only (555), no lock or jsonl yet.
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
        let ledger = UsageLedger::open(Some(dir.path().to_path_buf()));
        ledger.record_completion(&ctx, 200, false, 32, Some(10), Some(5));
        assert_eq!(ledger.snapshot().totals.requests, 1);
        assert!(!dir.path().join("usage.lock").exists());

        // Restore write permission; next read or record must lazily acquire usage.lock and flush pending JSONL + state.
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        ledger.record_completion(&ctx, 200, false, 32, Some(10), Some(5));
        ledger.flush();
        assert!(dir.path().join("usage.lock").exists());
        assert_eq!(
            fs::read_to_string(dir.path().join("usage.jsonl"))
                .unwrap()
                .lines()
                .count(),
            2
        );
        let disk = load_snapshot(
            Some(&dir.path().join("usage-state.json")),
            Some(&dir.path().join("usage.jsonl")),
        );
        assert_eq!(disk.totals.requests, 2);

        // External reset must now coordinate cleanly through the lazily-acquired lock.
        reset_ledger_dir(dir.path()).unwrap();
        ledger.record_completion(&ctx, 200, false, 32, Some(10), Some(5));
        ledger.flush();
        assert_eq!(ledger.snapshot().totals.requests, 1);
        assert_eq!(
            fs::read_to_string(dir.path().join("usage.jsonl"))
                .unwrap()
                .lines()
                .count(),
            1
        );

        // Case 2: Existing directory & files become read-only mid-run; no corruption, full recovery on 755.
        let jsonl_path = dir.path().join("usage.jsonl");
        let state_path = dir.path().join("usage-state.json");
        let state_before = fs::read(&state_path).unwrap();
        let jsonl_before = fs::read(&jsonl_path).unwrap();

        fs::set_permissions(&jsonl_path, fs::Permissions::from_mode(0o444)).unwrap();
        fs::set_permissions(&state_path, fs::Permissions::from_mode(0o444)).unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();

        ledger.record_completion(&ctx, 200, false, 32, Some(10), Some(5));
        ledger.flush();
        assert_eq!(fs::read(&state_path).unwrap(), state_before);
        assert_eq!(fs::read(&jsonl_path).unwrap(), jsonl_before);

        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&jsonl_path, fs::Permissions::from_mode(0o644)).unwrap();
        fs::set_permissions(&state_path, fs::Permissions::from_mode(0o644)).unwrap();

        // Explicit flush / read heals pending disk writes immediately without blocking hot path.
        ledger.flush();
        let healed = ledger.snapshot();
        assert_eq!(healed.totals.requests, 2);
        assert_eq!(fs::read_to_string(&jsonl_path).unwrap().lines().count(), 2);
        let disk_healed = load_snapshot(Some(&state_path), Some(&jsonl_path));
        assert_eq!(disk_healed.totals.requests, 2);
    }

    #[test]
    fn burst_coalescing_recovers_exact_counts_from_jsonl_bytes_and_flushes_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = test_ctx(
            "anthropic",
            None,
            "claude",
            None,
            Some("claude-sonnet-4-6"),
            None,
        );
        let state_path = dir.path().join("usage-state.json");
        let jsonl_path = dir.path().join("usage.jsonl");

        {
            let ledger = UsageLedger::open(Some(dir.path().to_path_buf()));
            for _ in 0..50 {
                ledger.record_completion(&ctx, 200, false, 64, Some(10), Some(5));
            }
            // In-memory state is immediately consistent before flush.
            assert_eq!(ledger.snapshot().totals.requests, 50);
            ledger.flush();
            // After flush, `usage.jsonl` has all 50 events and `load_snapshot` matches exactly.
            assert_eq!(fs::read_to_string(&jsonl_path).unwrap().lines().count(), 50);
            let crash_recovered = load_snapshot(Some(&state_path), Some(&jsonl_path));
            assert_eq!(crash_recovered.totals.requests, 50);
            assert_eq!(crash_recovered.totals.input_tokens, 500);
            assert_eq!(crash_recovered.totals.output_tokens, 250);
        }

        // After `Drop`, `usage-state.json` itself must be flushed and up to date.
        let flushed: LedgerSnapshot =
            serde_json::from_str(&fs::read_to_string(&state_path).unwrap()).unwrap();
        assert_eq!(flushed.totals.requests, 50);
        assert_eq!(flushed.totals.input_tokens, 500);
        assert_eq!(flushed.totals.output_tokens, 250);
        assert_eq!(
            flushed.jsonl_bytes,
            Some(fs::metadata(&jsonl_path).unwrap().len())
        );
    }

    #[test]
    fn invalid_utf8_tail_bytes_preserve_all_valid_history_records() {
        let dir = tempfile::tempdir().unwrap();
        let ctx = test_ctx(
            "anthropic",
            None,
            "claude",
            None,
            Some("claude-sonnet-4-6"),
            None,
        );
        let state_path = dir.path().join("usage-state.json");
        let jsonl_path = dir.path().join("usage.jsonl");

        {
            let ledger = UsageLedger::open(Some(dir.path().to_path_buf()));
            for _ in 0..1000 {
                ledger.record_completion(&ctx, 200, false, 64, Some(10), Some(5));
            }
        }

        // Append invalid UTF-8 tail bytes and remove the snapshot cache.
        let mut f = fs::OpenOptions::new()
            .append(true)
            .open(&jsonl_path)
            .unwrap();
        f.write_all(b"\xff\xfe\x80\xc3\x28\x0a").unwrap();
        f.sync_all().unwrap();
        drop(f);
        fs::remove_file(&state_path).unwrap();

        let replayed = replay_jsonl_since(&jsonl_path, None).unwrap();
        assert_eq!(replayed.totals.requests, 1000);
        assert_eq!(replayed.totals.input_tokens, 10_000);
        assert_eq!(replayed.totals.output_tokens, 5_000);

        let today_start = TimeWindow::Today.since_ms(now_ms()).unwrap();
        let today = replay_jsonl_since(&jsonl_path, Some(today_start)).unwrap();
        assert_eq!(today.totals.requests, 1000);

        let recent = load_recent_usage_events(&jsonl_path, 5);
        assert_eq!(recent.len(), 5);

        let window = load_window_events(Some(&jsonl_path));
        assert_eq!(window.since(0).count(), 1000);

        let reopened = UsageLedger::open(Some(dir.path().to_path_buf()));
        let snap = reopened.snapshot();
        assert_eq!(snap.totals.requests, 1000);
        assert_eq!(snap.totals.input_tokens, 10_000);
    }

    #[test]
    fn status_bundle_exposes_total_tokens_and_window_breakdowns() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = UsageLedger::open(Some(dir.path().to_path_buf()));
        let ctx1 = test_ctx(
            "anthropic",
            None,
            "claude",
            None,
            Some("claude-sonnet-4-6"),
            pricing::resolve_price(&BTreeMap::new(), "anthropic", Some("claude-sonnet-4-6")),
        );
        let ctx2 = test_ctx(
            "openai",
            None,
            "codex",
            None,
            Some("gpt-5.2"),
            pricing::resolve_price(&BTreeMap::new(), "openai", Some("gpt-5.2")),
        );
        ledger.record_completion_detailed(
            &ctx1,
            200,
            false,
            200,
            Some(10_000),
            Some(1_500),
            Some(6_000),
            Some(1_000),
            Some(120.0),
        );
        ledger.record_completion_detailed(
            &ctx2,
            200,
            false,
            100,
            Some(4_000),
            Some(500),
            Some(2_000),
            Some(0),
            Some(80.0),
        );

        let reg = crate::registry::Registry::default();
        let (ul, windows, _) = ledger.status_bundle(&reg, &[], now_ms());
        assert_eq!(ul["totals"]["total_tokens"], 16_000);
        assert_eq!(ul["by_provider"]["anthropic"]["total_tokens"], 11_500);
        assert_eq!(ul["by_provider"]["anthropic"]["cache_read_tokens"], 6_000);
        assert_eq!(ul["by_provider"]["anthropic"]["cache_write_tokens"], 1_000);
        assert_eq!(ul["by_model"]["gpt-5.2"]["total_tokens"], 4_500);
        assert_eq!(windows["today"]["total_tokens"], 16_000);
        assert_eq!(
            windows["today"]["by_provider"]["anthropic"]["total_tokens"],
            11_500
        );
        assert_eq!(
            windows["today"]["by_model"]["claude-sonnet-4-6"]["total_tokens"],
            11_500
        );
        assert_eq!(
            windows["today"]["by_client"]["Codex"]["total_tokens"],
            4_500
        );
    }

    #[test]
    fn truncated_jsonl_tail_without_newline_separates_next_batch_on_restart() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl_path = dir.path().join("usage.jsonl");
        let state_path = dir.path().join("usage-state.json");
        let make_ctx = || {
            test_ctx(
                "anthropic",
                None,
                "claude",
                None,
                Some("claude-sonnet-4-6"),
                pricing::resolve_price(&BTreeMap::new(), "anthropic", Some("claude-sonnet-4-6")),
            )
        };

        {
            let ledger = UsageLedger::open(Some(dir.path().to_path_buf()));
            let ctx = make_ctx();
            ledger.record_completion(&ctx, 200, false, 100, Some(100), Some(20));
        }

        // Simulate a mid-write crash / power loss that left a partial JSON line with NO '\n'.
        {
            let mut f = fs::OpenOptions::new()
                .append(true)
                .open(&jsonl_path)
                .unwrap();
            f.write_all(br#"{"time_unix_ms":123,"provider":"broken-partial"#)
                .unwrap();
        }

        // Reopen ledger and record two new completions; the first append must insert a leading
        // newline so the new events are NOT concatenated onto the truncated line.
        {
            let ledger = UsageLedger::open(Some(dir.path().to_path_buf()));
            let ctx = make_ctx();
            ledger.record_completion(&ctx, 200, false, 100, Some(200), Some(30));
            ledger.record_completion(&ctx, 200, false, 100, Some(300), Some(40));
        }

        // Remove cached snapshot to force full JSONL replay and verify both post-restart events survived.
        let _ = fs::remove_file(&state_path);
        let replayed = replay_jsonl(&jsonl_path).expect("replay jsonl");
        assert_eq!(replayed.totals.requests, 3);
        assert_eq!(replayed.totals.input_tokens, 600);
        assert_eq!(replayed.totals.output_tokens, 90);
    }

    #[test]
    fn concurrent_writers_and_mid_run_truncated_tail_preserve_all_valid_totals() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl_path = dir.path().join("usage.jsonl");
        let state_path = dir.path().join("usage-state.json");
        let ctx_a = test_ctx("prov-a", None, "claude", None, Some("m-a"), None);
        let ctx_b = test_ctx("prov-b", None, "codex", None, Some("m-b"), None);

        let ledger_a = UsageLedger::open(Some(dir.path().to_path_buf()));
        let ledger_b = UsageLedger::open(Some(dir.path().to_path_buf()));

        // Writer A records and flushes first (sets tail_newline_verified = true).
        ledger_a.record_completion(&ctx_a, 200, false, 100, Some(10), Some(5));
        ledger_a.flush();

        // Simulate an external process crashing mid-write leaving a truncated line with NO '\n'.
        {
            let mut f = fs::OpenOptions::new()
                .append(true)
                .open(&jsonl_path)
                .unwrap();
            f.write_all(br#"{"time_unix_ms":999,"provider":"sigkill-partial"#)
                .unwrap();
        }

        // Writer A and Writer B both continue writing concurrently.
        // Writer A must notice the external file length delta, re-check trailing newline,
        // insert '\n' before its batch, and merge multi-process totals into usage-state.json.
        for _ in 0..10 {
            ledger_a.record_completion(&ctx_a, 200, false, 100, Some(10), Some(5));
            ledger_b.record_completion(&ctx_b, 200, false, 100, Some(20), Some(7));
        }
        ledger_a.flush();
        ledger_b.flush();
        drop(ledger_a);
        drop(ledger_b);

        // Both cached usage-state.json and full JSONL replay must agree on ALL 21 valid events!
        let from_state = load_snapshot(Some(&state_path), Some(&jsonl_path));
        assert_eq!(from_state.totals.requests, 21);
        assert_eq!(from_state.by_provider["prov-a"].requests, 11);
        assert_eq!(from_state.by_provider["prov-b"].requests, 10);
        assert_eq!(from_state.totals.input_tokens, 11 * 10 + 10 * 20);
        assert_eq!(from_state.totals.output_tokens, 11 * 5 + 10 * 7);

        let replayed = replay_jsonl(&jsonl_path).unwrap();
        assert_eq!(replayed.totals.requests, 21);
        assert_eq!(replayed.totals.input_tokens, from_state.totals.input_tokens);
        assert_eq!(
            replayed.totals.output_tokens,
            from_state.totals.output_tokens
        );
    }

    #[test]
    fn invalid_usage_lock_keeps_records_pending_until_lock_is_restored() {
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join("usage.lock");
        let log = dir.path().join("usage.jsonl");
        let state = dir.path().join("usage-state.json");
        fs::create_dir(&lock).unwrap();
        let ledger = UsageLedger::try_open(Some(dir.path().to_path_buf())).unwrap();
        let ctx = test_ctx("mock", None, "claude", None, Some("m"), None);
        ledger.record_completion(&ctx, 200, false, 32, Some(10), Some(5));
        let failed = ledger.flush();
        assert_eq!(failed.status, FlushStatus::PendingRetry);
        assert_eq!(failed.pending_events, 1);
        assert!(
            failed
                .check_shutdown()
                .unwrap_err()
                .contains("pending_events=1")
        );
        assert!(!log.exists());
        assert!(!state.exists());

        fs::remove_dir(&lock).unwrap();
        assert!(ledger.flush().is_persisted());
        let before = (fs::read(&log).unwrap(), fs::read(&state).unwrap());
        fs::remove_file(&lock).unwrap();
        fs::create_dir(&lock).unwrap();
        ledger.record_completion(&ctx, 200, false, 32, Some(20), Some(5));
        assert_eq!(ledger.flush().status, FlushStatus::PendingRetry);
        assert_eq!((fs::read(&log).unwrap(), fs::read(&state).unwrap()), before);
        fs::remove_dir(&lock).unwrap();
        assert!(ledger.shutdown().is_persisted());
        let replayed = replay_jsonl(&log).unwrap();
        assert_eq!(replayed.totals.requests, 2);
        assert_eq!(replayed.totals.input_tokens, 30);
    }

    #[test]
    fn overflow_remains_visible_after_replay_and_shutdown_until_epoch_reset() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = UsageLedger::open(Some(dir.path().to_path_buf()));
        let external = open_lock_file(&dir.path().join("usage.lock")).unwrap();
        let guard = FileLockGuard::lock_exclusive(&external).unwrap();
        let ctx = test_ctx("mock", None, "claude", None, Some("m"), None);
        for seq in 1..=FLUSHER_QUEUE_CAP as u64 + 3 {
            ledger.record_completion(&ctx, 200, false, 32, Some(seq), Some(5));
        }
        drop(guard);
        let outcome = ledger.flush();
        assert_eq!(outcome.status, FlushStatus::Dropped);
        assert_eq!(outcome.pending_events, 0);
        assert_eq!(outcome.dropped_events, 3);
        assert!(!outcome.is_persisted());
        assert_eq!(outcome.to_json()["status"], "dropped");
        assert!(
            outcome
                .check_shutdown()
                .unwrap_err()
                .contains("dropped_events=3")
        );
        assert_eq!(ledger.status_json()["persistence_status"], "dropped");
        assert_eq!(ledger.status_json()["dropped_events"], 3);
        let log = dir.path().join("usage.jsonl");
        let replayed = replay_jsonl(&log).unwrap();
        assert_eq!(replayed.totals.requests, FLUSHER_QUEUE_CAP as u64);
        assert_eq!(
            replayed.totals.input_tokens,
            (4..=FLUSHER_QUEUE_CAP as u64 + 3).sum::<u64>()
        );
        let peer = UsageLedger::open(Some(dir.path().to_path_buf()));
        peer.record_completion(&ctx, 200, false, 32, Some(20), Some(5));
        assert!(peer.shutdown().is_persisted());
        ledger.record_completion(&ctx, 200, false, 32, Some(30), Some(5));
        assert_eq!(ledger.flush().dropped_events, 3);
        assert_eq!(
            replay_jsonl(&log).unwrap().totals.requests,
            FLUSHER_QUEUE_CAP as u64 + 2
        );
        reset_ledger_dir(dir.path()).unwrap();
        assert!(ledger.shutdown().is_persisted());
    }

    #[test]
    fn burst_16k_under_usage_lock_stall_has_zero_drops_strict_fifo_order_and_exact_state() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl_path = dir.path().join("usage.jsonl");
        let state_path = dir.path().join("usage-state.json");
        let lock_path = dir.path().join("usage.lock");

        let ledger = UsageLedger::open(Some(dir.path().to_path_buf()));

        // Hold exclusive `usage.lock` externally to stall background flusher during the entire 16k burst!
        let external_lock = open_lock_file(&lock_path).unwrap();
        let guard = FileLockGuard::lock_exclusive(&external_lock).unwrap();

        const TOTAL: u64 = 16_000;
        for seq in 1..=TOTAL {
            let ctx = test_ctx("burst-prov", None, "claude", None, Some("gpt-4o"), None);
            ledger.record_completion(&ctx, 200, false, seq, Some(seq), Some(1));
        }
        // In-memory state must already reflect all 16,000 events before disk unlocks.
        assert_eq!(ledger.snapshot().totals.requests, TOTAL);

        // Release `usage.lock` and drain cleanly via `Drop`.
        drop(guard);
        drop(external_lock);
        drop(ledger);

        // Verify ZERO dropped events and STRICT FIFO chronological order in `usage.jsonl`!
        let content = fs::read_to_string(&jsonl_path).unwrap();
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(
            lines.len() as u64,
            TOTAL,
            "must not drop any event in 16k burst"
        );
        for (idx, line) in lines.iter().enumerate() {
            let ev: LedgerEvent = serde_json::from_str(line).unwrap();
            let expected_seq = (idx as u64) + 1;
            assert_eq!(
                ev.input_tokens, expected_seq,
                "FIFO order violated at line {idx}: expected {expected_seq}, got {}",
                ev.input_tokens
            );
        }

        // Verify `usage-state.json` matches `usage.jsonl` and `jsonl_bytes` exactly!
        let expected_input_sum = TOTAL * (TOTAL + 1) / 2;
        let state_disk: LedgerSnapshot =
            serde_json::from_str(&fs::read_to_string(&state_path).unwrap()).unwrap();
        assert_eq!(state_disk.totals.requests, TOTAL);
        assert_eq!(state_disk.totals.input_tokens, expected_input_sum);
        assert_eq!(state_disk.totals.output_tokens, TOTAL);
        assert_eq!(
            state_disk.jsonl_bytes,
            Some(fs::metadata(&jsonl_path).unwrap().len())
        );

        let today_since = TimeWindow::Today.since_ms(now_ms());
        let today_replayed = replay_jsonl_since(&jsonl_path, today_since).unwrap();
        assert_eq!(today_replayed.totals.requests, TOTAL);
        assert_eq!(today_replayed.totals.input_tokens, expected_input_sum);
    }

    #[test]
    fn flushed_state_matches_committed_jsonl_prefix_and_resumes_incremental_after_external_write() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl_path = dir.path().join("usage.jsonl");
        let state_path = dir.path().join("usage-state.json");
        let ctx_a = test_ctx("prov-a", None, "claude", None, Some("m-a"), None);
        let ctx_b = test_ctx("prov-b", None, "codex", None, Some("m-b"), None);

        let ledger_a = UsageLedger::open(Some(dir.path().to_path_buf()));
        let ledger_b = UsageLedger::open(Some(dir.path().to_path_buf()));

        ledger_a.record_completion(&ctx_a, 200, false, 64, Some(10), Some(2));
        ledger_a.flush();

        // External writer B appends 2 events.
        ledger_b.record_completion(&ctx_b, 200, false, 64, Some(20), Some(3));
        ledger_b.record_completion(&ctx_b, 200, false, 64, Some(20), Some(3));
        ledger_b.flush();
        drop(ledger_b);

        // Writer A appends 1 event (reconciles once), then appends 3 more events incrementally.
        ledger_a.record_completion(&ctx_a, 200, false, 64, Some(10), Some(2));
        ledger_a.flush();
        for _ in 0..3 {
            ledger_a.record_completion(&ctx_a, 200, false, 64, Some(10), Some(2));
        }
        ledger_a.flush();
        drop(ledger_a);

        // Cached state on disk must exactly equal full JSONL replay (5 prov-a + 2 prov-b = 7).
        let state_disk: LedgerSnapshot =
            serde_json::from_str(&fs::read_to_string(&state_path).unwrap()).unwrap();
        let replayed = replay_jsonl(&jsonl_path).unwrap();
        assert_eq!(state_disk.totals.requests, 7);
        assert_eq!(state_disk.totals.requests, replayed.totals.requests);
        assert_eq!(state_disk.totals.input_tokens, 5 * 10 + 2 * 20);
        assert_eq!(state_disk.totals.output_tokens, 5 * 2 + 2 * 3);
        assert_eq!(
            state_disk.jsonl_bytes,
            Some(fs::metadata(&jsonl_path).unwrap().len())
        );
    }

    #[test]
    fn flush_barrier_leaves_zero_pending_io_and_zero_temp_files_after_burst() {
        let dir = tempfile::tempdir().unwrap();
        let state_path = dir.path().join("usage-state.json");
        let ctx = test_ctx("prov-burst", None, "codex", None, Some("m-burst"), None);
        let ledger = UsageLedger::open(Some(dir.path().to_path_buf()));

        for _ in 0..60 {
            ledger.record_completion(&ctx, 200, false, 128, Some(6), Some(3));
        }
        let outcome = ledger.flush();
        assert_eq!(outcome.status, FlushStatus::Persisted);
        assert!(outcome.is_persisted());
        assert_eq!(outcome.pending_events, 0);
        assert!(!outcome.state_dirty);
        assert!(!outcome.degraded);

        assert!(!ledger.has_pending_io.load(Ordering::Acquire));
        let status = ledger.status_json();
        assert_eq!(status["persistence_status"], "active");
        let state_disk: LedgerSnapshot =
            serde_json::from_str(&fs::read_to_string(&state_path).unwrap()).unwrap();
        assert_eq!(state_disk.totals.requests, 60);
        assert_eq!(state_disk.totals.input_tokens, 360);
        assert_eq!(state_disk.totals.output_tokens, 180);
        for entry in fs::read_dir(dir.path()).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            assert!(
                !name.starts_with(".tmp") && !name.contains(".tmp"),
                "unexpected leftover temp file after flush barrier: {name}"
            );
        }
    }

    #[test]
    fn try_open_fails_fast_on_spawn_failure_while_intentional_in_memory_unaffected() {
        // 1. Intentional in-memory (None) succeeds without invoking spawner.
        let mem = UsageLedger::try_open_with_spawner(None, |_| {
            panic!("in-memory ledger must not spawn flusher thread")
        })
        .unwrap();
        let mem_flush = mem.flush();
        assert_eq!(mem_flush.status, FlushStatus::Unavailable);
        assert!(!mem_flush.degraded);
        assert!(mem.shutdown().check_shutdown().is_ok());
        assert_eq!(mem.status_json()["persistence_status"], "in_memory");
        assert!(mem.status_json()["jsonl_path"].is_null());
        assert!(mem.status_json()["state_path"].is_null());

        // 2. Unusable `/nonexistent` dir stays intentional in-memory without spawning.
        let nonexist =
            UsageLedger::try_open_with_spawner(Some(PathBuf::from("/nonexistent")), |_| {
                panic!("nonexistent dir must not spawn flusher thread")
            })
            .unwrap();
        assert_eq!(nonexist.status_json()["persistence_status"], "in_memory");

        // 3. Configured persistent dir with injected spawn failure refuses silent start.
        let dir = tempfile::tempdir().unwrap();
        let err = UsageLedger::try_open_with_spawner(Some(dir.path().to_path_buf()), |_| {
            Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "simulated thread spawn failure",
            ))
        })
        .err()
        .expect("try_open must fail when flusher thread cannot start");
        assert!(
            err.contains("thread spawn failed") && err.contains("refusing to start silently"),
            "unexpected error: {err}"
        );

        // 4. Non-fallible open() fallback clears persisted paths and marks degraded explicitly.
        let degraded = UsageLedger::open_with_spawner(Some(dir.path().to_path_buf()), |_| {
            Err(io::Error::new(
                io::ErrorKind::WouldBlock,
                "simulated thread spawn failure",
            ))
        });
        let st = degraded.status_json();
        assert_eq!(st["persistence_status"], "degraded");
        assert_eq!(st["persistence_degraded"], true);
        assert!(st["jsonl_path"].is_null(), "must not advertise jsonl_path");
        assert!(st["state_path"].is_null(), "must not advertise state_path");
        let deg_flush = degraded.flush();
        assert_eq!(deg_flush.status, FlushStatus::Unavailable);
        assert!(deg_flush.degraded);
        assert!(!deg_flush.is_persisted());
        assert!(degraded.shutdown().check_shutdown().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn flush_distinguishes_pending_retry_under_readonly_dir_and_recovers_to_persisted() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let ctx = test_ctx("prov-ro", None, "claude", None, Some("m-ro"), None);
        let ledger = UsageLedger::open(Some(dir.path().to_path_buf()));

        // Establish baseline on writable disk.
        ledger.record_completion(&ctx, 200, false, 64, Some(10), Some(5));
        let ok1 = ledger.flush();
        assert_eq!(ok1.status, FlushStatus::Persisted);
        assert_eq!(ledger.status_json()["persistence_status"], "active");

        let jsonl_path = dir.path().join("usage.jsonl");
        let state_path = dir.path().join("usage-state.json");
        fs::set_permissions(&jsonl_path, fs::Permissions::from_mode(0o444)).unwrap();
        fs::set_permissions(&state_path, fs::Permissions::from_mode(0o444)).unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o555)).unwrap();

        // Record while read-only: flush MUST report PendingRetry, NOT Persisted!
        for _ in 0..3 {
            ledger.record_completion(&ctx, 200, false, 64, Some(10), Some(5));
        }
        let ro_outcome = ledger.flush();
        assert_eq!(ro_outcome.status, FlushStatus::PendingRetry);
        assert!(!ro_outcome.is_persisted());
        assert_eq!(ro_outcome.pending_events, 3);
        assert!(ro_outcome.state_dirty);
        assert_eq!(ledger.status_json()["persistence_status"], "pending_retry");

        // Restore write permissions and verify recovery returns Persisted with all 4 records.
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&jsonl_path, fs::Permissions::from_mode(0o600)).unwrap();
        fs::set_permissions(&state_path, fs::Permissions::from_mode(0o600)).unwrap();

        let healed = ledger.flush();
        assert_eq!(healed.status, FlushStatus::Persisted);
        assert!(healed.is_persisted());
        assert_eq!(healed.pending_events, 0);
        assert!(!healed.state_dirty);
        assert_eq!(ledger.status_json()["persistence_status"], "active");

        let state_disk: LedgerSnapshot =
            serde_json::from_str(&fs::read_to_string(&state_path).unwrap()).unwrap();
        assert_eq!(state_disk.totals.requests, 4);
    }

    #[test]
    fn structured_ledger_error_drops_custom_paths() {
        let err = io::Error::new(
            io::ErrorKind::PermissionDenied,
            "/tmp/.tmpProfile/usage-state.json is read-only",
        );
        let message = ledger_write_error(&err);
        assert!(!message.contains("/tmp") && !message.contains("usage-state.json"));
        assert!(message.contains("MAGPIE_RUST_HOME"));
    }

    #[test]
    fn lock_failure_distinguishes_unsynchronized_directory_from_readonly_recoverable() {
        let dir = tempfile::tempdir().unwrap();
        let lock_dir = dir.path().join("usage.lock");
        fs::create_dir(&lock_dir).unwrap();

        // Opening when `usage.lock` is a directory must NOT falsely claim active/synced.
        let ledger = UsageLedger::try_open(Some(dir.path().to_path_buf())).unwrap();
        let st_bad = ledger.status_json();
        assert_eq!(st_bad["lock_status"], "unsynchronized");
        assert_eq!(st_bad["persistence_status"], "pending_retry");
        assert_eq!(st_bad["disk_synced"], false);

        // Removing the bogus directory and flushing recovers cleanly.
        fs::remove_dir(&lock_dir).unwrap();
        assert!(ledger.flush().is_persisted());
        let st_ok = ledger.status_json();
        assert_eq!(st_ok["lock_status"], "locked");
        assert_eq!(st_ok["persistence_status"], "active");
        assert_eq!(st_ok["disk_synced"], true);
        assert!(ledger.shutdown().is_persisted());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let ro_dir = tempfile::tempdir().unwrap();
            fs::set_permissions(ro_dir.path(), fs::Permissions::from_mode(0o555)).unwrap();
            let ro_ledger = UsageLedger::try_open(Some(ro_dir.path().to_path_buf())).unwrap();
            let st_ro = ro_ledger.status_json();
            assert_eq!(st_ro["lock_status"], "readonly_recoverable");
            assert_eq!(st_ro["persistence_status"], "pending_retry");
            assert_eq!(st_ro["disk_synced"], false);

            fs::set_permissions(ro_dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
            assert!(ro_ledger.flush().is_persisted());
            let st_recovered = ro_ledger.status_json();
            assert_eq!(st_recovered["lock_status"], "locked");
            assert_eq!(st_recovered["persistence_status"], "active");
            assert_eq!(st_recovered["disk_synced"], true);
            assert!(ro_ledger.shutdown().is_persisted());
        }
    }

    #[test]
    fn quota_replays_legacy_dimensions_but_checks_explicit_empty_maps() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl = dir.path().join("usage.jsonl");
        let state = dir.path().join("usage-state.json");
        let ledger = UsageLedger::try_open(Some(dir.path().to_path_buf())).unwrap();
        let ctx = test_ctx("prov-a", None, "opencode", None, Some("m-a"), None);
        ledger.record_completion(&ctx, 200, false, 32, Some(11), Some(7));
        assert!(ledger.shutdown().is_persisted());
        let log = fs::read_to_string(&jsonl).unwrap();
        let current: serde_json::Value =
            serde_json::from_slice(&fs::read(&state).unwrap()).unwrap();
        let mut legacy = current.clone();
        let fields = ["by_model", "by_client", "by_account"];
        for key in fields {
            assert!(
                !legacy
                    .as_object_mut()
                    .unwrap()
                    .remove(key)
                    .unwrap()
                    .as_object()
                    .unwrap()
                    .is_empty()
            );
        }
        let now = now_ms();
        let check = |saved: &serde_json::Value, valid: bool, requests: u64| {
            let bytes = serde_json::to_vec(saved).unwrap();
            fs::write(&state, &bytes).unwrap();
            for win in [
                TimeWindow::All,
                TimeWindow::Today,
                TimeWindow::Days7,
                TimeWindow::Days30,
            ] {
                let scan = scan_ledger_for_quota(Some(&state), Some(&jsonl), win, now);
                let (result, _, _, health) = resolve_quota_snapshot_and_health(scan);
                if valid {
                    assert_eq!(health, DiskReadHealth::Healthy);
                } else {
                    assert!(matches!(health, DiskReadHealth::SnapshotMismatch { .. }));
                }
                assert_eq!(result.by_model["m-a"].requests, requests);
                assert!(!result.by_client.is_empty() && !result.by_account.is_empty());
            }
            assert_eq!(fs::read(&state).unwrap(), bytes);
        };
        check(&current, true, 1);
        check(&legacy, true, 1);
        let mut empty = legacy.clone();
        for key in fields {
            empty[key] = serde_json::json!({});
            check(&empty, false, 1);
        }
        fs::write(&jsonl, log.repeat(2)).unwrap();
        check(&legacy, true, 2);
        legacy["by_provider"] = serde_json::json!({});
        check(&legacy, false, 2);
    }

    #[test]
    fn quota_single_pass_health_is_consistent_across_all_and_windows() {
        let dir = tempfile::tempdir().unwrap();
        let jsonl = dir.path().join("usage.jsonl");
        let state = dir.path().join("usage-state.json");
        let now = now_ms();

        // 1. Completely empty new ledger directory -> Healthy across All and Today.
        for win in [TimeWindow::All, TimeWindow::Today] {
            let scan = scan_ledger_for_quota(Some(&state), Some(&jsonl), win, now);
            let (snap, _, _, health) = resolve_quota_snapshot_and_health(scan);
            assert_eq!(snap.totals.requests, 0);
            assert_eq!(health, DiskReadHealth::Healthy);
        }

        // Seed 2 valid persisted events + matching snapshot.
        let ledger = UsageLedger::try_open(Some(dir.path().to_path_buf())).unwrap();
        let ctx = test_ctx("prov-a", None, "claude", None, Some("m-a"), None);
        ledger.record_completion(&ctx, 200, false, 32, Some(10), Some(5));
        ledger.record_completion(&ctx, 200, false, 32, Some(20), Some(5));
        assert!(ledger.shutdown().is_persisted());
        let orig_jsonl = fs::read(&jsonl).unwrap();

        // 2. Non-empty snapshot with missing log -> LogMissing across both All (keeps 2) and Today (0).
        fs::remove_file(&jsonl).unwrap();
        let scan_all = scan_ledger_for_quota(Some(&state), Some(&jsonl), TimeWindow::All, now);
        let (snap_all, _, _, health_all) = resolve_quota_snapshot_and_health(scan_all);
        assert_eq!(snap_all.totals.requests, 2);
        assert_eq!(
            health_all,
            DiskReadHealth::LogMissing {
                snapshot_requests: 2
            }
        );
        let scan_today = scan_ledger_for_quota(Some(&state), Some(&jsonl), TimeWindow::Today, now);
        let (snap_today, _, _, health_today) = resolve_quota_snapshot_and_health(scan_today);
        assert_eq!(snap_today.totals.requests, 0);
        assert_eq!(health_today, health_all);

        // 3. Truncated log (1 valid line vs snapshot 2) -> SnapshotMismatch across both windows.
        let orig_text = String::from_utf8(orig_jsonl.clone()).unwrap();
        let first_line = orig_text.lines().next().unwrap();
        fs::write(&jsonl, format!("{first_line}\n")).unwrap();
        for (win, expected_req) in [(TimeWindow::All, 2u64), (TimeWindow::Today, 1u64)] {
            let scan = scan_ledger_for_quota(Some(&state), Some(&jsonl), win, now);
            let (snap, _, _, health) = resolve_quota_snapshot_and_health(scan);
            assert_eq!(snap.totals.requests, expected_req);
            assert_eq!(
                health,
                DiskReadHealth::SnapshotMismatch {
                    snapshot_requests: 2,
                    replayed_requests: 1,
                }
            );
        }

        // 4. Same-length valid-JSON tampering preserving mtime -> SnapshotMismatch across both windows.
        let tampered = orig_text.replacen("\"input_tokens\":10", "\"input_tokens\":99", 1);
        assert_eq!(tampered.len(), orig_text.len());
        let state_mtime = fs::metadata(&state).unwrap().modified().unwrap();
        fs::write(&jsonl, &tampered).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&jsonl)
            .unwrap()
            .set_modified(state_mtime)
            .unwrap();
        for win in [TimeWindow::All, TimeWindow::Today] {
            let scan = scan_ledger_for_quota(Some(&state), Some(&jsonl), win, now);
            let (_, _, _, health) = resolve_quota_snapshot_and_health(scan);
            assert_eq!(
                health,
                DiskReadHealth::SnapshotMismatch {
                    snapshot_requests: 2,
                    replayed_requests: 2,
                }
            );
        }

        // Equal total counts do not imply equal per-provider or per-model attribution.
        // An appended event must not conceal a change in the saved prefix either.
        for (old, new) in [("prov-a", "prov-b"), ("m-a", "m-b")] {
            let changed = orig_text.replacen(old, new, 1);
            assert_ne!(changed, orig_text);
            assert_eq!(changed.len(), orig_text.len());
            for tail in ["".to_owned(), format!("{first_line}\n")] {
                fs::write(&jsonl, format!("{changed}{tail}")).unwrap();
                for win in [
                    TimeWindow::All,
                    TimeWindow::Today,
                    TimeWindow::Days7,
                    TimeWindow::Days30,
                ] {
                    let scan = scan_ledger_for_quota(Some(&state), Some(&jsonl), win, now);
                    let (result, _, _, health) = resolve_quota_snapshot_and_health(scan);
                    assert!(matches!(health, DiskReadHealth::SnapshotMismatch { .. }));
                    let groups = if old == "prov-a" {
                        &result.by_provider
                    } else {
                        &result.by_model
                    };
                    assert_eq!(groups[new].requests, 1);
                    assert_eq!(groups[old].requests, if tail.is_empty() { 1 } else { 2 });
                }
            }
        }

        // 5. Lagging snapshot (valid log legitimately grew to 3 lines while snapshot has 2) -> Healthy.
        let mut grown = orig_text.clone();
        grown.push_str(first_line);
        grown.push('\n');
        fs::write(&jsonl, &grown).unwrap();
        for win in [TimeWindow::All, TimeWindow::Today] {
            let scan = scan_ledger_for_quota(Some(&state), Some(&jsonl), win, now);
            let (snap, _, _, health) = resolve_quota_snapshot_and_health(scan);
            assert_eq!(snap.totals.requests, 3);
            assert_eq!(health, DiskReadHealth::Healthy);
        }
    }
    #[test]
    fn rotated_ledger_survives_concurrent_flush_and_status() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("usage.jsonl");
        let ledger = UsageLedger::open(Some(dir.path().to_owned()));
        let ctx = test_ctx("p", None, "cli", None, Some("test"), None);
        for round in 1..=3 {
            std::thread::scope(|scope| {
                for _ in 0..64 {
                    scope.spawn(|| {
                        for _ in 0..16 {
                            ledger.record_completion(&ctx, 200, false, 90, Some(10), Some(2));
                        }
                    });
                }
                scope.spawn(|| {
                    for _ in 0..12 {
                        let _ = ledger.status_json();
                        ledger.flush();
                        let file = open_lock_file(&dir.path().join("usage.lock")).unwrap();
                        let _guard = FileLockGuard::lock_exclusive(&file).unwrap();
                        if path.metadata().is_ok_and(|m| m.len() > 4096) {
                            rotation::compact(&path).unwrap();
                        }
                        let scan =
                            scan_ledger_for_quota(None, Some(&path), TimeWindow::All, now_ms());
                        assert!(!scan.stats.unreadable);
                        assert!(scan.stats.valid_lines <= round * 1024);
                    }
                });
            });
            ledger.flush().check_shutdown().unwrap();
            assert_eq!(
                replay_jsonl(&path).unwrap().totals.requests,
                round as u64 * 1024
            );
        }
        ledger.shutdown().check_shutdown().unwrap();
        let reopened = UsageLedger::open(Some(dir.path().to_owned()));
        assert_eq!(reopened.snapshot().totals.requests, 3072);
        assert_eq!(reopened.status_json()["totals"]["input_tokens"], 30720);
    }
}
