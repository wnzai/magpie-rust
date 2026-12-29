//! Aemeath 0.1.0 provider and startup model.
use super::{catalog_rows as rows, json_keys};
use serde_json::{Value, json};
use std::net::SocketAddr;

pub(super) const KEYS: &[json_keys::Path] = &[
    &["models", "default"],
    &["models", "providers", "Magpie", "baseUrl"],
    &["models", "providers", "Magpie", "apiKey"],
    &["models", "providers", "Magpie", "driver"],
    &["models", "providers", "Magpie", "userAgent"],
    &["models", "providers", "Magpie", "models"],
];

fn entry(row: &Value) -> Option<Value> {
    let id = rows::id(row)?;
    let mut item = json!({"id":id});
    if let Some(name) = rows::name(row).filter(|s| *s != id && !s.trim().is_empty()) {
        item["name"] = json!(name);
    }
    if let Some(n) = rows::context(row) {
        item["contextWindow"] = json!(n);
    }
    if let Some(n) = rows::output(row) {
        item["max_tokens"] = json!(n);
    }
    if rows::images(row) {
        item["input"] = json!(["text", "image"]);
    }
    let efforts = rows::efforts(row);
    if let Some(level) = [
        "medium", "high", "low", "max", "xhigh", "minimal", "off", "none",
    ]
    .into_iter()
    .find(|level| efforts.iter().any(|s| s.eq_ignore_ascii_case(level)))
    {
        item["reasoning_effort"] = json!(level);
    }
    Some(item)
}

pub(super) fn edit(
    input: &str,
    addr: SocketAddr,
    model: &str,
    rows: &[Value],
) -> Result<(String, Value), String> {
    if rows::find(rows, model).is_none() {
        return Err("Choose a listed Aemeath model".into());
    }
    let base = format!("http://{addr}/agent/aemeath/v1");
    let models = rows.iter().filter_map(entry).collect::<Vec<_>>();
    let report = json!({"agent":"aemeath","model":model,"models":models.len(),"baseUrl":base,"restart":"Restart Aemeath to load the new model"});
    let values = [
        json!(format!("Magpie/{model}")),
        json!(base),
        json!("magpie-aemeath"),
        json!("openai"),
        json!("aemeath"),
        json!(models),
    ];
    Ok((json_keys::edit(input, KEYS, &values)?, report))
}
pub(super) fn stale(text: &str, rows: &[Value]) -> Result<bool, String> {
    let doc: Value = serde_json::from_str(text).map_err(|_| super::IO)?;
    let model = doc["models"]["default"]
        .as_str()
        .and_then(|s| s.strip_prefix("Magpie/"))
        .ok_or(super::IO)?;
    Ok(rows::find(rows, model).is_none()
        || json!(rows.iter().filter_map(entry).collect::<Vec<_>>())
            != doc["models"]["providers"]["Magpie"]["models"]
        || matches!(crate::background::detect_active_gateway_listen(),crate::background::ActiveGatewayListen::Single(a) if a.ip().is_loopback() && doc["models"]["providers"]["Magpie"]["baseUrl"]!=format!("http://{a}/agent/aemeath/v1")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_caps_and_effort_priority() {
        let bare = json!({"id":"p/a","name":"p/a","reasoning_levels":["ultra"],"context_window":0});
        assert_eq!(entry(&bare), Some(json!({"id":"p/a"})));
        let full = json!({"id":"p/b/c","name":"B","context_window":10000,
            "max_output_tokens":2000,"modalities":{"input":["text","image"]},
            "reasoning_levels":["low","HIGH","Medium"]});
        assert_eq!(
            entry(&full),
            Some(json!({"id":"p/b/c","name":"B","contextWindow":10000,
            "max_tokens":2000,"input":["text","image"],"reasoning_effort":"medium"}))
        );
    }
}
