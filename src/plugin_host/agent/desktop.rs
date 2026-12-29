//! ChatCut and OpenFish use the selected model directly, without a prefix.
use super::{Adapter, IO, Recovery, catalog_rows, json_keys, ordered};
use serde_json::{Value, json};
use std::net::SocketAddr;

const CHAT: &[json_keys::Path] = &[
    &["version"],
    &["baseUrl"],
    &["apiKey"],
    &["contextWindow"],
    &["model"],
];
const FISH: &[json_keys::Path] = &[
    &["provider", "id"],
    &["provider", "baseUrl"],
    &["provider", "apiKey"],
    &["provider", "activeProfile"],
    &["provider", "utilityProfile"],
    &["provider", "headers"],
    &["provider", "model"],
    &["provider", "utilityModel"],
];

fn slot(addr: SocketAddr) -> String {
    if addr.port() == 80 {
        format!(
            "custom@{}",
            match addr.ip() {
                std::net::IpAddr::V4(ip) => ip.to_string(),
                std::net::IpAddr::V6(ip) => format!("[{ip}]"),
            }
        )
    } else {
        format!("custom@{addr}")
    }
}

pub(super) fn edit(
    kind: Adapter,
    input: &str,
    addr: SocketAddr,
    model: &str,
    rows: &[Value],
) -> Result<(String, Value), String> {
    let row = catalog_rows::find(rows, model)
        .ok_or("Model unavailable for this client; check magpie-rust models")?;
    let id = kind.package().id;
    let base = format!("http://{addr}/agent/{id}/v1");
    let key = format!("magpie-{id}");
    let mut report = json!({"model":model,"baseUrl":base,"apiKey":key});
    let updated = if matches!(kind, Adapter::ChatCut) {
        let context = json!(catalog_rows::context(row));
        report["contextWindow"] = context.clone();
        report["restart"] =
            json!("ChatCut Desktop 0.9.17+: choose Magpie in the Agent menu for a new session.");
        json_keys::edit(
            input,
            CHAT,
            &[json!(1), json!(base), json!(key), context, json!(model)],
        )?
    } else {
        let host = slot(addr);
        let mut paths = FISH.to_vec();
        let key_path = ["provider", "keys", &host];
        paths.push(&key_path);
        let mut values = vec![
            json!("custom"),
            json!(base),
            json!(key),
            Value::Null,
            Value::Null,
            Value::Null,
            json!(model),
            json!(model),
            json!(key),
        ];
        if row["modalities"]["input"].is_array() {
            paths.push(&["provider", "vision"]);
            values.push(json!(catalog_rows::images(row)));
        }
        report["restart"] = json!("Restart OpenFish. Per-pet providers take precedence.");
        json_keys::edit(input, &paths, &values)?
    };
    kind.check_format(&updated)?;
    Ok((updated, report))
}

pub(super) fn restore(
    kind: Adapter,
    original: &str,
    applied: &str,
    current: &str,
) -> Result<String, &'static str> {
    kind.check_format(current)?;
    let mut paths = CHAT.to_vec();
    let host;
    let key_path;
    if matches!(kind, Adapter::OpenFish) {
        let doc: Value = serde_json::from_str(applied).map_err(|_| super::IO)?;
        let provider = &doc["provider"];
        let addr = provider["baseUrl"]
            .as_str()
            .and_then(|s| s.strip_prefix("http://"))
            .and_then(|s| s.strip_suffix("/agent/openfish/v1"))
            .and_then(|s| s.parse().ok())
            .ok_or(super::IO)?;
        host = slot(addr);
        paths = FISH.to_vec();
        key_path = ["provider", "keys", &host];
        paths.push(&key_path);
        if provider.get("vision").is_some() {
            paths.push(&["provider", "vision"]);
        }
    }
    json_keys::restore(
        original,
        applied,
        &ordered::align(applied, current, &paths),
        &paths,
    )
}

pub(super) fn status(
    kind: Adapter,
    text: &str,
    r: &Recovery,
    rows: &[Value],
    report: &mut Value,
) -> Result<(), String> {
    let doc: Value = serde_json::from_str(text).map_err(|_| IO)?;
    let cfg = if matches!(kind, Adapter::ChatCut) {
        &doc
    } else {
        &doc["provider"]
    };
    let model = cfg["model"].as_str().ok_or(IO)?;
    let prior: SocketAddr = cfg["baseUrl"]
        .as_str()
        .and_then(|s| s.strip_prefix("http://"))
        .and_then(|s| s.split_once('/'))
        .and_then(|(a, _)| a.parse().ok())
        .ok_or(IO)?;
    let addr = match crate::background::detect_active_gateway_listen() {
        crate::background::ActiveGatewayListen::Single(a) if a.ip().is_loopback() => a,
        _ => prior,
    };

    let original = r.original.as_deref().unwrap_or_default();
    let missing = catalog_rows::find(rows, model).is_none();
    let stale = if missing {
        true
    } else {
        let (want, _) = kind.edit(original, addr, model, rows)?;
        serde_json::from_str::<Value>(&want).map_err(|_| IO)?
            != serde_json::from_str::<Value>(&r.applied).map_err(|_| IO)?
    };
    report["model"] = json!(model);
    report["refresh_required"] = json!(stale);
    if stale {
        report["state"] = json!("stale");
        report["model_missing"] = json!(missing);
        report["refresh"] =
            json!("Run connect again with an available --model and the current --listen address.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reversible_empty_files_and_host_slots() {
        let rows = [json!({"id":"demo/model"})];
        for kind in [Adapter::ChatCut, Adapter::OpenFish] {
            for input in ["", "{}", "{\n  \"extra\": true\n}\n"] {
                let addr = "127.0.0.1:80".parse().unwrap();
                assert_eq!(slot(addr), "custom@127.0.0.1");
                let (out, _) = edit(kind, input, addr, "demo/model", &rows).unwrap();
                assert_eq!(restore(kind, input, &out, &out).unwrap(), input);
            }
        }
    }

    #[test]
    fn catalog_changes_and_reversible_profiles() {
        let addr = "127.0.0.1:8080".parse().unwrap();
        let rows = [
            json!({"id":"demo/a","context_window":32000,"modalities":{"input":["text","image"]}}),
            json!({"id":"demo/b","modalities":{"input":["text"]}}),
            json!({"id":"demo/c"}),
        ];
        let old = r#"{"provider":{"vision":true,"headers":{"x":"secret"},"activeProfile":{"name":"work"},"utilityProfile":false,"keys":{"custom@127.0.0.1:8080":"old"}}}"#;
        for (model, vision) in [("demo/a", true), ("demo/b", false), ("demo/c", true)] {
            let (out, _) = edit(Adapter::OpenFish, old, addr, model, &rows).unwrap();
            assert_eq!(
                serde_json::from_str::<Value>(&out).unwrap()["provider"]["vision"],
                vision
            );
            assert_eq!(restore(Adapter::OpenFish, old, &out, &out).unwrap(), old);
        }
        let (out, _) = edit(Adapter::ChatCut, "", addr, "demo/a", &rows).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&out).unwrap()["contextWindow"],
            32000
        );
        for bad in [
            r#"{"provider":{"keys":false}}"#,
            r#"{"provider":{},"provider":{}}"#,
            r#"{"provider":{"headers":1,"headers":2}}"#,
        ] {
            assert!(edit(Adapter::OpenFish, bad, addr, "demo/a", &rows).is_err());
        }
    }
}
