//! Optional Antigravity account quota probe.
//!
//! Only the published `usage -> data.groups -> buckets` shape is accepted.
//! Account quota is deliberately separate from the local gateway ledger.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    io::Read,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(5);
const MAX_OUTPUT_BYTES: u64 = 1 << 20;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Disabled,
    Available,
    Unavailable,
    UnsupportedSchema,
    Timeout,
    Error,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Bucket {
    pub window: String,
    pub remaining_percent: f64,
    pub reset_time: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Group {
    pub name: String,
    pub buckets: Vec<Bucket>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Report {
    pub source: &'static str,
    pub scope: &'static str,
    pub status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub groups: Option<Vec<Group>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<&'static str>,
}

impl Status {
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Available => "available",
            Self::Unavailable => "unavailable",
            Self::UnsupportedSchema => "unsupported_schema",
            Self::Timeout => "timeout",
            Self::Error => "error",
        }
    }
}
impl Report {
    pub const fn disabled() -> Self {
        Self {
            source: "antigravity",
            scope: "external_account_quota",
            status: Status::Disabled,
            groups: None,
            message: None,
        }
    }
    fn message(status: Status, message: &'static str) -> Self {
        Self {
            source: "antigravity",
            scope: "external_account_quota",
            status,
            groups: None,
            message: Some(message),
        }
    }
    fn available(groups: Vec<Group>) -> Self {
        Self {
            source: "antigravity",
            scope: "external_account_quota",
            status: Status::Available,
            groups: Some(groups),
            message: None,
        }
    }
}

#[derive(Deserialize)]
struct CommandOutput {
    command: CommandBody,
}
#[derive(Deserialize)]
struct CommandBody {
    name: String,
    data: UsageData,
}
#[derive(Deserialize)]
struct UsageData {
    groups: Vec<UsageGroup>,
}
#[derive(Deserialize)]
struct UsageGroup {
    name: String,
    buckets: Vec<UsageBucket>,
}
#[derive(Deserialize)]
struct UsageBucket {
    window: String,
    remaining_fraction: f64,
    reset_time: String,
}

fn iso_utc(value: &str) -> bool {
    let b = value.as_bytes();
    if b.len() != 20
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
        || b[19] != b'Z'
        || !b
            .iter()
            .enumerate()
            .all(|(i, c)| matches!(i, 4 | 7 | 10 | 13 | 16 | 19) || c.is_ascii_digit())
    {
        return false;
    }
    let year = u32::from(b[0] - b'0') * 1000
        + u32::from(b[1] - b'0') * 100
        + u32::from(b[2] - b'0') * 10
        + u32::from(b[3] - b'0');
    let month = u32::from(b[5] - b'0') * 10 + u32::from(b[6] - b'0');
    let day = u32::from(b[8] - b'0') * 10 + u32::from(b[9] - b'0');
    let hour = u32::from(b[11] - b'0') * 10 + u32::from(b[12] - b'0');
    let minute = u32::from(b[14] - b'0') * 10 + u32::from(b[15] - b'0');
    let second = u32::from(b[17] - b'0') * 10 + u32::from(b[18] - b'0');
    if year == 0 || month == 0 || month > 12 || hour > 23 || minute > 59 || second > 59 {
        return false;
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    day >= 1 && day <= days[(month - 1) as usize]
}

fn parse(value: Value) -> Result<Vec<Group>, &'static str> {
    let output: CommandOutput =
        serde_json::from_value(value).map_err(|_| "agy usage JSON schema is unsupported")?;
    if output.command.name != "usage" {
        return Err("agy usage JSON schema is unsupported");
    }
    let mut groups = Vec::with_capacity(output.command.data.groups.len());
    for group in output.command.data.groups {
        if group.name.trim().is_empty() {
            return Err("agy usage JSON schema is unsupported");
        }
        let mut buckets = Vec::with_capacity(group.buckets.len());
        for bucket in group.buckets {
            if bucket.window.trim().is_empty()
                || !bucket.remaining_fraction.is_finite()
                || !(0.0..=1.0).contains(&bucket.remaining_fraction)
                || !iso_utc(&bucket.reset_time)
            {
                return Err("agy usage JSON schema is unsupported");
            }
            buckets.push(Bucket {
                window: bucket.window,
                remaining_percent: bucket.remaining_fraction * 100.0,
                reset_time: bucket.reset_time,
            });
        }
        groups.push(Group {
            name: group.name,
            buckets,
        });
    }
    Ok(groups)
}

/// Run only after explicit `--antigravity-usage`. stderr and raw output are never exposed.
pub fn fetch() -> Report {
    let mut command = Command::new("agy");
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = match command
        .args(["usage", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(_) => {
            return Report::message(Status::Unavailable, "agy is not installed or not on PATH");
        }
    };
    let Ok(tree) = crate::process_tree::ProcessTree::for_command(&child) else {
        let _ = child.kill();
        let _ = child.wait();
        return Report::message(Status::Error, "could not supervise agy");
    };
    let stop = |child: &mut std::process::Child| {
        drop(tree);
        let _ = child.kill();
        let _ = child.wait();
    };
    let Some(mut stdout) = child.stdout.take() else {
        stop(&mut child);
        return Report::message(Status::Error, "agy returned no usage output");
    };
    let (tx, rx) = mpsc::sync_channel(1);
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = stdout
            .by_ref()
            .take(MAX_OUTPUT_BYTES + 1)
            .read_to_end(&mut bytes);
        let _ = tx.send((result, bytes));
    });
    let started = Instant::now();
    // The reader can prove overflow before the producer exits. A producer
    // may stay alive even after its pipe closes, so reap it immediately then.
    let remaining = TIMEOUT.saturating_sub(started.elapsed());
    let Ok((read_result, bytes)) = rx.recv_timeout(remaining) else {
        stop(&mut child);
        // An unrelated process could also hold a duplicate pipe.
        // Keep the deadline bounded even in that case.
        if rx.recv_timeout(Duration::from_millis(250)).is_ok() {
            let _ = reader.join();
        }
        return Report::message(Status::Timeout, "agy usage timed out after 5 seconds");
    };
    let _ = reader.join();
    if bytes.len() as u64 > MAX_OUTPUT_BYTES {
        stop(&mut child);
        return Report::message(
            Status::UnsupportedSchema,
            "agy usage output exceeds the supported size",
        );
    }
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= TIMEOUT => {
                stop(&mut child);
                return Report::message(Status::Timeout, "agy usage timed out after 5 seconds");
            }
            Ok(None) => thread::sleep(Duration::from_millis(25)),
            Err(_) => {
                stop(&mut child);
                return Report::message(Status::Error, "agy usage could not be checked");
            }
        }
    };
    if !status.success() {
        return Report::message(
            Status::Unavailable,
            "agy usage is unavailable for this account or login method",
        );
    }
    if read_result.is_err() {
        return Report::message(Status::Error, "could not read agy usage output");
    }
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return Report::message(
            Status::UnsupportedSchema,
            "agy returned non-JSON usage output",
        );
    };
    parse(value).map_or_else(
        |message| Report::message(Status::UnsupportedSchema, message),
        Report::available,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn valid() -> Value {
        serde_json::json!({"command":{"name":"usage","data":{"groups":[{"name":"Gemini","description":"secret","buckets":[{"id":"private","name":"Five hour","description":"secret","window":"5h","remaining_fraction":0.6814809,"reset_time":"2026-12-31T12:34:56Z"},{"id":"x","name":"Weekly","description":"x","window":"week","remaining_fraction":1,"reset_time":"2027-01-01T00:00:00Z"}]},{"name":"Empty","buckets":[]}]}}})
    }
    #[test]
    fn parses_whitelist_and_percent() {
        let groups = parse(valid()).unwrap();
        assert_eq!(groups[0].name, "Gemini");
        assert!((groups[0].buckets[0].remaining_percent - 68.14809).abs() < 1e-9);
        assert_eq!(groups[0].buckets[1].remaining_percent, 100.0);
        assert_eq!(groups[0].buckets[0].reset_time, "2026-12-31T12:34:56Z");
    }
    #[test]
    fn validates_utc_calendar_and_leap_days() {
        assert!(iso_utc("2024-02-29T23:59:59Z"));
        assert!(!iso_utc("2023-02-29T23:59:59Z"));
        assert!(!iso_utc("2024-04-31T00:00:00Z"));
        assert!(!iso_utc("2024-99-01T00:00:00Z"));
    }
    #[test]
    fn rejects_missing_zero_and_out_of_range() {
        let mut v = valid();
        v["command"]["data"]["groups"][0]["buckets"][0]["remaining_fraction"] =
            serde_json::json!(0);
        assert_eq!(parse(v).unwrap()[0].buckets[0].remaining_percent, 0.0);
        for x in [-0.1, 1.1] {
            let mut bad = valid();
            bad["command"]["data"]["groups"][0]["buckets"][0]["remaining_fraction"] =
                serde_json::json!(x);
            assert!(parse(bad).is_err());
        }
    }
    #[test]
    fn rejects_unknown_schema_without_raw_fields() {
        let value = serde_json::json!({"command":{"name":"usage","data":{"wrong":[]}}});
        assert!(parse(value).is_err());
        let report = Report::message(Status::UnsupportedSchema, "schema unsupported");
        let out = serde_json::to_value(report).unwrap();
        assert!(
            out.get("id").is_none()
                && out.get("description").is_none()
                && out.get("conversation_id").is_none()
        );
    }
    #[test]
    fn disabled_report_is_separate() {
        let report = Report::disabled();
        assert_eq!(report.status, Status::Disabled);
        assert!(report.groups.is_none());
    }
}
