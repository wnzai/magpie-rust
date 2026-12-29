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
    let mut normalized = std::borrow::Cow::Borrowed(current);
    let host;
    let key_path;
    if matches!(kind, Adapter::OpenFish) {
        let doc: Value = serde_json::from_str(applied).map_err(|_| super::IO)?;
        let provider = &doc["provider"];
        // OpenFish sanitizeConfig removes cleared optional fields and saves
        // immediately on startup. Reconstruct only these missing nulls in
        // memory so real profile/header edits still fail the normal checks.
        let live: Value = serde_json::from_str(current).map_err(|_| IO)?;
        let absent: Vec<_> = ["activeProfile", "utilityProfile", "headers"]
            .into_iter()
            .filter(|key| {
                provider.get(key) == Some(&Value::Null) && live["provider"].get(key).is_none()
            })
            .map(|key| ["provider", key])
            .collect();
        if !absent.is_empty() {
            let keys: Vec<_> = absent.iter().map(|path| path.as_slice()).collect();
            normalized = std::borrow::Cow::Owned(json_keys::edit(
                current,
                &keys,
                &vec![Value::Null; keys.len()],
            )?);
        }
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
        // When model capabilities are unknown the original vision flag passes
        // through untouched. A pre-existing flag is not proof of ownership.
        let previous: Value = if original.trim().is_empty() {
            Value::Null
        } else {
            serde_json::from_str(original).map_err(|_| IO)?
        };
        if provider.get("vision") != previous["provider"].get("vision") {
            paths.push(&["provider", "vision"]);
        }
    }
    json_keys::restore(
        original,
        applied,
        &ordered::align(applied, &normalized, &paths),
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
    let (cfg, url) = match kind {
        Adapter::Freehand => (&doc, &doc["gateway"]["api_base"]),
        Adapter::BestAgent => (&doc, &doc["baseURL"]),
        Adapter::ChatCut => (&doc, &doc["baseUrl"]),
        Adapter::OpenFish => (&doc["provider"], &doc["provider"]["baseUrl"]),
        _ => return Err(IO.into()),
    };
    let model = cfg["model"].as_str().ok_or(IO)?;
    let prior: SocketAddr = url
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
    fn openfish_startup_omits_null_options_but_new_values_conflict() {
        let kind = Adapter::OpenFish;
        let addr = "127.0.0.1:8080".parse().unwrap();
        let old = r#"{"provider":{"activeProfile":"work","utilityProfile":"tools","headers":{"X":"old"}}}"#;
        let (applied, _) = edit(kind, old, addr, "demo/a", &[json!({"id":"demo/a"})]).unwrap();
        let mut live: Value = serde_json::from_str(&applied).unwrap();
        for key in ["activeProfile", "utilityProfile", "headers"] {
            live["provider"].as_object_mut().unwrap().remove(key);
        }
        live["theme"] = json!("dark");
        let restored = restore(
            kind,
            old,
            &applied,
            &serde_json::to_string_pretty(&live).unwrap(),
        )
        .unwrap();
        let mut expected: Value = serde_json::from_str(old).unwrap();
        expected["theme"] = json!("dark");
        assert_eq!(serde_json::from_str::<Value>(&restored).unwrap(), expected);
        for key in ["activeProfile", "utilityProfile", "headers"] {
            let mut changed = live.clone();
            changed["provider"][key] = json!("user value");
            assert!(restore(kind, old, &applied, &changed.to_string()).is_err());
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
        let (applied, _) = edit(Adapter::OpenFish, old, addr, "demo/c", &rows).unwrap();
        let edited = applied.replace(r#""vision":true"#, r#""vision":false"#);
        assert_ne!(edited, applied);
        let restored = restore(Adapter::OpenFish, old, &applied, &edited).unwrap();
        assert_eq!(
            restored,
            old.replace(r#""vision":true"#, r#""vision":false"#)
        );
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
