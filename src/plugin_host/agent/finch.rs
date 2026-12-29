//! Finch 0.1.3 external integration.
use super::{catalog_rows as rows, json_keys};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    net::SocketAddr,
};

pub(super) const KEYS: &[json_keys::Path] = &[
    &["schemaVersion"],
    &["id"],
    &["name"],
    &["protocol"],
    &["baseUrl"],
    &["apiKey"],
    &["defaultModel"],
    &["models"],
];

fn label(row: &Value, id: &str) -> (String, String) {
    let (owner, slug) = id.split_once('/').unwrap_or((id, id));
    let fallback = || {
        static VERSION: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(r"\b([0-9]{1,2})-([0-9]{1,2})(-|$)").unwrap()
        });
        VERSION
            .replace_all(slug, "$1.$2$3")
            .split(|c: char| c.is_whitespace() || "-_/".contains(c))
            .filter(|w| !w.is_empty())
            .map(|w| match w.to_ascii_lowercase().as_str() {
                "gpt" | "glm" | "oss" | "ai" => w.to_ascii_uppercase(),
                "openai" => "OpenAI".into(),
                "deepseek" => "DeepSeek".into(),
                _ => {
                    let mut chars = w.chars();
                    format!("{}{}", chars.next().unwrap().to_uppercase(), chars.as_str())
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    };
    let name = rows::name(row).unwrap_or("").trim();
    let (base, suffix) = name
        .rsplit_once(['·', '•', '‧', '∙', '⋅', '・', '･'])
        .unwrap_or((name, ""));
    let provider = if suffix.trim().is_empty() {
        row["owned_by"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(owner)
    } else {
        suffix.trim()
    };
    (
        if base.trim().is_empty() {
            fallback()
        } else {
            base.trim().into()
        },
        provider.into(),
    )
}

fn counts<'a>(names: impl Iterator<Item = &'a str>) -> HashMap<&'a str, usize> {
    let mut counts = HashMap::new();
    for name in names {
        *counts.entry(name).or_default() += 1;
    }
    counts
}

fn models(rows: &[Value], model: &str) -> Result<Value, String> {
    let mut ids = HashSet::new();
    let mut items = vec![];
    let mut labels = vec![];
    for row in rows {
        let Some(context) = rows::context(row) else {
            continue;
        };
        let id = rows::id(row).ok_or("Missing Finch model ID")?;
        if id.is_empty() || id.trim() != id || !ids.insert(id) {
            return Err("Invalid or duplicate Finch model ID".into());
        }
        labels.push(label(row, id));
        let efforts = rows::efforts(row)
            .into_iter()
            .map(|e| match e.trim().to_lowercase().as_str() {
                "light" => "low".into(),
                "extra_high" => "xhigh".into(),
                s => s.to_owned(),
            })
            .collect::<HashSet<_>>();
        let levels = ["low", "medium", "high", "xhigh", "max"]
            .into_iter()
            .filter(|e| efforts.contains(*e))
            .collect::<Vec<_>>();
        let mut item = json!({"requestModel":id,"enabled":true,"supportsVision":rows::images(row),"contextLength":context,"supportsThinking":efforts.iter().any(|e|e!="none")});
        if !levels.is_empty() {
            let off = efforts.contains("none");
            item["supportsThinkingModeSwitch"] = json!(off);
            item["thinkingModes"] = if off {
                json!(["on", "off"])
            } else {
                json!(["on"])
            };
            item["reasoningLevels"] = json!(levels);
            item["defaultReasoningEffort"] = json!(
                ["medium", "high", "low", "xhigh", "max"]
                    .into_iter()
                    .find(|e| levels.contains(e))
            );
        }
        items.push(item);
    }
    if !ids.contains(model) {
        return Err("Choose a listed Finch model with a known positive context window".into());
    }
    let bases = counts(labels.iter().map(|p| p.0.as_str()));
    let names = labels
        .iter()
        .map(|(base, owner)| {
            if bases[base.as_str()] > 1 {
                format!("{base} ({owner})")
            } else {
                base.clone()
            }
        })
        .collect::<Vec<_>>();
    let reserved = counts(names.iter().map(String::as_str));
    let mut used = HashSet::new();
    for (item, name) in items.iter_mut().zip(&names) {
        let mut display = name.clone();
        if reserved[name.as_str()] > 1 {
            let qualified = format!("{name} [{}]", item["requestModel"].as_str().unwrap());
            display = qualified.clone();
            let mut i = 2;
            while reserved.contains_key(display.as_str()) || used.contains(&display) {
                display = format!("{qualified} ({i})");
                i += 1;
            }
        }
        used.insert(display.clone());
        item["name"] = json!(display);
    }
    Ok(json!(items))
}
pub(super) fn edit(
    input: &str,
    addr: SocketAddr,
    model: &str,
    rows: &[Value],
) -> Result<(String, Value), String> {
    let base = format!("http://{addr}/agent/finch/v1");
    let list = models(rows, model)?;
    let report = json!({"agent":"finch","model":model,"models":list.as_array().unwrap().len(),"baseUrl":base,"notice":"Finch syncs automatically"});
    let values = [
        json!(1),
        json!("magpie"),
        json!("magpie"),
        json!("openai-completions"),
        json!(base),
        json!("magpie-finch"),
        json!(model),
        list,
    ];
    Ok((json_keys::edit(input, KEYS, &values)?, report))
}
pub(super) fn stale(text: &str, rows: &[Value]) -> Result<bool, String> {
    let doc: Value = serde_json::from_str(text).map_err(|_| super::IO)?;
    let model = doc["defaultModel"].as_str().ok_or(super::IO)?;
    Ok(models(rows, model).ok().as_ref() != Some(&doc["models"])
        || matches!(crate::background::detect_active_gateway_listen(),crate::background::ActiveGatewayListen::Single(a) if a.ip().is_loopback() && doc["baseUrl"]!=format!("http://{a}/agent/finch/v1")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eligibility_names_and_effort_aliases() {
        let rows = [
            json!({"id":"p/a","name":"Same · P","context_window":8000,
                "reasoning_levels":["none","light","HIGH","extra_high"]}),
            json!({"id":"p/b","name":"Same · P","context_window":16000}),
            json!({"id":"p/c","name":"Same (P) [p/a]","context_window":2000}),
            json!({"id":"p/unknown"}),
        ];
        let list = models(&rows, "p/a").unwrap();
        assert_eq!(list.as_array().unwrap().len(), 3);
        assert_eq!(list[0]["name"], "Same (P) [p/a] (2)");
        assert_eq!(list[0]["reasoningLevels"], json!(["low", "high", "xhigh"]));
        assert_eq!(list[0]["thinkingModes"], json!(["on", "off"]));
        assert_eq!(list[0]["defaultReasoningEffort"], "high");
        assert!(models(&rows, "p/unknown").is_err());
        assert!(models(&[rows[0].clone(), rows[0].clone()], "p/a").is_err());
    }
}
