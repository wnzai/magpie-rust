//! Replay the reviewed 0.1.0 watch rules in memory, without hooks, SMTP or saved cursors.
use super::{Result, source, state_path};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::{IsTerminal, Read},
};

pub(super) const DIGEST: &str = "f46edd0ad07522f43bc7f7e9aee5eb3cdcf272eec3bcc3c156077f4c62418583";
const BAD: &str = "Expected Mail Watch JSON with chronological scans and valid watch settings";
const LIMIT: u64 = 8 * 1024 * 1024;
const HOUR: u64 = 3_600_000;

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
struct Watch {
    errors: Option<bool>,
    quota_exhausted: Option<bool>,
    quota_low: bool,
    quota_low_pct: Option<f64>,
    providers: HashSet<String>,
    clear_on_recovery: bool,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Cooldown {
    error: Option<u32>,
    quota: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Input {
    #[serde(default)]
    watch: Watch,
    #[serde(default)]
    cooldown_minutes: Cooldown,
    max_mails_per_hour: Option<usize>,
    scans: Vec<Scan>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scan {
    now_ms: u64,
    #[serde(default)]
    usage: Vec<Outcome>,
    #[serde(default)]
    quotas: serde_json::Map<String, Value>,
}

#[derive(Deserialize)]
struct Outcome {
    #[serde(default)]
    provider: String,
    status: u16,
    #[serde(default)]
    handed_on: bool,
    err_type: Option<String>,
}

#[derive(PartialEq, Eq, Hash)]
enum Key {
    Error(String, String),
    Quota(std::sync::Arc<str>, String, bool),
}

#[derive(Default)]
struct Preview {
    cooldowns: HashMap<Key, u64>,
    hour: VecDeque<u64>,
    alerts: Vec<Value>,
    capped: usize,
}

impl Preview {
    fn consider(&mut self, key: Key, minutes: u32, now: u64, cap: usize, alert: Value) {
        if self.cooldowns.get(&key).is_some_and(|until| now < *until) {
            return;
        }
        // The original watch marks the key before it applies its rolling mail cap.
        if minutes != 0 {
            self.cooldowns
                .insert(key, now.saturating_add(u64::from(minutes) * 60_000));
        }
        while self
            .hour
            .front()
            .is_some_and(|t| now.saturating_sub(*t) >= HOUR)
        {
            self.hour.pop_front();
        }
        if self.hour.len() >= cap {
            self.capped += 1;
            return;
        }
        self.hour.push_back(now);
        self.alerts.push(alert);
    }
    fn outcome(&mut self, row: Outcome, now: u64, mins: u32, cap: usize) {
        if row.handed_on || !(400..=599).contains(&row.status) {
            return;
        }
        let reason = row
            .err_type
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| row.status.to_string());
        let suggestion = match row.status {
            429 => "wait_for_rate_limit",
            500..=599 => "retry_after_recovery",
            _ => "check_request",
        };
        self.consider(
            Key::Error(row.provider, reason),
            mins,
            now,
            cap,
            json!({"category":"error","status_code":row.status,"suggestion":suggestion}),
        );
    }
    fn result(self) -> Value {
        json!({"alerts":self.alerts,"capped":self.capped,"sent":false})
    }
}

// A missing or unreadable reset does not prove the window is stale.
fn reset_ms(raw: &Value) -> Option<i128> {
    if let Some(t) = raw.as_i64() {
        return Some(if t > 1_000_000_000_000 {
            i128::from(t)
        } else {
            i128::from(t) * 1000
        });
    }
    let text = raw.as_str()?;
    if !text.is_ascii()
        || !(20..=40).contains(&text.len())
        || !text.as_bytes()[..4].iter().all(u8::is_ascii_digit)
        || text.as_bytes()[4] != b'-'
    {
        return None;
    }
    let (stamp, offset) = if text.ends_with(['Z', 'z']) {
        (text, 0)
    } else {
        let (prefix, zone) = text.split_at(text.len() - 6);
        let sign = match &zone[..1] {
            "+" => 1,
            "-" => -1,
            _ => return None,
        };
        let h = zone[1..3].parse::<u8>().ok()?;
        let m = zone[4..].parse::<u8>().ok()?;
        if h > 23 || m > 59 || &zone[3..4] != ":" {
            return None;
        }
        (prefix, sign * (i128::from(h) * 60 + i128::from(m)) * 60_000)
    };
    let utc = stamp.trim_end_matches(['Z', 'z']);
    Some(crate::observability::parse_rfc3339_utc_ms(&format!("{utc}Z"))? as i128 - offset)
}

fn replay(input: Input) -> Result<Value> {
    let w = input.watch;
    let listed = |p: &str| w.providers.is_empty() || w.providers.contains(p);
    let low = w.quota_low_pct.unwrap_or(90.);
    let cap = input.max_mails_per_hour.unwrap_or(20);
    if cap == 0
        || ((w.quota_low || w.clear_on_recovery) && !(low > 0. && low < 100.))
        || input.scans.is_empty()
    {
        return Err(BAD);
    }
    let mut preview = Preview::default();
    let mut previous = 0;
    for scan in input.scans {
        let now = scan.now_ms;
        if now < previous {
            return Err(BAD);
        }
        previous = now;
        if w.errors.unwrap_or(true) {
            for row in scan.usage {
                if w.clear_on_recovery && !row.handed_on && (200..300).contains(&row.status) {
                    if let Some(reason) = row.err_type {
                        preview.cooldowns.remove(&Key::Error(row.provider, reason));
                    }
                    continue;
                }
                if listed(&row.provider) {
                    preview.outcome(row, now, input.cooldown_minutes.error.unwrap_or(10), cap);
                }
            }
        }
        for (key, entry) in scan.quotas {
            if key.len() > 1024 {
                return Err(BAD);
            }
            let provider = key.split_once('/').map_or(key.as_str(), |(p, _)| p);
            if !listed(provider) {
                continue;
            }
            let Some(windows) = entry["quota"]["windows"].as_array() else {
                continue;
            };
            let key = std::sync::Arc::<str>::from(key);
            for window in windows {
                let used = window["used"]
                    .as_f64()
                    .or_else(|| window["used"].as_str()?.trim().parse().ok())
                    .filter(|v| v.is_finite() && *v >= 0.)
                    .ok_or(BAD)?;
                if reset_ms(&window["resetsAt"]).is_some_and(|t| t < i128::from(now)) {
                    continue;
                }
                let name = window["name"].as_str().unwrap_or_default();
                if w.clear_on_recovery && used < low {
                    for exhausted in [true, false] {
                        preview.cooldowns.remove(&Key::Quota(
                            key.clone(),
                            name.to_owned(),
                            exhausted,
                        ));
                    }
                }
                let exhausted = used >= 100.;
                let (kind, suggestion) = if exhausted && w.quota_exhausted.unwrap_or(true) {
                    ("quota_exhausted", "wait_for_quota_reset")
                } else if !exhausted && w.quota_low && used >= low {
                    ("quota_low", "reduce_usage")
                } else {
                    continue;
                };
                preview.consider(
                    Key::Quota(key.clone(), name.to_owned(), exhausted),
                    input.cooldown_minutes.quota.unwrap_or(240),
                    now,
                    cap,
                    json!({"category":kind,"quota_percent":used,"suggestion":suggestion}),
                );
            }
        }
    }
    Ok(preview.result())
}

pub(super) fn run(recent: Option<u32>) -> Result<Value> {
    const INSTALL: &str =
        "Install the reviewed @magpie-community/hooks-mail-watch@0.1.0 package first";
    let store = state_path()?.with_file_name("plugin-packages");
    if !store.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(INSTALL);
    }
    let (report, _) = source::review(&store.join(DIGEST), false).map_err(|_| INSTALL)?;
    if report["sha256"] != DIGEST || report["review_only"] != true {
        return Err(INSTALL);
    }
    if let Some(minutes) = recent {
        let dir = crate::ledger::ledger_dir().ok_or("usage ledger is not configured")?;
        let mut events = crate::ledger::page_events(&dir.join("usage.jsonl"))?;
        let now = crate::share::now_unix_ms();
        let since = now.saturating_sub(u128::from(minutes) * 60_000);
        events.retain(|e| (since..=now).contains(&e.time_unix_ms));
        events.sort_by_key(|e| e.time_unix_ms);
        let mut preview = Preview::default();
        for ev in events {
            preview.outcome(
                Outcome {
                    provider: ev.provider,
                    status: ev.status,
                    handed_on: false,
                    err_type: None,
                },
                ev.time_unix_ms as u64,
                10,
                20,
            );
        }
        return Ok(preview.result());
    }
    if std::io::stdin().is_terminal() {
        return Err("Pipe a JSON scan into mail-watch or explicitly select --recent-minutes 60");
    }
    let mut bytes = Vec::new();
    std::io::stdin()
        .take(LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| BAD)?;
    if bytes.len() as u64 > LIMIT {
        return Err("Mail Watch input exceeds 8 MiB");
    }
    let Ok((value, false)) = crate::block_patterns::parse_json_checking_duplicates(&bytes) else {
        return Err(BAD);
    };
    replay(serde_json::from_value(value).map_err(|_| BAD)?)
}

pub(in crate::plugin) fn display(value: &Value) {
    let alerts = value["alerts"].as_array().expect("preview alerts");
    println!(
        "Mail Watch · {} alerts · {} over hourly limit · no email sent",
        alerts.len(),
        value["capped"]
    );
    for alert in alerts {
        let hint = match alert["suggestion"].as_str() {
            Some("wait_for_rate_limit") => "Wait for the rate limit to reset.",
            Some("retry_after_recovery") => "Retry after service recovery.",
            Some("reduce_usage") => "Approaching quota. Reduce usage.",
            Some("wait_for_quota_reset") => "Quota exhausted. Wait for reset.",
            _ => "Check the request and service settings.",
        };
        if let Some(status) = alert["status_code"].as_u64() {
            println!("HTTP {status} · {hint}");
        } else if let Some(used) = alert["quota_percent"].as_f64() {
            println!("{used}% used · {hint}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn preview(raw: Value) -> Value {
        replay(serde_json::from_value(raw).unwrap()).unwrap()
    }
    #[test]
    fn recovery_does_not_shorten_default_cooldown() {
        let data = json!({"scans":[
            {"now_ms":1,"usage":[{"provider":"p","status":503,"err_type":"a"},{"provider":"p","status":503,"err_type":"ab"}]},
            {"now_ms":2,"usage":[{"provider":"p","status":200,"err_type":"a"}]},
            {"now_ms":3,"usage":[{"provider":"p","status":503,"err_type":"a"},{"provider":"p","status":503,"err_type":"ab"}]}
        ]});
        assert_eq!(preview(data.clone())["alerts"].as_array().unwrap().len(), 2);
        let mut opted = data;
        opted["watch"] = json!({"clearOnRecovery":true});
        assert_eq!(preview(opted)["alerts"].as_array().unwrap().len(), 3);
    }
    #[test]
    fn quota_windows_are_independent_and_exhaustion_is_not_low() {
        let window =
            json!({"quota":{"windows":[{"name":"day","used":90},{"name":"day","used":100}]}});
        let data = json!({"watch":{"providers":["p"],"quotaLow":true,"quotaExhausted":false},"scans":[{
            "now_ms":1234,"quotas":{"p/private1":window,"p/private2":window,"q/private3":window}}]});
        let result = preview(data);
        assert_eq!(result["alerts"].as_array().unwrap().len(), 2);
        assert!(
            result["alerts"]
                .as_array()
                .unwrap()
                .iter()
                .all(|v| v["category"] == "quota_low" && v["quota_percent"] == 90.0)
        );
        assert!(!result.to_string().contains("private"));
    }
    #[test]
    fn compares_epoch_seconds_milliseconds_and_offsets() {
        for time in [
            json!(1704067200),
            json!(1704067200000_u64),
            json!("2024-01-01T00:00:00Z"),
            json!("2024-01-01T08:00:00+08:00"),
            json!("2023-12-31T19:00:00-05:00"),
        ] {
            assert_eq!(reset_ms(&time), Some(1704067200000));
        }
        assert_eq!(reset_ms(&json!("unknown")), None);
    }
    #[test]
    fn long_cooldown_and_rolling_cap() {
        let a = json!({"provider":"a","status":503});
        let b = json!({"provider":"b","status":429});
        let result = preview(
            json!({"maxMailsPerHour":1,"cooldownMinutes":{"error":2880},"scans":[
                {"now_ms":0,"usage":[a,b]},
                {"now_ms":86400000,"usage":[b,a]},
                {"now_ms":172800000,"usage":[b]}
            ]}),
        );
        assert_eq!(result["capped"], 1);
        assert_eq!(result["alerts"].as_array().unwrap().len(), 2);
        assert_eq!(result["alerts"][1]["status_code"], 429);
    }
}
