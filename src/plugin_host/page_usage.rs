//! Project only aggregates into reviewed static pages. Opening a live
//! UsageLedger here would also create locks and a background flusher.
use super::Result;
use crate::ledger::{LedgerSnapshot, TimeWindow, UsageEvent};
use serde_json::{Value, json};
use std::{
    fs,
    io::{ErrorKind, Read},
    path::Path,
};

const MAX_LEDGER_BYTES: u64 = 8 * 1024 * 1024;
const MAX_LEDGER_EVENTS: usize = 8192;
const BAD: &str = "usage ledger could not be read";
const LARGE: &str = "usage history exceeds the page snapshot limit; refusing to truncate";

fn read_events(path: &Path) -> Result<Vec<UsageEvent>> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
        _ => return Err(BAD),
    };
    let meta = file.metadata().map_err(|_| BAD)?;
    if !meta.is_file() {
        return Err("usage ledger is not a regular file");
    }
    if meta.len() > MAX_LEDGER_BYTES {
        return Err(LARGE);
    }
    let mut bytes = Vec::new();
    file.take(MAX_LEDGER_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| BAD)?;
    if bytes.len() as u64 > MAX_LEDGER_BYTES {
        return Err(LARGE);
    }
    if !bytes.is_empty() && !bytes.ends_with(b"\n") {
        return Err("usage ledger contains an incomplete record");
    }
    let mut events = Vec::new();
    for line in std::str::from_utf8(&bytes).map_err(|_| BAD)?.lines() {
        if events.len() == MAX_LEDGER_EVENTS {
            return Err(LARGE);
        }
        events.push(serde_json::from_str(line).map_err(|_| "invalid usage record")?);
    }
    Ok(events)
}

fn one(events: &[UsageEvent], period: &str, since: u128, now: u128) -> Value {
    let mut ledger = LedgerSnapshot::default();
    for event in events
        .iter()
        .filter(|e| (since..=now).contains(&e.time_unix_ms))
    {
        ledger.apply(event);
    }
    let mut rows: Vec<_> = ledger.by_model.into_iter().collect();
    rows.sort_by(|(an, a), (bn, b)| {
        (b.total_tokens(), b.requests, an).cmp(&(a.total_tokens(), a.requests, bn))
    });
    let models:Vec<_>=rows.into_iter().take(20).map(|(name,m)| json!({"model":name,"calls":m.requests,"input":m.input_tokens,"output":m.output_tokens,"cost":m.cost_usd})).collect();
    let t = ledger.totals;
    json!({"period":period,"since":since,"calls":t.requests,"errors":t.errors,"input":t.input_tokens,"output":t.output_tokens,"cacheRead":t.cache_read_tokens,"cost":t.cost_usd,"unpriced":t.unpriced_requests,"models":models})
}

pub(super) fn summaries() -> Result<Value> {
    let dir = crate::ledger::ledger_dir().ok_or("usage ledger is not configured")?;
    let events = read_events(&dir.join("usage.jsonl"))?;
    let now = crate::share::now_unix_ms();
    let mut result = json!({});
    for window in [TimeWindow::Today, TimeWindow::Days7, TimeWindow::Days30] {
        result[window.as_str()] = one(
            &events,
            window.as_str(),
            window.since_ms(now).ok_or(BAD)?,
            now,
        );
    }
    Ok(result)
}
pub(super) fn daily(offset: i32) -> Result<Value> {
    let dir = crate::ledger::ledger_dir().ok_or("usage ledger is not configured")?;
    let events = read_events(&dir.join("usage.jsonl"))?;
    Ok(day_rows(events, crate::share::now_unix_ms(), offset))
}

fn day_rows(events: Vec<UsageEvent>, now: u128, offset: i32) -> Value {
    let day = |t: u128| {
        crate::share::format_utc_iso8601(t.saturating_add_signed(i128::from(offset) * 60000))[..10]
            .to_owned()
    };
    let mut buckets = std::collections::BTreeMap::new();
    for ev in events.into_iter().filter(|ev| ev.time_unix_ms <= now) {
        let key = (
            day(ev.time_unix_ms),
            ev.agent.clone(),
            ev.provider.clone(),
            ev.model.clone().unwrap_or_default(),
        );
        buckets
            .entry(key)
            .or_insert_with(crate::ledger::Bucket::default)
            .apply_event(&ev);
    }
    let rows:Vec<_>=buckets.into_iter().map(|((date,agent,provider,model),b)|json!({
        "date":date,"agent":agent,"provider":provider,"model":model,"calls":b.requests,
        "input":b.input_tokens,"output":b.output_tokens,"cacheRead":b.cache_read_tokens,
        "cacheWrite":b.cache_write_tokens,"errors":b.errors,"unpriced":b.unpriced_requests,"cost":b.cost_usd
    })).collect();
    json!({"daily":rows,"today":day(now),"offset":offset})
}

#[cfg(test)]
mod tests {
    use super::*;
    fn ev(model: &str, t: u128) -> UsageEvent {
        UsageEvent {
            time_unix_ms: t,
            provider: "p".into(),
            group: None,
            agent: "a".into(),
            client: "c".into(),
            caller: None,
            model: Some(model.into()),
            request_model: None,
            account: Some("secret".into()),
            route: "/v1/chat/completions".into(),
            status: 200,
            failed: false,
            failover: false,
            input_bytes: 1,
            output_bytes: 1,
            input_tokens: 10,
            output_tokens: 5,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            estimated_input_tokens: 0,
            estimated_output_tokens: 0,
            estimated: false,
            cost_usd: 0.0,
            cache_saved_usd: 0.0,
            priced: false,
            ttfb_ms: None,
            duration_ms: None,
        }
    }
    #[test]
    fn daily_projected_before_export() {
        let d = day_rows(
            vec![
                ev("m", 57599999),
                ev("m", 57600000),
                ev("m", 57600001),
                ev("future", 58000000),
            ],
            57700000,
            480,
        );
        assert_eq!(d["today"], "1970-01-02");
        assert_eq!(d["daily"][0]["date"], "1970-01-01");
        assert_eq!(d["daily"][1]["calls"], 2);
        assert_eq!(d["daily"][1]["input"], 20);
        for needle in [
            "secret",
            "future",
            "time_unix_ms",
            "route",
            "caller",
            "account",
        ] {
            assert!(!d.to_string().contains(needle));
        }
    }
    #[test]
    fn time_boundaries_and_model_totals_do_not_disclose_accounts() {
        let mut second = ev("same", 100);
        second.provider = "other-provider".into();
        let result = one(
            &[ev("same", 90), second, ev("old", 89), ev("future", 101)],
            "7d",
            90,
            100,
        );
        assert_eq!(result["calls"], 2);
        assert_eq!(result["models"][0]["calls"], 2);
        assert_eq!(result["models"].as_array().unwrap().len(), 1);
        assert_eq!(result["since"], 90);
        assert_eq!(result["unpriced"], 2);
        for field in ["other-provider", "secret", "chat/completions"] {
            assert!(!result.to_string().contains(field));
        }
    }
    #[test]
    fn top_twenty_uses_token_count_then_calls_and_name() {
        let mut events: Vec<_> = (0..24).map(|i| ev(&format!("m{i:02}"), 1)).collect();
        events[23].input_tokens = 1000;
        let result = one(&events, "today", 0, 1);
        assert_eq!(result["calls"], 24);
        assert_eq!(result["models"].as_array().unwrap().len(), 20);
        assert_eq!(result["models"][0]["model"], "m23");
        assert_eq!(result["models"][1]["model"], "m00");
    }
    #[test]
    fn incomplete_invalid_and_oversized_ledgers_fail_without_writes() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("usage.jsonl");
        assert!(read_events(&p).unwrap().is_empty());
        assert!(!p.exists());
        for data in ["{}", "{}\n"] {
            fs::write(&p, data).unwrap();
            assert!(read_events(&p).is_err());
            assert_eq!(fs::read_to_string(&p).unwrap(), data);
        }
        fs::File::create(&p)
            .unwrap()
            .set_len(MAX_LEDGER_BYTES + 1)
            .unwrap();
        assert_eq!(read_events(&p).unwrap_err(), LARGE);
        assert!(read_events(dir.path()).is_err());
    }
}
