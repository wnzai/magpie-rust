//! Offline alert-preview rules for the reviewed mail-watch contract.
//!
//! This module never reads files, opens sockets, or renders message contents. It
//! accepts synthetic observations and emits only an event category, HTTP status
//! (when applicable), quota percentage (when applicable), and a suggestion.
use std::collections::{HashMap, VecDeque};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventCategory {
    Error,
    QuotaLow,
    QuotaExhausted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Suggestion {
    CheckRequest,
    RetryAfterRecovery,
    WaitForRateLimit,
    ReduceUsage,
    WaitForQuotaReset,
}

/// The complete public preview shape. Deliberately excludes provider, account,
/// model, endpoint, error text, addresses, and credentials.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlertPreview {
    pub category: EventCategory,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status_code: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quota_percent: Option<f64>,
    pub suggestion: Suggestion,
}

#[derive(Debug, Clone)]
pub enum SyntheticEvent {
    Error { provider: String, status: u16, error_type: String },
    Quota { provider: String, window: String, used_percent: f64, resets_at_ms: Option<i64> },
    Success { provider: String, error_type: String },
    QuotaRecovered { provider: String, window: String, used_percent: f64 },
}

#[derive(Debug, Clone)]
pub struct WatchRules {
    pub errors: bool,
    pub quota_exhausted: bool,
    pub quota_low: bool,
    pub quota_low_percent: f64,
    pub error_cooldown_ms: i64,
    pub quota_cooldown_ms: i64,
    pub max_per_hour: usize,
}

impl Default for WatchRules {
    fn default() -> Self {
        Self {
            errors: true,
            quota_exhausted: true,
            quota_low: false,
            quota_low_percent: 90.0,
            error_cooldown_ms: 10 * 60 * 1000,
            quota_cooldown_ms: 240 * 60 * 1000,
            max_per_hour: 20,
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct RuleState {
    errors: HashMap<String, i64>,
    quotas: HashMap<String, i64>,
    mailed: VecDeque<i64>,
}

impl RuleState {
    /// Evaluate one synthetic observation at `now_ms`. Suppressed events and
    /// successful recovery observations return `None`.
    pub fn preview(&mut self, rules: &WatchRules, event: &SyntheticEvent, now_ms: i64) -> Option<AlertPreview> {
        self.prune(now_ms);
        match event {
            SyntheticEvent::Success { provider, error_type } => {
                let prefix = if error_type.is_empty() {
                    format!("{provider}|")
                } else {
                    format!("{provider}|{error_type}")
                };
                self.errors.retain(|key, _| !key.starts_with(&prefix));
                None
            }
            SyntheticEvent::QuotaRecovered { provider, window, .. } => {
                self.quotas.remove(&quota_key(provider, window, EventCategory::QuotaExhausted));
                self.quotas.remove(&quota_key(provider, window, EventCategory::QuotaLow));
                None
            }
            SyntheticEvent::Error { provider, status, error_type } => {
                if !rules.errors || !(400..=599).contains(status) {
                    return None;
                }
                let key = error_key(provider, error_type, *status);
                if cooled(&self.errors, &key, now_ms, rules.error_cooldown_ms) || !self.reserve(rules, now_ms) {
                    return None;
                }
                self.errors.insert(key, now_ms);
                Some(AlertPreview { category: EventCategory::Error, status_code: Some(*status), quota_percent: None, suggestion: error_suggestion(*status) })
            }
            SyntheticEvent::Quota { provider, window, used_percent, resets_at_ms } => {
                if !used_percent.is_finite() || *used_percent < 0.0 || resets_at_ms.is_some_and(|t| t <= now_ms) {
                    return None;
                }
                let (category, suggestion) = if rules.quota_exhausted && *used_percent >= 100.0 {
                    (EventCategory::QuotaExhausted, Suggestion::WaitForQuotaReset)
                } else if rules.quota_low && rules.quota_low_percent.is_finite() && rules.quota_low_percent > 0.0 && rules.quota_low_percent < 100.0 && *used_percent >= rules.quota_low_percent {
                    (EventCategory::QuotaLow, Suggestion::ReduceUsage)
                } else {
                    return None;
                };
                let key = quota_key(provider, window, category);
                if cooled(&self.quotas, &key, now_ms, rules.quota_cooldown_ms) || !self.reserve(rules, now_ms) {
                    return None;
                }
                self.quotas.insert(key, now_ms);
                Some(AlertPreview { category, status_code: None, quota_percent: Some(*used_percent), suggestion })
            }
        }
    }

    fn reserve(&mut self, rules: &WatchRules, now_ms: i64) -> bool {
        if self.mailed.len() >= rules.max_per_hour { return false; }
        self.mailed.push_back(now_ms);
        true
    }

    fn prune(&mut self, now_ms: i64) {
        let cutoff = now_ms.saturating_sub(60 * 60 * 1000);
        while self.mailed.front().is_some_and(|t| *t <= cutoff) { self.mailed.pop_front(); }
        self.errors.retain(|_, t| *t > now_ms.saturating_sub(24 * 60 * 60 * 1000));
        self.quotas.retain(|_, t| *t > now_ms.saturating_sub(24 * 60 * 60 * 1000));
    }
}

fn cooled(sent: &HashMap<String, i64>, key: &str, now_ms: i64, cooldown_ms: i64) -> bool {
    sent.get(key).is_some_and(|last| now_ms.saturating_sub(*last) < cooldown_ms.max(0))
}

fn error_key(provider: &str, error_type: &str, status: u16) -> String {
    format!("{}|{}", provider, if error_type.is_empty() { status.to_string() } else { error_type.to_owned() })
}
fn quota_key(provider: &str, window: &str, category: EventCategory) -> String {
    format!("{}|{}|{:?}", provider, window, category)
}
fn error_suggestion(status: u16) -> Suggestion {
    match status {
        429 => Suggestion::WaitForRateLimit,
        500..=599 => Suggestion::RetryAfterRecovery,
        _ => Suggestion::CheckRequest,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const NOW: i64 = 1_000_000;

    #[test]
    fn status_contract_and_recovery_are_deterministic() {
        let mut s = RuleState::default();
        let r = WatchRules::default();
        assert_eq!(s.preview(&r, &SyntheticEvent::Error { provider: "p".into(), status: 429, error_type: "rate".into() }, NOW).unwrap().suggestion, Suggestion::WaitForRateLimit);
        assert!(s.preview(&r, &SyntheticEvent::Error { provider: "p".into(), status: 429, error_type: "rate".into() }, NOW + 1).is_none());
        s.preview(&r, &SyntheticEvent::Success { provider: "p".into(), error_type: "rate".into() }, NOW + 2);
        assert!(s.preview(&r, &SyntheticEvent::Error { provider: "p".into(), status: 429, error_type: "rate".into() }, NOW + 3).is_some());
        assert!(s.preview(&r, &SyntheticEvent::Error { provider: "p".into(), status: 399, error_type: "x".into() }, NOW + 4).is_none());
    }

    #[test]
    fn quota_threshold_cooldown_reset_and_stale_window() {
        let mut s = RuleState::default();
        let mut r = WatchRules::default();
        r.quota_low = true;
        assert_eq!(s.preview(&r, &SyntheticEvent::Quota { provider: "p".into(), window: "day".into(), used_percent: 90.0, resets_at_ms: Some(NOW + 1000) }, NOW).unwrap().category, EventCategory::QuotaLow);
        assert!(s.preview(&r, &SyntheticEvent::Quota { provider: "p".into(), window: "day".into(), used_percent: 95.0, resets_at_ms: Some(NOW + 1000) }, NOW + 1).is_none());
        assert!(s.preview(&r, &SyntheticEvent::Quota { provider: "p".into(), window: "day".into(), used_percent: 95.0, resets_at_ms: Some(NOW - 1) }, NOW + 2).is_none());
        s.preview(&r, &SyntheticEvent::QuotaRecovered { provider: "p".into(), window: "day".into(), used_percent: 10.0 }, NOW + 3);
        assert!(s.preview(&r, &SyntheticEvent::Quota { provider: "p".into(), window: "day".into(), used_percent: 95.0, resets_at_ms: Some(NOW + 1000) }, NOW + 4).is_some());
    }

    #[test]
    fn output_has_only_allowed_fields() {
        let mut s = RuleState::default();
        let out = serde_json::to_value(s.preview(&WatchRules::default(), &SyntheticEvent::Error { provider: "secret-provider".into(), status: 503, error_type: "secret".into() }, NOW).unwrap()).unwrap();
        assert_eq!(out.as_object().unwrap().len(), 3);
        assert!(!out.to_string().contains("secret"));
    }
}
