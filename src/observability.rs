//! Passive upstream rate-limit header capture, client normalization,
//! unified 80%/90% quota alert evaluation, and terminal formatting helpers.
//!
//! Security: never records raw headers outside known rate-limit/window fields,
//! never logs API keys, OAuth tokens, or request/response bodies.

use std::{collections::BTreeMap, sync::Mutex};

use axum::http::HeaderMap;
use serde::{Deserialize, Serialize};

use crate::{
    ledger::UsageLedger,
    registry::Registry,
    share::{days_from_civil, now_unix_ms},
    upstream_quota::UpstreamQuotaResult,
};

/// Normalized user-facing client categories for `--by-client` and telemetry.
pub fn normalize_client(agent: &str, user_agent: Option<&str>) -> &'static str {
    let a = agent.trim().to_ascii_lowercase();
    match a.as_str() {
        "claude" | "claude-code" | "claude code" => return "Claude Code",
        "codex" | "codex-cli" => return "Codex",
        "eta" => return "Eta",
        "pi-desktop-app" => return "Pi-Desktop",
        "minimax-design" => return "MiniMax Design",
        "lorca" => return "Lorca",
        "kilo" => return "Kilo Code",
        "agy" => return "Antigravity CLI",
        "meowcode" => return "MeowCode",
        "uos-ai" => return "UOS AI",
        "zycode" => return "zycode",
        "nanobot" => return "nanobot",
        "uebox" => return "UEBox",
        "cowork" => return "Tuanjie Cowork",
        "junie" => return "Junie CLI",
        "freehand" => return "FreeHand",
        "best-agent" => return "Best Agent",
        "deepzora" => return "Deepzora",
        "reasonix-desktop" => return "Reasonix Desktop",
        "chatcut" => return "ChatCut",
        "openfish" => return "OpenFish",
        "pig" => return "PiG",
        "pine" => return "Pine",
        "finch" => return "Finch",
        "aemeath" => return "Aemeath",
        "reeve" => return "Reeve",
        "wave" => return "Wave",
        "opencode" | "open-code" => return "OpenCode",
        "gemini" | "gemini-cli" => return "Gemini",
        _ => {}
    }
    if let Some(ua) = user_agent {
        let lower = ua.to_ascii_lowercase();
        if lower.contains("claude") {
            return "Claude Code";
        }
        if lower.contains("codex") {
            return "Codex";
        }
        if lower.contains("opencode") {
            return "OpenCode";
        }
        if lower.contains("gemini") {
            return "Gemini";
        }
    }
    "Generic"
}

/// A single passively-captured upstream rate-limit or subscription window.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RateLimitWindow {
    pub provider: String,
    pub window: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used_percent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_unix_ms: Option<u128>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_in_seconds: Option<u64>,
    pub captured_unix_ms: u128,
}

/// Maximum future horizon accepted for passively captured rate-limit reset timestamps
/// (365 days in milliseconds). Guarantees `reset_unix_ms` stays far below `u64::MAX`
/// and JS `Number.MAX_SAFE_INTEGER`, preventing JSON serialization panics or wraparound
/// if an upstream sends an absurd reset header (e.g. `999999999999999999999999999s`).
pub const MAX_RESET_HORIZON_MS: u128 = 365 * 86_400 * 1_000;

impl RateLimitWindow {
    pub fn with_dynamic_countdown(&self, now_ms: u128) -> Self {
        let mut out = self.clone();
        out.reset_in_seconds = out.reset_unix_ms.map(|reset| {
            reset
                .saturating_sub(now_ms)
                .div_ceil(1_000)
                .min(u128::from(u64::MAX)) as u64
        });
        out
    }

    pub fn is_expired(&self, now_ms: u128) -> bool {
        self.reset_unix_ms.is_some_and(|reset| reset <= now_ms)
    }
}

const MAX_TRACKED_PROVIDERS: usize = 64;
const MAX_COOLDOWN_ENTRIES: usize = 256;
pub const DEFAULT_RETRY_AFTER_CAP_SECS: u64 = 600;
/// Upper bound on HTTP 429 `Retry-After` cooldowns (1 hour) so a huge or
/// malformed header cannot permanently blackhole an account.
pub const MAX_COOLDOWN_SECS: u64 = 3_600;
const MAX_COOLDOWN_MS: u64 = MAX_COOLDOWN_SECS * 1_000;

/// Active 429 `Retry-After` cooldown entry for a provider or key slot.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CooldownStatus {
    pub key: String,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Set when only this model is cooling down (a model-scoped 429), not the account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub reason: String,
    pub retry_after_seconds: u64,
    pub remaining_seconds: u64,
    pub until_unix_ms: u128,
    pub started_unix_ms: u128,
}

impl CooldownStatus {
    fn with_remaining(&self, now_ms: u128) -> Option<Self> {
        if self.until_unix_ms <= now_ms {
            return None;
        }
        let rem_ms = self.until_unix_ms.saturating_sub(now_ms);
        let mut out = self.clone();
        out.remaining_seconds = (rem_ms.div_ceil(1_000) as u64).max(1);
        Some(out)
    }
}

/// Captured at preparation time. Never serialize this identity or use it as
/// a public slot label. In particular, a single key can later join a pool.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct CredentialId(u128);

impl CredentialId {
    pub(crate) fn api(key: &str) -> Self {
        Self::digest("api", key)
    }

    pub(crate) fn oauth(config: &crate::oauth::OAuthConfig) -> Option<Self> {
        [
            config.account_id.as_deref(),
            config.refresh_token.as_deref(),
            config.access_token.as_deref(),
        ]
        .into_iter()
        .flatten()
        .find(|s| !s.is_empty())
        .map(|id| Self::digest(config.provider.as_str(), id))
    }

    fn digest(kind: &str, secret: &str) -> Self {
        use sha2::{Digest, Sha256};
        let hash = Sha256::new()
            .chain_update(kind)
            .chain_update([0])
            .chain_update(secret)
            .finalize();
        Self(u128::from_be_bytes(hash[..16].try_into().unwrap()))
    }
}

pub(crate) fn cooldown_key(provider: &str, credential: Option<CredentialId>) -> String {
    match credential {
        Some(id) => format!("{provider}#{:032x}", id.0),
        None => provider.to_owned(),
    }
}

pub(crate) fn model_cooldown_key(
    provider: &str,
    model: &str,
    credential: Option<CredentialId>,
) -> String {
    cooldown_key(&format!("{provider}/{model}"), credential)
}

pub(crate) fn cooldown_label(provider: &str, model: Option<&str>, account: Option<&str>) -> String {
    let mut label = provider.to_owned();
    if let Some(model) = model {
        label.push('/');
        label.push_str(model);
    }
    if let Some(slot) = account.filter(|s| s.starts_with("key")) {
        label.push('#');
        label.push_str(slot);
    }
    label
}

fn parse_http_month(mon: &str) -> Option<u32> {
    match mon {
        "Jan" => Some(1),
        "Feb" => Some(2),
        "Mar" => Some(3),
        "Apr" => Some(4),
        "May" => Some(5),
        "Jun" => Some(6),
        "Jul" => Some(7),
        "Aug" => Some(8),
        "Sep" => Some(9),
        "Oct" => Some(10),
        "Nov" => Some(11),
        "Dec" => Some(12),
        _ => None,
    }
}

fn parse_hms(s: &str) -> Option<(i64, i64, i64)> {
    let mut parts = s.split(':');
    let hh: i64 = parts.next()?.parse().ok()?;
    let mm: i64 = parts.next()?.parse().ok()?;
    let ss: i64 = parts.next()?.parse().ok()?;
    if parts.next().is_some()
        || !(0..24).contains(&hh)
        || !(0..60).contains(&mm)
        || !(0..=60).contains(&ss)
    {
        return None;
    }
    Some((hh, mm, ss))
}

/// Parses RFC 9110 HTTP-date formats:
/// - IMF-fixdate: `Sun, 06 Nov 1994 08:49:37 GMT`
/// - RFC 850: `Sunday, 06-Nov-94 08:49:37 GMT`
/// - ANSI C `asctime()`: `Sun Nov  6 08:49:37 1994`
pub fn parse_http_date_ms(raw: &str) -> Option<u128> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let (year, month, day, hh, mm, ss) = if let Some((_, rest)) = s.split_once(',') {
        let tokens: Vec<&str> = rest.split_whitespace().collect();
        if tokens.len() == 5 && matches!(tokens[4], "GMT" | "UTC") {
            // IMF-fixdate: `06 Nov 1994 08:49:37 GMT`
            let day: u32 = tokens[0].parse().ok()?;
            let month = parse_http_month(tokens[1])?;
            let year: i64 = tokens[2].parse().ok()?;
            let (hh, mm, ss) = parse_hms(tokens[3])?;
            (year, month, day, hh, mm, ss)
        } else if tokens.len() == 3 && matches!(tokens[2], "GMT" | "UTC") {
            // RFC 850: `06-Nov-94 08:49:37 GMT`
            let mut dp = tokens[0].split('-');
            let day: u32 = dp.next()?.parse().ok()?;
            let month = parse_http_month(dp.next()?)?;
            let yy: i64 = dp.next()?.parse().ok()?;
            if dp.next().is_some() || !(0..=99).contains(&yy) {
                return None;
            }
            let year = if yy >= 70 { 1900 + yy } else { 2000 + yy };
            let (hh, mm, ss) = parse_hms(tokens[1])?;
            (year, month, day, hh, mm, ss)
        } else {
            return None;
        }
    } else {
        // ANSI C asctime: `Sun Nov  6 08:49:37 1994`
        let tokens: Vec<&str> = s.split_whitespace().collect();
        if tokens.len() != 5 {
            return None;
        }
        let month = parse_http_month(tokens[1])?;
        let day: u32 = tokens[2].parse().ok()?;
        let (hh, mm, ss) = parse_hms(tokens[3])?;
        let year: i64 = tokens[4].parse().ok()?;
        (year, month, day, hh, mm, ss)
    };
    if !(1..=31).contains(&day) || year < 1970 {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let secs = days.checked_mul(86_400)? + hh * 3600 + mm * 60 + ss;
    if secs < 0 {
        return None;
    }
    Some((secs as u128) * 1_000)
}

/// Parses an HTTP `Retry-After` header value (delay-seconds or HTTP-date) into a
/// bounded cooldown duration in milliseconds (`1..=max_ms`). Returns `None` when
/// missing, malformed, zero, or already in the past.
pub fn parse_retry_after_ms(raw: &str, now_ms: u128, max_ms: u64) -> Option<u64> {
    let s = raw.trim();
    if s.is_empty() || max_ms == 0 {
        return None;
    }
    if let Ok(secs) = s.parse::<u64>() {
        if secs == 0 {
            return None;
        }
        return Some(secs.saturating_mul(1_000).min(max_ms));
    }
    if !s.starts_with('-')
        && let Ok(secs) = s.parse::<f64>()
        && secs.is_finite()
        && secs > 0.0
    {
        let ms = (secs * 1_000.0).ceil();
        let clamped = if ms >= max_ms as f64 {
            max_ms
        } else {
            (ms as u64).max(1)
        };
        return Some(clamped);
    }
    let target_ms = parse_http_date_ms(s).or_else(|| parse_rfc3339_utc_ms(s))?;
    if target_ms <= now_ms {
        return None;
    }
    let diff = target_ms.saturating_sub(now_ms).min(u128::from(max_ms)) as u64;
    Some(diff.max(1))
}

// Keep the last model-specific refusal briefly after expiry, without
// exposing it as active or adding an unbounded history per account.
const RATE_FORGET_MS: u128 = 30 * 60_000;
const RATE_CAP_MS: u64 = 30 * 60_000;

struct CooldownSlot {
    status: CooldownStatus,
    rate_step: u8,
}

impl CooldownSlot {
    fn retain_at(&self, now: u128) -> bool {
        self.status.until_unix_ms > now
            || (self.rate_step > 0
                && now.saturating_sub(self.status.until_unix_ms) < RATE_FORGET_MS)
    }
}

/// Bounded account and model cooldowns. Expired history is evicted first.
pub struct CooldownStore {
    pub(crate) retry_after_cap_secs: u64,
    entries: Mutex<BTreeMap<String, CooldownSlot>>,
}

impl Default for CooldownStore {
    fn default() -> Self {
        Self::new(DEFAULT_RETRY_AFTER_CAP_SECS)
    }
}

impl CooldownStore {
    pub(crate) fn new(retry_after_cap_secs: u64) -> Self {
        Self {
            retry_after_cap_secs,
            entries: Mutex::default(),
        }
    }

    // Apply before either passthrough or translation. Some SDKs prefer milliseconds.
    pub(crate) fn cap_retry_headers(&self, headers: &mut HeaderMap, now: u128) {
        let cap = self.retry_after_cap_secs;
        if headers.get_all("retry-after").iter().any(|v| {
            v.to_str()
                .ok()
                .and_then(|s| parse_retry_after_ms(s, now, u64::MAX))
                .is_some_and(|ms| ms > cap * 1000)
        }) {
            headers.insert("retry-after", cap.into());
        }
        if headers.get_all("retry-after-ms").iter().any(|v| {
            v.to_str()
                .ok()
                .and_then(|s| s.trim().parse::<f64>().ok())
                .is_some_and(|ms| ms > (cap * 1000) as f64)
        }) {
            headers.insert("retry-after-ms", (cap * 1000).into());
        }
    }

    pub fn record_429(
        &self,
        key: &str,
        provider: &str,
        account: Option<&str>,
        group: Option<&str>,
        model: Option<&str>,
        headers: &HeaderMap,
    ) -> Option<CooldownStatus> {
        self.record_429_at(key, provider, account, group, model, headers, now_unix_ms())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record_429_at(
        &self,
        key: &str,
        provider: &str,
        account: Option<&str>,
        group: Option<&str>,
        model: Option<&str>,
        headers: &HeaderMap,
        now_ms: u128,
    ) -> Option<CooldownStatus> {
        // A missing, zero or malformed wait cannot change the scope of
        // a refusal. Only infer a duration for a known model limit.
        let vendor_ms = header_str(headers, &["retry-after"])
            .and_then(|raw| parse_retry_after_ms(raw, now_ms, self.retry_after_cap_secs * 1000));
        if vendor_ms.is_none() && model.is_none() {
            return None;
        }
        Some(self.record_at(
            key, provider, account, group, model, "http_429", vendor_ms, now_ms,
        ))
    }

    /// Cools `key` down for `dur_ms` (capped at [`MAX_COOLDOWN_SECS`]) after a
    /// failure the gateway failed over from. An entry already standing longer
    /// is kept, so a vendor's own longer `Retry-After` is never shortened.
    #[allow(clippy::too_many_arguments)]
    pub fn record_failure(
        &self,
        key: &str,
        provider: &str,
        account: Option<&str>,
        group: Option<&str>,
        model: Option<&str>,
        reason: &str,
        dur_ms: u64,
    ) -> CooldownStatus {
        self.record_at(
            key,
            provider,
            account,
            group,
            model,
            reason,
            Some(dur_ms.clamp(1_000, MAX_COOLDOWN_MS)),
            now_unix_ms(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn record_at(
        &self,
        key: &str,
        provider: &str,
        account: Option<&str>,
        group: Option<&str>,
        model: Option<&str>,
        reason: &str,
        explicit_ms: Option<u64>,
        now_ms: u128,
    ) -> CooldownStatus {
        let mut map = self.entries.lock().expect("cooldown store poisoned");
        map.retain(|_, v| v.retain_at(now_ms));
        let previous = map.get(key);
        // As in Magpie rateRest, concurrent failures within one rest
        // count once. Advance only after the model is eligible again.
        let rate_step = if reason == "http_429" && model.is_some() {
            previous.map_or(1, |slot| {
                if slot.status.until_unix_ms > now_ms {
                    slot.rate_step.max(1)
                } else {
                    (slot.rate_step + 1).min(6)
                }
            })
        } else {
            0
        };
        if let Some(slot) = previous
            && let Some(active) = slot.status.with_remaining(now_ms)
            && explicit_ms.is_none_or(|ms| now_ms.saturating_add(ms.into()) <= active.until_unix_ms)
        {
            return active;
        }
        // Magpie rateRest: a vendor wait may extend a model's backoff,
        // including its first minute, but never shorten it.
        let mut dur_ms = explicit_ms.unwrap_or_default();
        if rate_step > 0 {
            let backoff = (60_000u64 << (rate_step - 1)).min(RATE_CAP_MS);
            dur_ms = dur_ms.max(backoff);
        }
        let until_unix_ms = now_ms.saturating_add(u128::from(dur_ms));
        if map.len() >= MAX_COOLDOWN_ENTRIES
            && !map.contains_key(key)
            && let Some(soonest) = map
                .iter()
                .min_by_key(|(_, v)| v.status.until_unix_ms)
                .map(|(k, _)| k.clone())
        {
            map.remove(&soonest);
        }
        let secs = dur_ms.div_ceil(1_000).max(1);
        let entry = CooldownStatus {
            key: cooldown_label(provider, model, account),
            provider: provider.to_owned(),
            account: account.map(str::to_owned),
            group: group.map(str::to_owned),
            model: model.map(str::to_owned),
            reason: reason.to_owned(),
            retry_after_seconds: secs,
            remaining_seconds: secs,
            until_unix_ms,
            started_unix_ms: now_ms,
        };
        map.insert(
            key.to_owned(),
            CooldownSlot {
                status: entry.clone(),
                rate_step,
            },
        );
        entry
    }

    pub fn remaining_ms(&self, key: &str) -> Option<u64> {
        self.remaining_ms_at(key, now_unix_ms())
    }

    pub fn remaining_ms_at(&self, key: &str, now_ms: u128) -> Option<u64> {
        let mut map = self.entries.lock().expect("cooldown store poisoned");
        let slot = map.get(key)?;
        let until = slot.status.until_unix_ms;
        if until <= now_ms {
            if !slot.retain_at(now_ms) {
                map.remove(key);
            }
            return None;
        }
        Some(until.saturating_sub(now_ms).min(u128::from(u64::MAX)) as u64)
    }

    // A later successful model turn resets its own streak. A delayed
    // success must not cancel an active refusal from another request.
    pub(crate) fn model_ready(&self, key: &str, now: u128) {
        let mut map = self.entries.lock().expect("cooldown store poisoned");
        if map.is_empty() {
            return;
        }

        if map
            .get(key)
            .is_some_and(|s| s.rate_step > 0 && s.status.until_unix_ms <= now)
        {
            map.remove(key);
        }
    }

    /// Resolve public slot numbers against the current registry, outside the
    /// store lock. Removed keys may still receive late failures.
    pub(crate) fn snapshot(&self, registry: &crate::registry::Registry) -> Vec<CooldownStatus> {
        let now = now_unix_ms();
        let active: Vec<_> = {
            let mut map = self.entries.lock().expect("cooldown store poisoned");
            map.retain(|_, v| v.retain_at(now));
            map.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.status.with_remaining(now)?)))
                .collect()
        };
        let mut slots = BTreeMap::new();
        active
            .into_iter()
            .filter_map(|(key, mut status)| {
                let Some(provider) = registry.providers.get(&status.provider) else {
                    return Some(status);
                };
                let ids = slots.entry(status.provider.clone()).or_insert_with(|| {
                    provider
                        .resolve_api_keys()
                        .iter()
                        .map(|k| CredentialId::api(k))
                        .collect::<Vec<_>>()
                });
                let matches = |id| {
                    let current = match &status.model {
                        Some(model) => model_cooldown_key(&status.provider, model, id),
                        None => cooldown_key(&status.provider, id),
                    };
                    current == key
                };
                if ids.is_empty() {
                    return matches(provider.oauth.as_ref().and_then(CredentialId::oauth))
                        .then_some(status);
                }
                let index = ids.iter().position(|id| matches(Some(*id)))?;
                status.account = (ids.len() > 1).then(|| format!("key{}/{}", index + 1, ids.len()));
                status.key = cooldown_label(
                    &status.provider,
                    status.model.as_deref(),
                    status.account.as_deref(),
                );
                Some(status)
            })
            .collect()
    }

    #[cfg(test)]
    pub fn snapshot_at(&self, now_ms: u128) -> Vec<CooldownStatus> {
        let mut map = self.entries.lock().expect("cooldown store poisoned");
        map.retain(|_, v| v.retain_at(now_ms));
        map.values()
            .filter_map(|v| v.status.with_remaining(now_ms))
            .collect()
    }
}

#[derive(Default)]
pub struct RateLimitStore {
    windows: Mutex<BTreeMap<(String, String), RateLimitWindow>>,
}

impl RateLimitStore {
    pub fn observe_headers(&self, provider: &str, headers: &HeaderMap) {
        let now = now_unix_ms();
        let parsed = parse_rate_limit_headers(provider, headers, now);
        if parsed.is_empty() {
            return;
        }
        let mut map = self.windows.lock().expect("rate limit store poisoned");
        for win in parsed {
            if map.len() >= MAX_TRACKED_PROVIDERS * 8
                && !map.contains_key(&(win.provider.clone(), win.window.clone()))
            {
                // Drop oldest captured window to keep memory strictly bounded.
                if let Some(oldest_key) = map
                    .iter()
                    .min_by_key(|(_, w)| w.captured_unix_ms)
                    .map(|(k, _)| k.clone())
                {
                    map.remove(&oldest_key);
                }
            }
            map.insert((win.provider.clone(), win.window.clone()), win);
        }
    }

    pub fn snapshot(&self) -> Vec<RateLimitWindow> {
        self.snapshot_at(now_unix_ms())
    }

    fn snapshot_at(&self, now: u128) -> Vec<RateLimitWindow> {
        let mut map = self.windows.lock().expect("rate limit store poisoned");
        map.retain(|_, w| !w.is_expired(now));
        map.values()
            .map(|w| w.with_dynamic_countdown(now))
            .collect()
    }
}

fn header_str<'a>(headers: &'a HeaderMap, names: &[&str]) -> Option<&'a str> {
    names.iter().find_map(|name| {
        headers
            .get(*name)
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
    })
}

fn header_f64(headers: &HeaderMap, names: &[&str]) -> Option<f64> {
    header_str(headers, names)
        .and_then(|s| s.trim_end_matches('%').trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && !v.is_sign_negative())
}

/// Parses RFC 3339 (`YYYY-MM-DDTHH:MM:SSZ`), unix epoch seconds/millis, or duration
/// strings (`1m30s`, `450ms`, `2h5m`, `60s`, `60`) into a bounded UNIX millisecond timestamp.
pub fn parse_reset_timestamp_ms(raw: &str, now_ms: u128) -> Option<u128> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let max_ts = now_ms
        .saturating_add(MAX_RESET_HORIZON_MS)
        .min(u128::from(u64::MAX));
    if let Some(ts) = parse_rfc3339_utc_ms(s) {
        return Some(ts.min(max_ts));
    }
    if let Ok(num) = s.parse::<f64>()
        && num.is_finite()
        && !num.is_sign_negative()
    {
        if num >= 1_000_000_000_000.0 {
            let clamped = if num >= max_ts as f64 {
                max_ts
            } else {
                num.round() as u128
            };
            return Some(clamped);
        }
        if num >= 1_000_000_000.0 {
            let ms = num * 1000.0;
            let clamped = if !ms.is_finite() || ms >= max_ts as f64 {
                max_ts
            } else {
                ms.round() as u128
            };
            return Some(clamped);
        }
        let dur_ms = num * 1000.0;
        let clamped_dur = if !dur_ms.is_finite() || dur_ms >= MAX_RESET_HORIZON_MS as f64 {
            MAX_RESET_HORIZON_MS
        } else {
            dur_ms.round() as u128
        };
        return Some(now_ms.saturating_add(clamped_dur).min(max_ts));
    }
    parse_duration_ms(s).map(|dur| {
        now_ms
            .saturating_add(dur.min(MAX_RESET_HORIZON_MS))
            .min(max_ts)
    })
}

pub(crate) fn parse_rfc3339_utc_ms(s: &str) -> Option<u128> {
    // Supports `YYYY-MM-DDTHH:MM:SSZ`, `YYYY-MM-DDTHH:MM:SS.sssZ`, and `+00:00`.
    let trimmed = s
        .strip_suffix('Z')
        .or_else(|| s.strip_suffix('z'))
        .or_else(|| s.strip_suffix("+00:00"))?;
    let (date, time_full) = trimmed
        .split_once('T')
        .or_else(|| trimmed.split_once('t'))?;
    let mut dp = date.split('-');
    let year: i64 = dp.next()?.parse().ok()?;
    let month: u32 = dp.next()?.parse().ok()?;
    let day: u32 = dp.next()?.parse().ok()?;
    if dp.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let (time_hms, frac_ms) = match time_full.split_once('.') {
        Some((hms, frac)) => {
            let ms_str: String = frac.chars().take(3).collect();
            let padded = format!("{ms_str:0<3}");
            (hms, padded.parse::<u128>().ok().unwrap_or(0))
        }
        None => (time_full, 0),
    };
    let mut tp = time_hms.split(':');
    let hh: i64 = tp.next()?.parse().ok()?;
    let mm: i64 = tp.next()?.parse().ok()?;
    let ss: i64 = tp.next()?.parse().ok()?;
    if tp.next().is_some()
        || !(0..24).contains(&hh)
        || !(0..60).contains(&mm)
        || !(0..=60).contains(&ss)
    {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let secs = days.checked_mul(86_400)? + hh * 3600 + mm * 60 + ss;
    if secs < 0 {
        return None;
    }
    Some((secs as u128) * 1_000 + frac_ms)
}

fn parse_duration_ms(s: &str) -> Option<u128> {
    let bytes = s.as_bytes();
    let mut i = 0;
    let mut total_ms: f64 = 0.0;
    let mut matched_any = false;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let num_start = i;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
            i += 1;
        }
        if i == num_start {
            return None;
        }
        let val: f64 = s[num_start..i].parse().ok()?;
        if !val.is_finite() || val < 0.0 {
            return None;
        }
        let unit_start = i;
        while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
            i += 1;
        }
        let unit = &s[unit_start..i];
        let mult_ms = match unit {
            "ms" => 1.0,
            "s" => 1_000.0,
            "m" => 60_000.0,
            "h" => 3_600_000.0,
            "d" => 86_400_000.0,
            _ => return None,
        };
        let seg_ms = val * mult_ms;
        if !seg_ms.is_finite() || seg_ms < 0.0 {
            total_ms = MAX_RESET_HORIZON_MS as f64;
        } else {
            total_ms = (total_ms + seg_ms).min(MAX_RESET_HORIZON_MS as f64);
        }
        matched_any = true;
    }
    if !matched_any || !total_ms.is_finite() || total_ms < 0.0 {
        return None;
    }
    if total_ms >= MAX_RESET_HORIZON_MS as f64 {
        Some(MAX_RESET_HORIZON_MS)
    } else {
        Some(total_ms.round() as u128)
    }
}

fn compute_used_percent(limit: Option<f64>, remaining: Option<f64>) -> Option<f64> {
    match (limit, remaining) {
        (Some(l), Some(r)) if l > 0.0 && r >= 0.0 => {
            let pct = (((l - r).max(0.0) / l) * 100.0).clamp(0.0, 100.0);
            Some((pct * 10.0).round() / 10.0)
        }
        _ => None,
    }
}

fn saturating_countdown_secs(reset_unix_ms: Option<u128>, now_ms: u128) -> Option<u64> {
    reset_unix_ms.map(|r| (r.saturating_sub(now_ms) / 1_000).min(u128::from(u64::MAX)) as u64)
}

/// Passively parses well-known upstream rate-limit and subscription headers.
pub fn parse_rate_limit_headers(
    provider: &str,
    headers: &HeaderMap,
    now_ms: u128,
) -> Vec<RateLimitWindow> {
    let mut out = Vec::new();
    let mut push_pair =
        |window: &str, unit: &str, limit_hdrs: &[&str], rem_hdrs: &[&str], reset_hdrs: &[&str]| {
            let limit = header_f64(headers, limit_hdrs);
            let remaining = header_f64(headers, rem_hdrs);
            let reset_unix_ms =
                header_str(headers, reset_hdrs).and_then(|v| parse_reset_timestamp_ms(v, now_ms));
            if limit.is_some() || remaining.is_some() {
                let used_percent = compute_used_percent(limit, remaining);
                let reset_in_seconds = saturating_countdown_secs(reset_unix_ms, now_ms);
                out.push(RateLimitWindow {
                    provider: provider.to_owned(),
                    window: window.to_owned(),
                    limit,
                    remaining,
                    used_percent,
                    unit: Some(unit.to_owned()),
                    reset_unix_ms,
                    reset_in_seconds,
                    captured_unix_ms: now_ms,
                });
            }
        };

    // Anthropic + OpenAI / Generic requests & tokens windows
    push_pair(
        "requests",
        "requests",
        &[
            "anthropic-ratelimit-requests-limit",
            "x-ratelimit-limit-requests",
            "x-ratelimit-requests-limit",
        ],
        &[
            "anthropic-ratelimit-requests-remaining",
            "x-ratelimit-remaining-requests",
            "x-ratelimit-requests-remaining",
        ],
        &[
            "anthropic-ratelimit-requests-reset",
            "x-ratelimit-reset-requests",
            "x-ratelimit-requests-reset",
            "retry-after",
        ],
    );
    push_pair(
        "tokens",
        "tokens",
        &[
            "anthropic-ratelimit-tokens-limit",
            "x-ratelimit-limit-tokens",
            "x-ratelimit-tokens-limit",
        ],
        &[
            "anthropic-ratelimit-tokens-remaining",
            "x-ratelimit-remaining-tokens",
            "x-ratelimit-tokens-remaining",
        ],
        &[
            "anthropic-ratelimit-tokens-reset",
            "x-ratelimit-reset-tokens",
            "x-ratelimit-tokens-reset",
            "retry-after",
        ],
    );
    push_pair(
        "input_tokens",
        "tokens",
        &["anthropic-ratelimit-input-tokens-limit"],
        &["anthropic-ratelimit-input-tokens-remaining"],
        &["anthropic-ratelimit-input-tokens-reset"],
    );
    push_pair(
        "output_tokens",
        "tokens",
        &["anthropic-ratelimit-output-tokens-limit"],
        &["anthropic-ratelimit-output-tokens-remaining"],
        &["anthropic-ratelimit-output-tokens-reset"],
    );

    // Anthropic unified subscription windows (5h / 7d utilization 0.0..=1.0 or 0..=100)
    for (window, util_hdr, reset_hdr) in [
        (
            "unified_5h",
            "anthropic-ratelimit-unified-5h-utilization",
            "anthropic-ratelimit-unified-5h-reset",
        ),
        (
            "unified_7d",
            "anthropic-ratelimit-unified-7d-utilization",
            "anthropic-ratelimit-unified-7d-reset",
        ),
    ] {
        if let Some(raw_util) = header_f64(headers, &[util_hdr]) {
            let pct = if raw_util <= 1.0 {
                raw_util * 100.0
            } else {
                raw_util
            }
            .clamp(0.0, 100.0);
            let pct = (pct * 10.0).round() / 10.0;
            let reset_unix_ms =
                header_str(headers, &[reset_hdr]).and_then(|v| parse_reset_timestamp_ms(v, now_ms));
            out.push(RateLimitWindow {
                provider: provider.to_owned(),
                window: window.to_owned(),
                limit: Some(100.0),
                remaining: Some(((100.0 - pct) * 10.0).round() / 10.0),
                used_percent: Some(pct),
                unit: Some("%".to_owned()),
                reset_unix_ms,
                reset_in_seconds: saturating_countdown_secs(reset_unix_ms, now_ms),
                captured_unix_ms: now_ms,
            });
        }
    }

    // Codex / ChatGPT subscription headers (x-codex-primary-*, x-codex-secondary-*)
    for (window, pct_hdr, reset_hdrs) in [
        (
            "codex_primary",
            "x-codex-primary-used-percent",
            &[
                "x-codex-primary-reset-at",
                "x-codex-primary-reset-after-seconds",
                "x-codex-primary-reset",
            ][..],
        ),
        (
            "codex_secondary",
            "x-codex-secondary-used-percent",
            &[
                "x-codex-secondary-reset-at",
                "x-codex-secondary-reset-after-seconds",
                "x-codex-secondary-reset",
            ][..],
        ),
    ] {
        if let Some(raw_pct) = header_f64(headers, &[pct_hdr]) {
            let pct = ((raw_pct.clamp(0.0, 100.0)) * 10.0).round() / 10.0;
            let reset_unix_ms =
                header_str(headers, reset_hdrs).and_then(|v| parse_reset_timestamp_ms(v, now_ms));
            out.push(RateLimitWindow {
                provider: provider.to_owned(),
                window: window.to_owned(),
                limit: Some(100.0),
                remaining: Some(((100.0 - pct) * 10.0).round() / 10.0),
                used_percent: Some(pct),
                unit: Some("%".to_owned()),
                reset_unix_ms,
                reset_in_seconds: saturating_countdown_secs(reset_unix_ms, now_ms),
                captured_unix_ms: now_ms,
            });
        }
    }

    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AlertSeverity {
    Critical,
    Warning,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct QuotaAlert {
    pub severity: AlertSeverity,
    pub threshold_percent: u8,
    pub source: String,
    pub provider: String,
    pub scope: String,
    pub used_percent: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_unix_ms: Option<u128>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reset_in_seconds: Option<u64>,
    pub message: String,
}

fn classify_threshold(used_percent: f64) -> Option<(AlertSeverity, u8)> {
    if used_percent >= 90.0 {
        Some((AlertSeverity::Critical, 90))
    } else if used_percent >= 80.0 {
        Some((AlertSeverity::Warning, 80))
    } else {
        None
    }
}

/// Evaluates unified 80% warning / 90% critical alerts across:
/// - Upstream `quotaGroups`
/// - Passively captured upstream rate-limit / subscription windows
/// - Local per-provider `quota_limit` (`daily`/`weekly`/`monthly`)
/// - Local per-caller `daily_tokens` and `monthly_usd` budgets
pub fn evaluate_alerts(
    reg: &Registry,
    ledger: Option<&UsageLedger>,
    upstream_quotas: &[UpstreamQuotaResult],
    rate_limits: &[RateLimitWindow],
    now_ms: u128,
) -> Vec<QuotaAlert> {
    let mut alerts = Vec::new();

    // 1. Upstream quotaGroups
    for q in upstream_quotas {
        if !q.ok {
            continue;
        }
        let Some(pct) = q.used_percent else { continue };
        let Some((severity, threshold_percent)) = classify_threshold(pct) else {
            continue;
        };
        let rem_str = crate::upstream_quota::format_amount(q.remaining, q.unit.as_deref());
        let label = if severity == AlertSeverity::Critical {
            "CRITICAL"
        } else {
            "WARN"
        };
        alerts.push(QuotaAlert {
            severity,
            threshold_percent,
            source: "upstream_quota".to_owned(),
            provider: q.provider.clone(),
            scope: q.group.clone(),
            used_percent: pct,
            used: q.used,
            limit: q.limit,
            remaining: q.remaining,
            unit: q.unit.clone(),
            reset_unix_ms: None,
            reset_in_seconds: None,
            message: format!(
                "[{label}] {}/{} quota at {pct:.1}% ({rem_str} left)",
                q.provider, q.group
            ),
        });
    }

    // 2. Passively captured rate-limit / subscription windows (skip already-reset windows)
    for w in rate_limits {
        if w.is_expired(now_ms) {
            continue;
        }
        let Some(pct) = w.used_percent else { continue };
        let Some((severity, threshold_percent)) = classify_threshold(pct) else {
            continue;
        };
        let reset_in = w.reset_unix_ms.map(|r| {
            r.saturating_sub(now_ms)
                .div_ceil(1_000)
                .min(u128::from(u64::MAX)) as u64
        });
        let reset_suffix = reset_in
            .map(|s| format!(", resets in {}", format_countdown(s)))
            .unwrap_or_default();
        let label = if severity == AlertSeverity::Critical {
            "CRITICAL"
        } else {
            "WARN"
        };
        let used = match (w.limit, w.remaining) {
            (Some(l), Some(r)) => Some((l - r).max(0.0)),
            _ => None,
        };
        alerts.push(QuotaAlert {
            severity,
            threshold_percent,
            source: "rate_limit".to_owned(),
            provider: w.provider.clone(),
            scope: w.window.clone(),
            used_percent: pct,
            used,
            limit: w.limit,
            remaining: w.remaining,
            unit: w.unit.clone(),
            reset_unix_ms: w.reset_unix_ms,
            reset_in_seconds: reset_in,
            message: format!(
                "[{label}] {} {} window at {pct:.1}%{reset_suffix}",
                w.provider, w.window
            ),
        });
    }

    // 3. Local provider quota_limit + caller budgets (when ledger available)
    if let Some(ledger) = ledger {
        for p in reg.providers.values().filter(|p| p.enabled) {
            if let (Some(limit), Some(reset)) = (p.quota_limit, p.quota_reset)
                && limit > 0
            {
                let (win_start, win_end) = reset.window(now_ms);
                let used = ledger.provider_window_usage(&p.name, win_start);
                let pct = (((used as f64 / limit as f64) * 100.0) * 10.0).round() / 10.0;
                if let Some((severity, threshold_percent)) = classify_threshold(pct) {
                    let rem = limit.saturating_sub(used);
                    let reset_in = (win_end.saturating_sub(now_ms) / 1_000) as u64;
                    let label = if severity == AlertSeverity::Critical {
                        "CRITICAL"
                    } else {
                        "WARN"
                    };
                    alerts.push(QuotaAlert {
                        severity,
                        threshold_percent,
                        source: "provider_quota".to_owned(),
                        provider: p.name.clone(),
                        scope: format!("{}_tokens", reset.as_str()),
                        used_percent: pct,
                        used: Some(used as f64),
                        limit: Some(limit as f64),
                        remaining: Some(rem as f64),
                        unit: Some("tokens".to_owned()),
                        reset_unix_ms: Some(win_end),
                        reset_in_seconds: Some(reset_in),
                        message: format!(
                            "[{label}] {} {} budget at {pct:.1}% ({} left, resets in {})",
                            p.name,
                            reset.as_str(),
                            format_tokens_short(rem),
                            format_countdown(reset_in)
                        ),
                    });
                }
            }
        }

        let (day_start, day_end) = crate::share::utc_day_window(now_ms);
        let (month_start, month_end) = crate::share::utc_month_window(now_ms);
        for caller in reg.caller_keys.values() {
            if let Some(daily_limit) = caller.daily_tokens
                && daily_limit > 0
            {
                let (used_tok, _) = ledger.caller_window_usage(&caller.name, day_start);
                let pct = (((used_tok as f64 / daily_limit as f64) * 100.0) * 10.0).round() / 10.0;
                if let Some((severity, threshold_percent)) = classify_threshold(pct) {
                    let rem = daily_limit.saturating_sub(used_tok);
                    let reset_in = (day_end.saturating_sub(now_ms) / 1_000) as u64;
                    let label = if severity == AlertSeverity::Critical {
                        "CRITICAL"
                    } else {
                        "WARN"
                    };
                    alerts.push(QuotaAlert {
                        severity,
                        threshold_percent,
                        source: "caller_daily_tokens".to_owned(),
                        provider: format!("caller:{}", caller.name),
                        scope: "daily_tokens".to_owned(),
                        used_percent: pct,
                        used: Some(used_tok as f64),
                        limit: Some(daily_limit as f64),
                        remaining: Some(rem as f64),
                        unit: Some("tokens".to_owned()),
                        reset_unix_ms: Some(day_end),
                        reset_in_seconds: Some(reset_in),
                        message: format!(
                            "[{label}] caller '{}' daily tokens at {pct:.1}% ({} left, resets in {})",
                            caller.name,
                            format_tokens_short(rem),
                            format_countdown(reset_in)
                        ),
                    });
                }
            }
            if let Some(monthly_limit) = caller.monthly_usd
                && monthly_limit > 0.0
            {
                let (_, used_usd) = ledger.caller_window_usage(&caller.name, month_start);
                let pct = (((used_usd / monthly_limit) * 100.0) * 10.0).round() / 10.0;
                if let Some((severity, threshold_percent)) = classify_threshold(pct) {
                    let rem = (monthly_limit - used_usd).max(0.0);
                    let reset_in = (month_end.saturating_sub(now_ms) / 1_000) as u64;
                    let label = if severity == AlertSeverity::Critical {
                        "CRITICAL"
                    } else {
                        "WARN"
                    };
                    alerts.push(QuotaAlert {
                        severity,
                        threshold_percent,
                        source: "caller_monthly_usd".to_owned(),
                        provider: format!("caller:{}", caller.name),
                        scope: "monthly_usd".to_owned(),
                        used_percent: pct,
                        used: Some((used_usd * 10_000.0).round() / 10_000.0),
                        limit: Some(monthly_limit),
                        remaining: Some((rem * 10_000.0).round() / 10_000.0),
                        unit: Some("USD".to_owned()),
                        reset_unix_ms: Some(month_end),
                        reset_in_seconds: Some(reset_in),
                        message: format!(
                            "[{label}] caller '{}' monthly USD at {pct:.1}% (${rem:.2} left, resets in {})",
                            caller.name,
                            format_countdown(reset_in)
                        ),
                    });
                }
            }
        }
    }

    alerts.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then_with(|| b.used_percent.total_cmp(&a.used_percent))
            .then_with(|| a.provider.cmp(&b.provider))
    });
    alerts
}

/// Formats seconds as compact countdown (`4d 2h`, `2h 15m`, `4m 12s`, `38s`).
pub fn format_countdown(secs: u64) -> String {
    if secs >= 86_400 {
        let d = secs / 86_400;
        let h = (secs % 86_400) / 3_600;
        format!("{d}d {h}h")
    } else if secs >= 3_600 {
        let h = secs / 3_600;
        let m = (secs % 3_600) / 60;
        format!("{h}h {m}m")
    } else if secs >= 60 {
        let m = secs / 60;
        let s = secs % 60;
        format!("{m}m {s}s")
    } else {
        format!("{secs}s")
    }
}

/// Formats token counts compactly (`1.25M`, `42.5k`, `850`).
pub fn format_tokens_short(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.2}M", n as f64 / 1_000_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

/// Builds an ASCII progress bar `[████████░░]` of width `width`.
pub fn ascii_bar(pct: f64, width: usize) -> String {
    let clamped = pct.clamp(0.0, 100.0);
    let filled = ((clamped / 100.0) * width as f64).round() as usize;
    let filled = filled.min(width);
    let mut s = String::with_capacity(width + 2);
    s.push('[');
    for _ in 0..filled {
        s.push('#');
    }
    for _ in filled..width {
        s.push('-');
    }
    s.push(']');
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    #[test]
    fn parses_anthropic_openai_and_codex_rate_limit_headers() {
        let now = 1_798_200_000_000u128; // fixed timestamp
        let mut h = HeaderMap::new();
        h.insert(
            "anthropic-ratelimit-requests-limit",
            HeaderValue::from_static("100"),
        );
        h.insert(
            "anthropic-ratelimit-requests-remaining",
            HeaderValue::from_static("15"),
        );
        h.insert(
            "anthropic-ratelimit-requests-reset",
            HeaderValue::from_static("2026-12-25T12:10:00Z"),
        );
        h.insert(
            "anthropic-ratelimit-tokens-limit",
            HeaderValue::from_static("100000"),
        );
        h.insert(
            "anthropic-ratelimit-tokens-remaining",
            HeaderValue::from_static("8000"),
        );
        h.insert(
            "anthropic-ratelimit-tokens-reset",
            HeaderValue::from_static("45s"),
        );
        h.insert(
            "x-codex-primary-used-percent",
            HeaderValue::from_static("84.5"),
        );
        h.insert(
            "x-codex-primary-reset-after-seconds",
            HeaderValue::from_static("300"),
        );
        h.insert(
            "x-codex-secondary-used-percent",
            HeaderValue::from_static("92"),
        );
        h.insert(
            "x-codex-secondary-reset-after-seconds",
            HeaderValue::from_static("3600"),
        );
        h.insert(
            "anthropic-ratelimit-unified-5h-utilization",
            HeaderValue::from_static("0.88"),
        );
        h.insert(
            "anthropic-ratelimit-unified-5h-reset",
            HeaderValue::from_static("1m30s"),
        );

        let wins = parse_rate_limit_headers("anthropic", &h, now);
        let by_name: BTreeMap<_, _> = wins.into_iter().map(|w| (w.window.clone(), w)).collect();

        assert_eq!(by_name["requests"].used_percent, Some(85.0));
        assert_eq!(by_name["tokens"].used_percent, Some(92.0));
        assert_eq!(by_name["tokens"].reset_in_seconds, Some(45));
        assert_eq!(by_name["codex_primary"].used_percent, Some(84.5));
        assert_eq!(by_name["codex_primary"].reset_in_seconds, Some(300));
        assert_eq!(by_name["codex_secondary"].used_percent, Some(92.0));
        assert_eq!(by_name["unified_5h"].used_percent, Some(88.0));
        assert_eq!(by_name["unified_5h"].reset_in_seconds, Some(90));
    }

    #[test]
    fn evaluates_80_and_90_percent_alerts_in_severity_order() {
        let now = 1_798_200_000_000u128;
        let reg = Registry::default();
        let uq = vec![
            UpstreamQuotaResult {
                provider: "prov-a".into(),
                group: "DailyUSD".into(),
                url: "https://example.invalid/q".into(),
                ok: true,
                used: Some(85.0),
                limit: Some(100.0),
                remaining: Some(15.0),
                used_percent: Some(85.0),
                unit: Some("USD".into()),
                error: None,
            },
            UpstreamQuotaResult {
                provider: "prov-b".into(),
                group: "MonthlyUSD".into(),
                url: "https://example.invalid/q".into(),
                ok: true,
                used: Some(50.0),
                limit: Some(100.0),
                remaining: Some(50.0),
                used_percent: Some(50.0),
                unit: Some("USD".into()),
                error: None,
            },
        ];
        let rl = vec![
            RateLimitWindow {
                provider: "codex-oauth".into(),
                window: "codex_primary".into(),
                limit: Some(100.0),
                remaining: Some(8.0),
                used_percent: Some(92.0),
                unit: Some("%".into()),
                reset_unix_ms: Some(now + 120_000),
                reset_in_seconds: Some(120),
                captured_unix_ms: now,
            },
            // Expired window must not trigger alert.
            RateLimitWindow {
                provider: "old".into(),
                window: "tokens".into(),
                limit: Some(100.0),
                remaining: Some(1.0),
                used_percent: Some(99.0),
                unit: Some("tokens".into()),
                reset_unix_ms: Some(now - 5_000),
                reset_in_seconds: Some(0),
                captured_unix_ms: now - 60_000,
            },
        ];

        let alerts = evaluate_alerts(&reg, None, &uq, &rl, now);
        assert_eq!(alerts.len(), 2);
        assert_eq!(alerts[0].severity, AlertSeverity::Critical);
        assert_eq!(alerts[0].threshold_percent, 90);
        assert_eq!(alerts[0].provider, "codex-oauth");
        assert_eq!(alerts[1].severity, AlertSeverity::Warning);
        assert_eq!(alerts[1].threshold_percent, 80);
        assert_eq!(alerts[1].provider, "prov-a");
    }

    #[test]
    fn normalizes_clients_cleanly() {
        assert_eq!(normalize_client("claude", None), "Claude Code");
        assert_eq!(normalize_client("codex", None), "Codex");
        assert_eq!(normalize_client("opencode", None), "OpenCode");
        assert_eq!(normalize_client("gemini", None), "Gemini");
        assert_eq!(
            normalize_client("unknown", Some("claude-code/1.0")),
            "Claude Code"
        );
        assert_eq!(normalize_client("unknown", Some("curl/8.7.1")), "Generic");
    }

    #[test]
    fn retry_cap_bounds_both_client_hints_and_account_wait() {
        let store = CooldownStore::new(17);
        for wait in ["3600", "17.01", "Fri, 25 Dec 2026 12:01:30 GMT"] {
            let mut h = HeaderMap::new();
            h.insert("retry-after", HeaderValue::from_static(wait));
            h.insert("retry-after-ms", HeaderValue::from_static("3600000"));
            let cd = store
                .record_429_at("acct", "acct", None, None, None, &h, 0)
                .unwrap();
            assert_eq!(cd.until_unix_ms, 17000);
            store.cap_retry_headers(&mut h, 0);
            assert_eq!(h["retry-after"], "17");
            assert_eq!(h["retry-after-ms"], "17000");
        }
        let mut h = HeaderMap::new();
        h.insert("retry-after", HeaderValue::from_static("2.5"));
        store.cap_retry_headers(&mut h, 0);
        assert_eq!(h["retry-after"], "2.5");
        assert!(!h.contains_key("retry-after-ms"));
    }

    #[test]
    fn parses_retry_after_seconds_http_dates_and_enforces_cap() {
        // 2026-12-25T12:00:00Z in unix ms
        let now = parse_rfc3339_utc_ms("2026-12-25T12:00:00Z").unwrap();
        assert_eq!(
            parse_retry_after_ms("60", now, MAX_COOLDOWN_MS),
            Some(60_000)
        );
        assert_eq!(parse_retry_after_ms("0", now, MAX_COOLDOWN_MS), None);
        assert_eq!(parse_retry_after_ms("-10", now, MAX_COOLDOWN_MS), None);
        assert_eq!(
            parse_retry_after_ms("999999", now, MAX_COOLDOWN_MS),
            Some(MAX_COOLDOWN_MS)
        );
        // IMF-fixdate 90s in the future
        assert_eq!(
            parse_retry_after_ms("Fri, 25 Dec 2026 12:01:30 GMT", now, MAX_COOLDOWN_MS),
            Some(90_000)
        );
        // RFC 850 45s in the future
        assert_eq!(
            parse_retry_after_ms("Friday, 25-Dec-26 12:00:45 GMT", now, MAX_COOLDOWN_MS),
            Some(45_000)
        );
        // ANSI C asctime 30s in the future
        assert_eq!(
            parse_retry_after_ms("Fri Dec 25 12:00:30 2026", now, MAX_COOLDOWN_MS),
            Some(30_000)
        );
        // Past HTTP-date -> None
        assert_eq!(
            parse_retry_after_ms("Fri, 25 Dec 2026 11:59:00 GMT", now, MAX_COOLDOWN_MS),
            None
        );
        // Far-future HTTP-date -> capped at MAX_COOLDOWN_MS
        assert_eq!(
            parse_retry_after_ms("Sat, 26 Dec 2026 12:00:00 GMT", now, MAX_COOLDOWN_MS),
            Some(MAX_COOLDOWN_MS)
        );
    }

    #[test]
    fn rate_limit_windows_expire_without_new_headers() {
        let store = RateLimitStore::default();
        let mut h = HeaderMap::new();
        h.insert("x-ratelimit-reset-requests", "2s".parse().unwrap());
        h.insert("x-ratelimit-remaining-requests", "0".parse().unwrap());
        h.insert("x-ratelimit-limit-requests", "10".parse().unwrap());
        store.observe_headers("mock", &h);
        let reset = store.snapshot()[0].reset_unix_ms.unwrap();
        assert_eq!(store.snapshot_at(reset - 1)[0].reset_in_seconds, Some(1));
        assert!(store.snapshot_at(reset).is_empty());
        assert!(store.windows.lock().unwrap().is_empty());
    }

    #[test]
    fn cooldown_ids_hide_secrets_and_follow_oauth_accounts() {
        let mut config: crate::oauth::OAuthConfig = serde_json::from_value(serde_json::json!({
            "provider":"claude","account_id":"acct-one","access_token":"token-one"
        }))
        .unwrap();
        let id = CredentialId::oauth(&config);
        config.access_token = Some("token-two".into());
        assert!(id.is_some() && id == CredentialId::oauth(&config));
        config.account_id = Some("acct-two".into());
        assert!(id != CredentialId::oauth(&config));
        assert!(id != Some(CredentialId::api("acct-one")));
        assert!(!cooldown_key("pool", id).contains("acct-one"));
        let key = cooldown_key("pool", Some(CredentialId::api("secret-api-key")));
        assert!(!key.contains("secret-api-key"));
        let entry = CooldownStore::default().record_failure(
            &key,
            "pool",
            Some("key1/2"),
            None,
            None,
            "http_429",
            1000,
        );
        assert_eq!(entry.key, "pool#key1/2");
        assert!(!serde_json::to_string(&entry).unwrap().contains(&key));
    }

    #[test]
    fn repeated_model_refusals_wait_longer_only_after_expiry() {
        let store = CooldownStore::default();
        let first = Some(CredentialId::api("first"));
        let second = Some(CredentialId::api("second"));
        let key = model_cooldown_key("pool", "a", first);
        let other_model = model_cooldown_key("pool", "b", first);
        let other_key = model_cooldown_key("pool", "a", second);
        let refuse = |now| {
            store
                .record_429_at(
                    &key,
                    "pool",
                    None,
                    Some("g"),
                    Some("a"),
                    &HeaderMap::new(),
                    now,
                )
                .unwrap()
        };
        let mut now = 1_000_000;
        for expected in [60, 120, 240, 480, 960, 1800, 1800] {
            let wait = refuse(now);
            assert_eq!(wait.retry_after_seconds, expected);
            assert_eq!(refuse(now + 10_000).until_unix_ms, wait.until_unix_ms);
            assert_eq!(
                store.remaining_ms_at(&cooldown_key("pool", first), now),
                None
            );
            assert_eq!(store.remaining_ms_at(&other_model, now), None);
            assert_eq!(store.remaining_ms_at(&other_key, now), None);
            now = wait.until_unix_ms;
            assert_eq!(store.remaining_ms_at(&key, now), None);
            assert!(store.snapshot_at(now).is_empty());
            store.model_ready(&key, now - 1);
            store.model_ready(&other_model, now);
            store.model_ready(&other_key, now);
        }
        store.model_ready(&key, now);
        assert_eq!(refuse(now + 1).retry_after_seconds, 60);
        assert_eq!(
            refuse(now + 60_001 + RATE_FORGET_MS).retry_after_seconds,
            60
        );
    }

    #[test]
    fn invalid_retry_after_keeps_model_scope_and_backoff() {
        let store = CooldownStore::default();
        let mut now = 1_000_000;
        for (raw, seconds) in [
            ("0", 60),
            ("garbage", 120),
            ("-1", 240),
            ("", 480),
            ("3", 960),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert("retry-after", HeaderValue::from_static(raw));
            let rest = store
                .record_429_at("p/a", "p", None, None, Some("a"), &headers, now)
                .unwrap();
            assert_eq!(rest.retry_after_seconds, seconds);
            assert_eq!(rest.model.as_deref(), Some("a"));
            if raw != "3" {
                assert!(
                    store
                        .record_429_at("p", "p", None, None, None, &headers, now)
                        .is_none()
                );
            }
            assert_eq!(store.remaining_ms_at("p", now), None);
            assert_eq!(store.remaining_ms_at("p/b", now), None);
            now = rest.until_unix_ms;
        }
    }

    #[tokio::test]
    async fn model_rate_rest_over_http_resets_after_recovery() {
        use axum::{Router, extract::Path, http::StatusCode, response::IntoResponse};
        use std::time::Duration;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = Router::new().route(
            "/{wait}",
            axum::routing::get(|Path(wait): Path<String>| async move {
                if wait == "ok" {
                    return StatusCode::OK.into_response();
                }
                (
                    StatusCode::TOO_MANY_REQUESTS,
                    [("retry-after", wait)],
                    axum::Json(
                        serde_json::json!({"error":{"message":"Rate limit reached for model-a"}}),
                    ),
                )
                    .into_response()
            }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let store = CooldownStore::default();
        let key = model_cooldown_key("pool", "model-a", None);
        // Advance the store clock at each expiry without sleeping in CI.
        let mut now = 1_000_000;
        for (raw, seconds) in [
            ("0", 60),
            ("2", 120),
            ("300", 300),
            ("ok", 0),
            ("5", 60),
            ("0", 120),
        ] {
            let response = client
                .get(format!("http://{addr}/{raw}"))
                .send()
                .await
                .unwrap();
            if response.status().is_success() {
                assert_eq!(raw, "ok");
                store.model_ready(&model_cooldown_key("pool", "model-a", None), now);
                continue;
            }
            assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
            let (response, body) =
                crate::routes::peek_error_body(response, Duration::from_secs(2)).await;
            assert!(crate::routes::model_scoped_limit(&body.unwrap(), "model-a"));
            let cd = store
                .record_429_at(
                    &key,
                    "pool",
                    None,
                    None,
                    Some("model-a"),
                    response.headers(),
                    now,
                )
                .unwrap();
            assert_eq!(cd.retry_after_seconds, seconds);
            now += u128::from(seconds) * 1000;
            assert_eq!(store.remaining_ms_at(&key, now - 1), Some(1));
            assert_eq!(store.remaining_ms_at(&key, now), None);
        }
        server.abort();
    }

    #[test]
    fn concurrent_rate_limits_do_not_consume_multiple_steps() {
        let store = CooldownStore::default();
        let record = || {
            store
                .record_429_at(
                    "pool/a",
                    "pool",
                    None,
                    None,
                    Some("a"),
                    &HeaderMap::new(),
                    1000,
                )
                .unwrap()
        };
        std::thread::scope(|scope| {
            let tasks: Vec<_> = (0..16).map(|_| scope.spawn(record)).collect();
            for task in tasks {
                assert_eq!(task.join().unwrap().until_unix_ms, 61_000);
            }
        });
        let mut headers = HeaderMap::new();
        headers.insert("retry-after", HeaderValue::from_static("360"));
        let wait = store
            .record_429_at("pool/a", "pool", None, None, Some("a"), &headers, 2000)
            .unwrap();
        assert_eq!(wait.retry_after_seconds, 360);
        headers.insert("retry-after", HeaderValue::from_static("5"));
        assert_eq!(
            store
                .record_429_at("pool/a", "pool", None, None, Some("a"), &headers, 3000)
                .unwrap()
                .until_unix_ms,
            wait.until_unix_ms
        );
        assert_eq!(
            store
                .record_429_at(
                    "pool/a",
                    "pool",
                    None,
                    None,
                    Some("a"),
                    &HeaderMap::new(),
                    wait.until_unix_ms
                )
                .unwrap()
                .retry_after_seconds,
            120
        );
        assert!(
            store
                .record_429_at("other", "other", None, None, None, &HeaderMap::new(), 2000)
                .is_none()
        );
    }

    #[test]
    fn expired_rate_streaks_are_bounded_and_evicted_before_live_entries() {
        let store = CooldownStore::default();
        let now = 1_000_000;
        let mut h = HeaderMap::new();
        h.insert("retry-after", HeaderValue::from_static("300"));
        store
            .record_429_at("live", "live", None, None, None, &h, now)
            .unwrap();
        for i in 0..MAX_COOLDOWN_ENTRIES + 20 {
            store
                .record_429_at(
                    &format!("p/m{i}"),
                    "p",
                    None,
                    None,
                    Some("m"),
                    &HeaderMap::new(),
                    now,
                )
                .unwrap();
        }
        assert_eq!(store.snapshot_at(now + 60_000).len(), 1);
        assert_eq!(store.entries.lock().unwrap().len(), MAX_COOLDOWN_ENTRIES);
        assert!(store.snapshot_at(now + 60_000 + RATE_FORGET_MS).is_empty());
        assert!(store.entries.lock().unwrap().is_empty());
    }

    #[test]
    fn cooldown_store_tracks_and_auto_recovers_on_expiry() {
        let store = CooldownStore::default();
        let now = 1_798_200_000_000u128;
        let mut h = HeaderMap::new();
        h.insert("retry-after", HeaderValue::from_static("60"));

        let rec = store
            .record_429_at("acct-a", "acct-a", None, Some("pool"), None, &h, now)
            .expect("cooldown recorded");
        assert_eq!(rec.retry_after_seconds, 60);
        assert_eq!(store.remaining_ms_at("acct-a", now + 15_000), Some(45_000));
        let snap = store.snapshot_at(now + 15_000);
        assert_eq!(snap.len(), 1);
        assert_eq!(snap[0].remaining_seconds, 45);

        // Automatically recovers once deadline passes.
        assert_eq!(store.remaining_ms_at("acct-a", now + 60_000), None);
        assert!(store.snapshot_at(now + 60_000).is_empty());
    }

    #[test]
    fn failure_cooldown_preserves_model_scope_in_status() {
        let store = CooldownStore::default();
        let key = model_cooldown_key("sub", "test-model", Some(CredentialId::api("first")));
        let entry = store.record_failure(
            &key,
            "sub",
            None,
            Some("fallback"),
            Some("test-model"),
            "quota_exhausted",
            60_000,
        );
        let status = serde_json::to_value(store.snapshot_at(entry.started_unix_ms)).unwrap();
        assert_eq!(status[0]["model"], "test-model");
        assert_eq!(status[0]["reason"], "quota_exhausted");
        assert_eq!(status[0]["remaining_seconds"], 60);
        assert_eq!(store.remaining_ms_at("sub", entry.started_unix_ms), None);
    }

    #[test]
    fn huge_reset_headers_are_clamped_and_serialize_safely_without_panic() {
        let now = 1_798_200_000_000u128;
        let max_ts = now + MAX_RESET_HORIZON_MS;
        let mut h = HeaderMap::new();
        h.insert(
            "x-ratelimit-limit-tokens",
            HeaderValue::from_static("100000"),
        );
        h.insert(
            "x-ratelimit-remaining-tokens",
            HeaderValue::from_static("50000"),
        );
        h.insert(
            "x-ratelimit-reset-tokens",
            HeaderValue::from_static("999999999999999999999999999s"),
        );
        h.insert(
            "x-ratelimit-limit-requests",
            HeaderValue::from_static("100"),
        );
        h.insert(
            "x-ratelimit-remaining-requests",
            HeaderValue::from_static("50"),
        );
        h.insert(
            "x-ratelimit-reset-requests",
            HeaderValue::from_static("1e20"),
        );
        h.insert(
            "x-codex-primary-used-percent",
            HeaderValue::from_static("40"),
        );
        h.insert(
            "x-codex-primary-reset-after-seconds",
            HeaderValue::from_static("1e308"),
        );
        h.insert(
            "anthropic-ratelimit-unified-5h-utilization",
            HeaderValue::from_static("0.5"),
        );
        h.insert(
            "anthropic-ratelimit-unified-5h-reset",
            HeaderValue::from_static("999999999999999999999999999999999999999d"),
        );

        let wins = parse_rate_limit_headers("evil-upstream", &h, now);
        assert_eq!(wins.len(), 4);
        for w in &wins {
            let reset = w.reset_unix_ms.expect("clamped reset timestamp");
            assert!(reset <= max_ts, "reset {reset} exceeded horizon {max_ts}");
            assert!(reset <= u128::from(u64::MAX), "reset must fit in u64/JSON");
            let dyn_win = w.with_dynamic_countdown(now);
            assert!(dyn_win.reset_in_seconds.unwrap() <= (MAX_RESET_HORIZON_MS / 1_000) as u64 + 1);
            // Must serialize via serde_json::json! without panicking ("number out of range").
            let serialized = serde_json::json!({ "window": dyn_win });
            assert!(serialized["window"]["reset_unix_ms"].as_u64().is_some());
        }

        // Direct parse_reset_timestamp_ms edge cases
        assert_eq!(
            parse_reset_timestamp_ms("9999-12-31T23:59:59Z", now),
            Some(max_ts)
        );
        assert_eq!(parse_reset_timestamp_ms("1e20", now), Some(max_ts));
        assert_eq!(parse_reset_timestamp_ms("-50s", now), None);
        assert_eq!(parse_reset_timestamp_ms("NaNs", now), None);
    }

    #[test]
    fn negative_rate_limit_headers_are_rejected() {
        let now = 1_798_200_000_000u128;
        let mut h = HeaderMap::new();
        h.insert("x-ratelimit-limit-tokens", HeaderValue::from_static("-100"));
        h.insert(
            "x-ratelimit-remaining-tokens",
            HeaderValue::from_static("-50"),
        );
        h.insert(
            "anthropic-ratelimit-unified-5h-utilization",
            HeaderValue::from_static("-0.5"),
        );
        h.insert(
            "x-codex-primary-used-percent",
            HeaderValue::from_static("-12.5"),
        );
        let wins = parse_rate_limit_headers("bad-neg", &h, now);
        assert!(
            wins.is_empty(),
            "negative headers must be rejected: {wins:?}"
        );
    }

    #[test]
    fn negative_zero_rate_limit_and_reset_headers_are_rejected() {
        let now = 1_798_200_000_000u128;
        let mut h = HeaderMap::new();
        h.insert("x-ratelimit-limit-tokens", HeaderValue::from_static("-0.0"));
        h.insert(
            "x-ratelimit-remaining-tokens",
            HeaderValue::from_static("-0.0"),
        );
        h.insert("x-ratelimit-reset-tokens", HeaderValue::from_static("-0.0"));
        h.insert(
            "anthropic-ratelimit-unified-5h-utilization",
            HeaderValue::from_static("-0.0"),
        );
        h.insert(
            "x-codex-primary-used-percent",
            HeaderValue::from_static("-0.0%"),
        );
        h.insert(
            "x-codex-primary-reset-after-seconds",
            HeaderValue::from_static("-0.0"),
        );
        let wins = parse_rate_limit_headers("neg-zero", &h, now);
        assert!(
            wins.is_empty(),
            "IEEE-754 -0.0 headers must be rejected: {wins:?}"
        );
        assert_eq!(parse_reset_timestamp_ms("-0.0", now), None);
        assert_eq!(parse_reset_timestamp_ms("-0", now), None);
        // Positive 0.0 remains valid.
        assert_eq!(parse_reset_timestamp_ms("0.0", now), Some(now));
    }
}
