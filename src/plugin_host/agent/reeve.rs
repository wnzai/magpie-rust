//! Static contract of @magpie-community/agent-reeve 0.1.0.
use super::{catalog_rows as rows, json_keys, lorca};
use serde_json::{Value, json};
use std::{collections::BTreeMap, net::SocketAddr};

const INVALID: &str = "Expected plain Reeve JSON with unique keys and an object of models";
fn config(text: &str) -> Result<Value, &'static str> {
    if text.is_empty() {
        return Ok(json!({}));
    }
    let doc: Value = serde_json::from_str(text).map_err(|_| INVALID)?;
    if !doc.is_object()
        || lorca::has_duplicate_keys(text)
        || ["models", "gateway"]
            .iter()
            .any(|k| doc.get(k).is_some_and(|v| !v.is_object()))
    {
        return Err(INVALID);
    }
    Ok(doc)
}

// The Rust price table stores dollars per million and lacks cache quotes.
pub(super) fn prices(reg: &crate::registry::Registry, catalog: &mut [Value]) {
    for row in catalog {
        if let Some((provider, model)) = rows::id(row).and_then(|id| id.split_once('/'))
            && reg.providers.contains_key(provider)
            && let Some(price) =
                crate::pricing::resolve_price(&reg.pricing_overrides, provider, Some(model))
        {
            row["pricing"] =
                json!({"prompt":price.input_per_m/1e6,"completion":price.output_per_m/1e6});
        }
    }
}

pub(super) fn stale(clean: &str, text: &str, catalog: &[Value]) -> Result<bool, &'static str> {
    let doc = config(text)?;
    let model = doc["defaultModel"].as_str().ok_or(INVALID)?;
    let prior = doc["gateway"]["baseUrl"]
        .as_str()
        .and_then(|s| s.strip_prefix("http://"))
        .and_then(|s| s.strip_suffix("/agent/reeve/v1"))
        .and_then(|s| s.parse::<SocketAddr>().ok())
        .ok_or(INVALID)?;
    let addr = match crate::background::detect_active_gateway_listen() {
        crate::background::ActiveGatewayListen::Single(a) if a.ip().is_loopback() => a,
        _ => prior,
    };
    let Ok((next, _)) = edit(clean, addr, model, catalog) else {
        return Ok(true);
    };
    Ok(config(&next)? != doc)
}

fn entry(row: &Value, id: &str) -> Value {
    let context = row["context"]
        .as_u64()
        .or_else(|| rows::context(row))
        .filter(|n| (2048..=4_000_000).contains(n))
        .unwrap_or(256000);
    let output = row["output"]
        .as_u64()
        .or_else(|| rows::output(row))
        .filter(|n| (1..=1_000_000).contains(n))
        .unwrap_or(128000);
    let name = rows::name(row)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(id);
    let mut value = json!({
        "id": id,
        "name": name,
        "provider": "openai-compatible",
        "contextWindow": context,
        "maxOutputTokens": if output >= context { context / 2 } else { output }
    });
    for (key, field) in [
        ("prompt", "inputPrice"),
        ("completion", "outputPrice"),
        ("input_cache_read", "cacheReadPrice"),
        ("input_cache_write", "cacheWritePrice"),
    ] {
        let price = &row["pricing"][key];
        if let Some(n) = price
            .as_f64()
            .or_else(|| price.as_str()?.trim().parse().ok())
            .filter(|n| *n >= 0.0)
        {
            let rounded = (n * 1e6 * 1e6).round() / 1e6;
            if rounded.is_finite() {
                value[field] = json!(rounded);
            }
        }
    }
    value
}

// Use the same order when undoing individual JSON insertions. The backup
// template contains only original entries plus the catalog for this binding.
fn paths<'a>(ids: impl Iterator<Item = &'a str>) -> Vec<Vec<&'a str>> {
    let mut keys = vec![
        vec!["gateway", "baseUrl"],
        vec!["gateway", "apiKey"],
        vec!["defaultModel"],
    ];
    keys.extend(ids.map(|id| vec!["models", id]));
    keys
}
pub(super) fn edit(
    input: &str,
    addr: SocketAddr,
    model: &str,
    rows: &[Value],
) -> Result<(String, Value), String> {
    let doc = config(input)?;
    let mut models = BTreeMap::new();
    for row in rows {
        let Some(id) = rows::id(row).map(str::trim) else {
            continue;
        };
        if matches!(id, "" | "__proto__" | "prototype" | "constructor") {
            continue;
        }
        models.insert(id, entry(row, id));
    }
    if !models.contains_key(model) {
        return Err("Select a listed Reeve gateway model".into());
    }
    if let Some(local) = doc["models"].as_object() {
        for (key, v) in local {
            if models.contains_key(key.trim())
                || v["id"]
                    .as_str()
                    .is_some_and(|id| models.contains_key(id.trim()))
            {
                return Err("A Reeve model already uses a gateway model ID".into());
            }
        }
    }
    let base = format!("http://{addr}/agent/reeve/v1");
    let keys = paths(models.keys().copied());
    let refs: Vec<_> = keys.iter().map(Vec::as_slice).collect();
    let count = models.len();
    let mut values = vec![json!(base), json!("magpie-reeve"), json!(model)];
    values.extend(models.into_values());
    let applied = json_keys::edit(input, &refs, &values)?;
    config(&applied)?;
    Ok((
        applied,
        json!({"agent":"reeve","model":model,"models":count,"base_url":base,"notice":"Reeve reads the updated configuration on the next turn"}),
    ))
}
// During an interrupted catalog shrink, both snapshots may match the
// remaining paths. A removed model still present identifies the old revision.
pub(super) fn matches_prior(text: &str, prior: &str, applied: &str) -> Result<bool, &'static str> {
    let old = config(prior)?;
    let new = config(applied)?;
    let now = config(text)?;
    Ok(old["models"]
        .as_object()
        .ok_or(INVALID)?
        .keys()
        .any(|k| new["models"].get(k).is_none() && now["models"].get(k).is_some()))
}

pub(super) fn restore(
    original: &str,
    applied: &str,
    current: &str,
) -> Result<String, &'static str> {
    let before = config(original)?;
    let after = config(applied)?;
    config(current)?;
    let models = after["models"].as_object().ok_or(INVALID)?;
    let mut ids: Vec<_> = models
        .keys()
        .filter(|id| before["models"].get(id).is_none())
        .map(String::as_str)
        .collect();
    ids.sort_unstable();
    let keys = paths(ids.into_iter());
    let refs: Vec<_> = keys.iter().map(Vec::as_slice).collect();
    json_keys::restore(
        original,
        applied,
        &super::ordered::align(applied, current, &refs),
        &refs,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn limits_and_prices() {
        let v = entry(
            &json!({"context":4097,"output":4097,"pricing":{"prompt":"0.0000003","completion":-1,"input_cache_read":0,"input_cache_write":"unknown"}}),
            "x",
        );
        assert_eq!(v["maxOutputTokens"], 2048);
        assert_eq!(v["inputPrice"], 0.3);
        assert_eq!(v["cacheReadPrice"], 0.0);
        assert!(v.get("cacheWritePrice").is_none() && v.get("outputPrice").is_none());
    }
    #[test]
    fn shrinking_catalog_recovers_either_revision() {
        let addr = "127.0.0.1:1234".parse().unwrap();
        let catalog = [json!({"id":"p/a"}), json!({"id":"p/b"})];
        let original = r#"{"models":{"own":{"source":"reeve"}},"gateway":{"extra":5}}"#;
        let (prior, _) = edit(original, addr, "p/a", &catalog).unwrap();
        let (next, _) = edit(original, addr, "p/a", &catalog[..1]).unwrap();
        assert!(matches_prior(&prior, &prior, &next).unwrap());
        assert!(!matches_prior(&next, &prior, &next).unwrap());
        for text in [&prior, &next] {
            assert_eq!(restore(original, text, text).unwrap(), original);
        }
    }

    #[test]
    fn reformatted_model_objects_do_not_block_restore() {
        let addr = "127.0.0.1:1234".parse().unwrap();
        let catalog = [json!({"id":"p/a"})];
        let original = r#"{"models":{"own":{"source":"reeve"}},"defaultModel":"own"}"#;
        let (applied, _) = edit(original, addr, "p/a", &catalog).unwrap();
        let mut doc = config(&applied).unwrap();
        doc["extra"] = json!(9007199254740993u64);
        let text = serde_json::to_string_pretty(&doc).unwrap();
        let restored = restore(original, &applied, &text).unwrap();
        let mut expected = config(original).unwrap();
        expected["extra"] = json!(9007199254740993u64);
        assert_eq!(config(&restored).unwrap(), expected);
        doc["models"]["p/a"]["name"] = json!("changed");
        assert!(restore(original, &applied, &doc.to_string()).is_err());
    }

    #[test]
    fn collisions_and_drift() {
        let addr = "127.0.0.1:1234".parse().unwrap();
        let catalog = [json!({"id":"p/m.1"}), json!({"id":"other/b"})];
        for text in [
            r#"{"models":{"own":{"id":"p/m.1","source":"reeve"}}}"#,
            r#"{"models":{},"models":{}}"#,
            r#"{"models":[]}"#,
        ] {
            assert!(edit(text, addr, "other/b", &catalog).is_err());
        }
        let (after, _) = edit("", addr, "p/m.1", &catalog).unwrap();
        assert_eq!(restore("", &after, &after).unwrap(), "");
        assert!(restore("", &after, &after.replace("openai-compatible", "changed")).is_err());
    }
}
