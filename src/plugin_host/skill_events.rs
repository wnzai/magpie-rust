//! Conservative extraction from a single, explicitly supplied session.
use super::Result;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
const BAD: &str = "Expected one Codex or Claude Code JSONL session with UTC timestamps";

#[derive(Default)]
struct Log {
    session: Option<String>,
    turn: Option<String>,
    failed: HashSet<String>,
    events: Vec<Event>,
}
struct Event {
    name: String,
    time: u64,
    inferred: bool,
    turn: Option<String>,
    id: Option<String>,
}

fn name(s: &str) -> Option<&str> {
    let s = s.trim();
    (!s.is_empty()
        && s.len() <= 120
        && s.bytes().enumerate().all(|(i, b)| {
            b.is_ascii_alphanumeric() || b == b'_' || (i > 0 && matches!(b, b'.' | b':' | b'-'))
        }))
    .then_some(s)
}
fn skill_path(s: &str) -> Option<&str> {
    let mut parts = s.rsplit(['/', '\\']);
    if parts.next()? != "SKILL.md" {
        return None;
    }
    name(parts.next()?)
}
fn timestamp(s: &str) -> Result<u64> {
    static UTC: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"^([0-9]{4})-([0-9]{2})-([0-9]{2})[Tt][0-9]{2}:[0-9]{2}:[0-5][0-9](?:\.[0-9]{1,9})?(?:[Zz]|\+00:00)$").unwrap()
    });
    let parts = UTC.captures(s).ok_or(BAD)?;
    let year = parts[1].parse::<u32>().map_err(|_| BAD)?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let max = match &parts[2] {
        "02" if leap => 29,
        "02" => 28,
        "04" | "06" | "09" | "11" => 30,
        _ => 31,
    };
    if parts[3].parse::<u32>().map_err(|_| BAD)? > max {
        return Err(BAD);
    }
    let ms = crate::observability::parse_rfc3339_utc_ms(s).ok_or(BAD)?;
    ms.try_into().map_err(|_| BAD)
}
impl Log {
    fn record(&mut self, skill: Option<&str>, time: u64, inferred: bool, id: Option<&str>) {
        if let Some(n) = skill.and_then(name) {
            self.events.push(Event {
                name: n.into(),
                time,
                inferred,
                turn: self.turn.clone(),
                id: id.map(String::from),
            });
        }
    }
    fn tool(&mut self, tool: &str, args: &Value, time: u64, id: Option<&str>) {
        match tool.to_ascii_lowercase().as_str() {
            "skill" | "activate_skill" | "get_skill" => self.record(
                args["skill"].as_str().or(args["name"].as_str()),
                time,
                false,
                id,
            ),
            "read" | "read_file" | "view_file" => self.record(
                args["file_path"]
                    .as_str()
                    .or(args["path"].as_str())
                    .and_then(skill_path),
                time,
                true,
                id,
            ),
            "bash" | "exec_command" | "shell_command" => {
                let Some(cmd) = args["cmd"].as_str().or(args["command"].as_str()) else {
                    return;
                };
                if cmd.contains(['\n', ';', '|', '&', '<', '>', '$', '`']) {
                    return;
                }
                let mut words = cmd.split_ascii_whitespace();
                if matches!(words.next(), Some("cat" | "head" | "tail" | "nl" | "bat")) {
                    self.record(
                        words.find_map(|w| skill_path(w.trim_matches(['\'', '"']))),
                        time,
                        true,
                        id,
                    );
                }
            }
            _ => {}
        }
    }
    fn row(&mut self, r: &Value, agent: &str) -> Result<()> {
        let p = &r["payload"];
        let kind = r["type"].as_str().ok_or(BAD)?;
        if (agent == "claude"
            && matches!(
                kind,
                "session_meta" | "turn_context" | "event_msg" | "response_item"
            ))
            || (agent == "codex" && matches!(kind, "assistant" | "user"))
            || [
                p["turn_id"].as_str(),
                r["uuid"].as_str(),
                p["call_id"].as_str(),
            ]
            .into_iter()
            .flatten()
            .any(|id| id.len() > 256)
        {
            return Err(BAD);
        }
        let session = if agent == "claude" {
            r["sessionId"].as_str()
        } else if kind == "session_meta" {
            p["id"].as_str()
        } else {
            r["session_id"].as_str()
        };
        if let Some(s) = session {
            if self.session.as_deref().is_some_and(|old| old != s) {
                return Err("Mixed sessions are not supported");
            }
            self.session = Some(s.into());
        }
        let Some(ts) = r
            .get("timestamp")
            .or(r.get("created_at"))
            .or(p.get("timestamp"))
        else {
            // Claude also writes untimed file-history metadata.
            return if matches!(kind, "assistant" | "user" | "response_item" | "event_msg") {
                Err(BAD)
            } else {
                Ok(())
            };
        };
        let time = timestamp(ts.as_str().ok_or(BAD)?)?;
        if agent == "claude" {
            let role = r["message"]["role"].as_str().unwrap_or(kind);
            let content = &r["message"]["content"];
            for b in content
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(std::slice::from_ref(content))
            {
                if b["type"] == "tool_result" && b["is_error"] == true {
                    if let Some(id) = b["tool_use_id"].as_str() {
                        self.failed.insert(id.into());
                    }
                } else if role == "assistant" && b["type"] == "tool_use" {
                    self.tool(
                        b["name"].as_str().unwrap_or(""),
                        &b["input"],
                        time,
                        b["id"].as_str(),
                    );
                } else if role == "user" {
                    let text = b.as_str().or(b["text"].as_str()).unwrap_or("").trim();
                    let text = if text.starts_with("<command-message>") {
                        text.split_once("</command-message>")
                            .map_or("", |x| x.1.trim())
                    } else {
                        text
                    };
                    if let Some((cmd, _)) = text
                        .strip_prefix("<command-name>")
                        .and_then(|s| s.split_once("</command-name>"))
                    {
                        self.record(
                            Some(cmd.trim().trim_start_matches('/')),
                            time,
                            false,
                            r["uuid"].as_str(),
                        );
                    }
                }
            }
            return Ok(());
        }
        let id = p["call_id"].as_str();
        let ty = p["type"].as_str().unwrap_or("");
        if kind == "turn_context" || ty == "task_started" || p["turn_id"].is_string() {
            self.turn = p["turn_id"].as_str().map(String::from);
        }
        match ty {
            "task_complete" | "turn_aborted" => self.turn = None,
            "function_call_output" => {
                if let (Some(id), Some(text)) = (id, p["output"].as_str()) {
                    let failed = text.lines().any(|line| {
                        ["Process exited with code ", "Exit code: ", "exit code: "]
                            .iter()
                            .any(|prefix| {
                                line.trim()
                                    .strip_prefix(prefix)
                                    .and_then(|s| s.split_whitespace().next()?.parse::<i32>().ok())
                                    .is_some_and(|n| n != 0)
                            })
                    });
                    if failed {
                        self.failed.insert(id.into());
                    }
                }
            }
            "skill_invocation" => self.record(
                p["skill_name"]
                    .as_str()
                    .or(p["skill"]["name"].as_str())
                    .or(p["name"].as_str()),
                time,
                false,
                p["id"].as_str(),
            ),
            "function_call" | "custom_tool_call" => {
                let args = p.get("arguments").unwrap_or(&p["input"]);
                let parsed = args.as_str().and_then(|s| serde_json::from_str(s).ok());
                self.tool(
                    p["name"].as_str().unwrap_or(""),
                    parsed.as_ref().unwrap_or(args),
                    time,
                    id,
                )
            }
            "message" if p["role"] == "user" => {
                for block in p["content"].as_array().into_iter().flatten() {
                    let n = block["text"]
                        .as_str()
                        .and_then(|s| s.trim().strip_prefix("<skill>"))
                        .and_then(|s| s.trim().strip_prefix("<name>"))
                        .and_then(|s| s.split_once("</name>"))
                        .map(|x| x.0);
                    self.record(n, time, false, None);
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn finish(self) -> Vec<(String, u64, bool)> {
        let mut seen = HashSet::new();
        let mut covered = HashSet::new();
        let mut reads = HashMap::new();
        let mut out = Vec::new();
        let mut days = HashSet::new();
        for e in self.events {
            if e.id.as_ref().is_some_and(|id| self.failed.contains(id)) {
                continue;
            }
            let day = e.time / 86_400_000;
            let key = (
                e.name.clone(),
                e.turn.clone(),
                if e.turn.is_some() { 0 } else { day },
            );
            if e.inferred {
                let last = reads.entry(key).or_insert(0);
                *last = (*last).max(e.time);
            } else if seen.insert((
                e.name.clone(),
                e.id.as_ref().map_or(Some(e.time), |_| None),
                e.id,
            )) {
                days.insert((e.name.clone(), day));
                covered.insert(key);
                out.push((e.name, e.time, false));
            }
        }
        for ((n, t, _), ms) in &reads {
            if t.is_some() {
                days.insert((n.clone(), ms / 86_400_000));
            }
        }
        for (key, &ms) in &reads {
            let day = ms / 86_400_000;
            if covered.contains(key) || covered.contains(&(key.0.clone(), None, day)) {
                continue;
            }
            if key.1.is_none() && days.contains(&(key.0.clone(), day)) {
                continue;
            }
            out.push((key.0.clone(), ms, true));
        }
        out
    }
}
pub(super) fn collect(raw: &[u8], agent: &str) -> Result<Vec<(String, u64, bool)>> {
    let mut log = Log::default();
    let lines = std::str::from_utf8(raw).map_err(|_| BAD)?.lines();
    for line in lines {
        let row: Value = serde_json::from_str(line).map_err(|_| BAD)?;
        if !row.is_object() {
            return Err(BAD);
        }
        log.row(&row, agent)?;
        if log.events.len() > 50000 {
            return Err(BAD);
        }
    }
    Ok(log.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn turn_priority_and_exit_codes() {
        let mut log = Log::default();
        for (turn, status) in [("a", 0), ("b", 0), ("c", 1)] {
            for p in [
                json!({"type":"task_started","turn_id":turn}),
                json!({"type":"function_call","call_id":turn,"name":"exec_command","arguments":"{\"cmd\":\"cat /tmp/alpha/SKILL.md\"}"}),
                json!({"type":"function_call_output","call_id":turn,"output":format!("Process exited with code {status}")}),
            ] {
                log.row(
                    &json!({"timestamp":"2026-01-01T00:00:00Z","type":"response_item","payload":p}),
                    "codex",
                )
                .unwrap();
            }
            if turn == "a" {
                log.record(Some("alpha"), 1, false, None);
            }
        }
        let events = log.finish();
        assert_eq!(events.len(), 2);
        assert_eq!(events.iter().filter(|e| e.2).count(), 1);
    }

    #[test]
    fn failed_reads_and_free_text_are_excluded() {
        let input=br#"{"type":"assistant","timestamp":"2026-01-01T00:00:00Z","message":{"content":[{"type":"tool_use","id":"a","name":"Read","input":{"file_path":"/tmp/private/SKILL.md"}}]}}
{"type":"user","timestamp":"2026-01-01T00:00:01Z","message":{"content":[{"type":"tool_result","tool_use_id":"a","is_error":true},{"type":"text","text":"$HOME /secret/SKILL.md"}]}}
{"type":"user","timestamp":"2026-01-01T00:00:02Z","message":{"content":"<command-name>/demo</command-name>"}}
"#;
        let events = collect(input, "claude").unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].0, "demo");
        assert!(collect(input, "codex").is_err());
    }
    #[test]
    fn reject_invalid_or_mixed_input() {
        assert!(timestamp("2025-02-29T01:02:03Z").is_err());
        assert!(timestamp("2024-02-29T01:02:03.123456+00:00").is_ok());
        assert!(collect(b"bad", "codex").is_err());
        assert!(
            collect(
                br#"{"type":"session_meta","payload":{"id":"one"}}
{"type":"session_meta","payload":{"id":"two"}}"#,
                "codex"
            )
            .is_err()
        );
    }
}
