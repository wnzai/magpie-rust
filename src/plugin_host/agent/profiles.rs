//! FreeHand mirrors active connection settings on save. Best Agent reads
//! one provider file. Neither adapter edits an authentication store.
use super::{Adapter, IO, catalog_rows, json_keys, ordered};
use serde_json::{Value, json};
use std::net::SocketAddr;

const BEST: &[json_keys::Path] = &[
    &["model"],
    &["kind"],
    &["providerId"],
    &["baseURL"],
    &["apiKey"],
    &["compatibilityMode"],
    &["credentialRef"],
    &["keychainRef"],
    &["transportProfile"],
    &["accountId"],
    &["reasoningEffort"],
    &["maxPromptTokens"],
    &["contextWindowTokens"],
    &["maxOutputTokens"],
];
const FREE: &[json_keys::Path] = &[
    &["model"],
    &["gateway", "api_base"],
    &["gateway", "api_key_env"],
    &["active_connection"],
    &["connections", "magpie"],
];
const WINDOW: &[&str] = &["context_window"];

fn config(text: &str) -> Result<Value, &'static str> {
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    if super::lorca::has_duplicate_keys(text) {
        return Err("Duplicate configuration keys");
    }
    serde_json::from_str::<Value>(text)
        .ok()
        .filter(Value::is_object)
        .ok_or("Expected a plain JSON object")
}

pub(super) fn edit(
    kind: Adapter,
    input: &str,
    addr: SocketAddr,
    model: &str,
    rows: &[Value],
) -> Result<(String, Value), String> {
    let doc = config(input)?;
    let row = catalog_rows::find(rows, model)
        .ok_or("Model unavailable for this client; check magpie-rust models")?;
    let base = format!("http://{addr}/agent/{}/v1", kind.package().id);
    let context = catalog_rows::context(row);
    let (out, restart) = if matches!(kind, Adapter::BestAgent) {
        if doc["providerId"]
            .as_str()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("magpie"))
            || doc["apiKey"]
                .as_str()
                .is_some_and(|s| s.starts_with("magpie-"))
        {
            return Err("Best Agent already has a Magpie connection".into());
        }
        let output = catalog_rows::output(row).and_then(|n| u32::try_from(n).ok());
        let mut values = vec![
            json!(model),
            json!("openai"),
            json!("magpie"),
            json!(base),
            json!("magpie-best-agent"),
            json!("compatible"),
        ];
        values.resize(12, Value::Null);
        values.extend([json!(context), json!(output)]);
        (
            json_keys::edit(input, BEST, &values)?,
            "Restart Best Agent to load provider.json",
        )
    } else {
        if doc["connections"].get("magpie").is_some()
            || doc["active_connection"] == "magpie"
            || doc["gateway"]["api_key_env"] == "MAGPIE_GATEWAY_KEY"
        {
            return Err("FreeHand already has a Magpie connection".into());
        }
        let mut cfg =
            json!({"model":model,"gateway":{"api_base":base,"api_key_env":"MAGPIE_GATEWAY_KEY"}});
        let mut keys = FREE.to_vec();
        if let Some(n) = context {
            cfg["context_window"] = json!(n);
        }
        let mut values = vec![
            json!(model),
            json!(base),
            json!("MAGPIE_GATEWAY_KEY"),
            json!("magpie"),
            json!({"name":"magpie","config":cfg}),
        ];
        if let Some(n) = context {
            keys.push(WINDOW);
            values.push(json!(n));
        }
        (
            json_keys::edit(input, &keys, &values)?,
            "Start a new session. For Claude models run MAGPIE_GATEWAY_KEY=magpie-freehand freehand in a POSIX shell.",
        )
    };
    config(&out)?;
    Ok((out, json!({"model":model,"baseUrl":base,"restart":restart})))
}

// Accept the exact projection written by FreeHand's session.sync_connection.
// Never discard a profile-only field or a value that differs from the root.
fn synced(current: &Value, expected: &Value) -> bool {
    let profile = &current["connections"]["magpie"];
    let mut projected = serde_json::Map::new();
    for field in [
        "provider",
        "gateway",
        "reasoning_effort",
        "model",
        "api_base",
        "auth",
        "api_key_env",
        "request_extra",
        "context_window",
        "max_output_tokens",
        "image_max_bytes",
        "model_options",
        "service_tier",
    ] {
        if let Some(v) = current.get(field) {
            projected.insert(field.to_owned(), v.clone());
        }
    }
    profile != expected && profile == &json!({"name":"magpie","config":projected})
}

pub(super) fn restore(
    kind: Adapter,
    original: &str,
    applied: &str,
    current: &str,
) -> Result<String, &'static str> {
    let live = config(current)?;
    let app = config(applied)?;
    let mut text = current.to_owned();
    let paths = if matches!(kind, Adapter::BestAgent) {
        let missing: Vec<_> = BEST
            .iter()
            .copied()
            .filter(|p| app.get(p[0]) == Some(&Value::Null) && live.get(p[0]).is_none())
            .collect();
        if !missing.is_empty() {
            text = json_keys::edit(current, &missing, &vec![Value::Null; missing.len()])?;
        }
        BEST.to_vec()
    } else {
        let expected = &app["connections"]["magpie"];
        if synced(&live, expected) {
            text =
                crate::mcp_client::jsonc::set_path(current, &["connections", "magpie"], expected)
                    .map_err(|_| IO)?;
        }
        let mut keys = FREE.to_vec();
        if expected["config"].get("context_window").is_some() {
            keys.push(WINDOW);
        }
        keys
    };
    json_keys::restore(
        original,
        applied,
        &ordered::align(applied, &text, &paths),
        &paths,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn connect(kind: Adapter, original: &str, row: Value) -> String {
        edit(
            kind,
            original,
            "127.0.0.1:8787".parse().unwrap(),
            "demo/m",
            &[row],
        )
        .unwrap()
        .0
    }
    #[test]
    fn freehand_sync_preserves_the_users_previous_connection() {
        let old = r#"{"active_connection":"mine","context_window":5000,"gateway":{"extra":9},"connections":{"mine":{"name":"local"}}}"#;
        let kind = Adapter::Freehand;
        let applied = connect(kind, old, json!({"id":"demo/m"}));
        let mut live = config(&applied).unwrap();
        assert_eq!(live["context_window"], 5000);
        assert!(
            live["connections"]["magpie"]["config"]
                .get("context_window")
                .is_none()
        );
        let gateway = live["gateway"].clone();
        let profile = &mut live["connections"]["magpie"]["config"];
        profile["gateway"] = gateway;
        profile["context_window"] = json!(5000);
        let after = restore(kind, old, &applied, &live.to_string()).unwrap();
        assert_eq!(config(&after).unwrap(), config(old).unwrap());
        live["connections"]["magpie"]["config"]["custom"] = json!(true);
        assert!(restore(kind, old, &applied, &live.to_string()).is_err());
    }
    #[test]
    fn best_agent_u32_limits_and_cleared_fields() {
        let old = r#"{"model":"prior","credentialRef":"work","maxPromptTokens":8192}"#;
        let kind = Adapter::BestAgent;
        let applied = connect(
            kind,
            old,
            json!({"id":"demo/m","max_output_tokens":4294967296u64}),
        );
        let mut current = config(&applied).unwrap();
        assert_eq!(current["model"], "demo/m");
        assert_eq!(current.get("maxOutputTokens"), Some(&Value::Null));
        current.as_object_mut().unwrap().retain(|_, v| !v.is_null());
        let after = restore(kind, old, &applied, &current.to_string()).unwrap();
        assert_eq!(config(&after).unwrap(), config(old).unwrap());
        current["credentialRef"] = json!("other");
        assert!(restore(kind, old, &applied, &current.to_string()).is_err());
    }
}
