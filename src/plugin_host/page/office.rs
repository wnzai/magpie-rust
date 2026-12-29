//! Native, read-only Agent Office projection. Only the pinned package's
//! public brand directory and icons are used. No session readers or hooks.
use super::{BAD, MAX, Result, read_bounded};
use crate::ledger::UsageEvent;
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

pub(super) const DIGEST: &str = "93284719a571652f654f2973490bd4aefec16a29c909e6f4f8af5c162dc9b63f";

fn rows(
    events: Vec<UsageEvent>,
    brands: &Value,
    now: u128,
    offset: i32,
) -> BTreeMap<String, [u128; 2]> {
    let day = |t: u128| (t as i128 + i128::from(offset) * 60_000).div_euclid(86_400_000);
    let mut result = BTreeMap::new();
    for ev in events {
        if ev.time_unix_ms > now || day(ev.time_unix_ms) != day(now) {
            continue;
        }
        let name = ev.agent.trim().to_ascii_lowercase();
        let key = match name.as_str() {
            "claude-code" | "claude code" => "claude",
            "codex-cli" => "codex",
            "gemini-cli" => "gemini",
            "open-code" => "opencode",
            "kimi-primary" | "kimi-secondary" => "kimi",
            "pi-desktop-app" => "pi-desktop",
            "reasonix-desktop" => "reasonix",
            other => other,
        };
        if !brands.get(key).is_some_and(|v| v["name"].is_string()) {
            continue;
        }
        let total = result.entry(key.to_owned()).or_insert([0u128; 2]);
        total[0] += u128::from(ev.input_tokens);
        total[1] += u128::from(ev.output_tokens);
    }
    result
}

fn number(n: u128) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',')
        }
        out.push(c);
    }
    out
}

pub(super) fn render(
    root: &Path,
    usage: Option<(Vec<UsageEvent>, i32)>,
    lang: Option<&str>,
) -> Result<String> {
    let directory =
        String::from_utf8(read_bounded(&root.join("agents.js"), MAX)?).map_err(|_| BAD)?;
    let (_, data) = directory
        .split_once("globalThis.AgentOfficeAgents = ")
        .ok_or(BAD)?;
    let brands: Value = serde_json::from_str(data).map_err(|_| BAD)?;
    let now = crate::share::now_unix_ms();
    let (events, offset) = usage.unwrap_or_default();
    let mut agents: Vec<_> = rows(events, &brands, now, offset).into_iter().collect();
    agents.sort_by_key(|(_, v)| std::cmp::Reverse(v[0] + v[1]));
    let input = agents.iter().map(|(_, v)| v[0]).sum::<u128>();
    let output = agents.iter().map(|(_, v)| v[1]).sum::<u128>();
    let total = input + output;
    let zh = lang == Some("zh");
    let (title, label, inc, out, empty, note) = if zh {
        (
            "今日用量",
            "客户端",
            "输入",
            "输出",
            "今日暂无已识别客户端的调用",
            "仅统计 Agent Office 已识别客户端的输入和输出 Token，不含缓存。离线快照不会自动更新。",
        )
    } else {
        (
            "Today’s usage",
            "Client",
            "Input",
            "Output",
            "No recognized clients today",
            "Input and output tokens for recognized Agent Office clients only. Excludes cache tokens. This offline snapshot does not update.",
        )
    };
    let date =
        crate::share::format_utc_iso8601(now.saturating_add_signed(i128::from(offset) * 60000));
    let sign = if offset < 0 { '-' } else { '+' };
    let mins = offset.unsigned_abs();
    let mut html = format!(
        r#"<!doctype html><html lang="{}"><meta charset="utf-8"><style>{}</style>
<main><header><strong>Agent Office</strong><span>{} · UTC{sign}{:02}:{:02}</span></header>
<h1>{title}</h1><div class="total">{} <small>Tokens</small></div>
<p><i></i>{inc} {}　<i class="out"></i>{out} {}</p>
<table><thead><tr><th>{label}</th><th>{inc}</th><th>{out}</th><th>Tokens</th></tr></thead><tbody>"#,
        lang.unwrap_or("en"),
        include_str!("office.css"),
        &date[..10],
        mins / 60,
        mins % 60,
        number(total),
        number(input),
        number(output)
    );
    if agents.is_empty() {
        html.push_str(&format!(r#"<tr><td colspan="4">{empty}</td></tr>"#));
    }
    for (id, [a, b]) in agents {
        let name = brands[&id]["name"].as_str().ok_or(BAD)?;
        let icon = brands[&id]["icon"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(|s| format!(r#"<img alt="" src="icons/{s}">"#))
            .unwrap_or_default();
        let scale = total.max(1) as f64;
        html.push_str(&format!(r#"<tr><th scope="row">{icon}{name}</th><td>{}</td><td>{}</td><td><b>{}</b></td></tr>
<tr aria-hidden="true"><td colspan="4"><div class="bar"><i style="width:{:.3}%"></i><i class="out" style="width:{:.3}%"></i></div></td></tr>"#,
        number(a),number(b),number(a+b),100.*a as f64/scale,100.*b as f64/scale));
    }
    html.push_str(&format!(
        "</tbody></table><footer>{note}</footer></main></html>"
    ));
    Ok(html)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn event(agent: &str, time: u128) -> UsageEvent {
        serde_json::from_value(json!({
            "time_unix_ms":time, "provider":"private", "agent":agent,"model":"private",
            "route":"/v1/messages","status":200,"failed":false,"failover":false,
            "input_bytes":1,"output_bytes":1,"input_tokens":12,"output_tokens":4,
            "estimated_input_tokens":0,"estimated_output_tokens":0,"cache_read_tokens":900
        }))
        .unwrap()
    }

    #[test]
    fn aggregate_only_known_clients_across_local_midnight() {
        for offset in [-720, 0, 480, 840] {
            let midnight = (86_400_000_i128 - i128::from(offset) * 60_000) as u128;
            let events = vec![
                event("codex", midnight - 1),
                event("codex", midnight),
                event("codex-cli", midnight + 1),
                event("private", midnight),
                event("codex", midnight + 2),
            ];
            let known = json!({"codex":{"name":"Codex"}});
            assert_eq!(
                rows(events, &known, midnight + 1, offset),
                BTreeMap::from([("codex".into(), [24, 8])])
            );
        }
    }

    #[test]
    fn render_totals_without_javascript_or_identifiers() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("agents.js"),
            r#"globalThis.AgentOfficeAgents = {"codex":{"name":"Codex"}}"#,
        )
        .unwrap();
        let mut e = event("codex", crate::share::now_unix_ms());
        e.input_tokens = u64::MAX;
        let html = render(tmp.path(), Some((vec![e.clone(), e], 0)), Some("en")).unwrap();
        let doc = super::super::frame(&html, tmp.path(), "").unwrap();
        assert!(doc.contains("36,893,488,147,419,103,238"));
        assert!(doc.contains("script-src 'none'"));
        for s in [
            "private",
            "allow-scripts",
            "/v1/messages",
            "agents.js",
            "text/javascript",
        ] {
            assert!(!doc.contains(s));
        }
    }
}
