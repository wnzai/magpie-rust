//! Apply the reviewed companions' model settings directly. No polling or link files.
use super::{Adapter, catalog_rows as rows, json_keys, lorca, ordered};
use crate::mcp_client::jsonc::{self, JsonKind};
use serde_json::{Value, json};
use std::net::SocketAddr;
const INVALID: &str = "Expected an unambiguous native settings object";
const CONFLICT: &str =
    "The magpie provider, preset or a dependent setting conflicts with this binding";
const NANO: &[json_keys::Path] = &[
    &["providers", "magpie"],
    &["modelPresets", "magpie"],
    &["agents", "defaults", "modelPreset"],
];

fn document(text: &str) -> Result<Value, &'static str> {
    if text.is_empty() {
        return Ok(json!({}));
    }
    let doc: Value = serde_json::from_str(text).map_err(|_| INVALID)?;
    if !doc.is_object() || lorca::has_duplicate_keys(text) {
        return Err(INVALID);
    }
    Ok(doc)
}

fn depends(v: &Value) -> bool {
    v["provider"] == "magpie"
        || ["fallbackModels", "fallback_models"].iter().any(|k| {
            v[*k].as_array().is_some_and(|list| {
                list.iter().any(|m| {
                    m == "magpie"
                        || m["provider"] == "magpie"
                        || m["modelPreset"] == "magpie"
                        || m["model_preset"] == "magpie"
                })
            })
        })
}
fn validate_nano(doc: &Value) -> Result<(), &'static str> {
    let defaults = &doc["agents"]["defaults"];
    if doc.get("model_presets").is_some()
        || defaults.get("model_preset").is_some()
        || depends(defaults)
        || defaults["dream"]["modelOverride"] == "magpie"
        || defaults["dream"]["model_override"] == "magpie"
        || doc["modelPresets"].as_object().is_some_and(|map| {
            map.iter().any(|(k, v)| {
                k != "magpie"
                    && (depends(v) || v["modelPreset"] == "magpie" || v["model_preset"] == "magpie")
            })
        })
    {
        return Err(CONFLICT);
    }
    Ok(())
}

fn nano(input: &str, base: &str, model: &str, catalog: &[Value]) -> Result<String, &'static str> {
    let doc = document(input)?;
    validate_nano(&doc)?;
    if doc["providers"].get("magpie").is_some()
        || doc["modelPresets"].get("magpie").is_some()
        || doc["agents"]["defaults"]["modelPreset"] == "magpie"
    {
        return Err(CONFLICT);
    }
    let row = rows::find(catalog, model).ok_or("Select a visible nanobot model")?;
    let provider = json!({"apiBase":base,"apiKey":"magpie-nanobot","api":{"supportedApis":["chat_completions"],"preferredApi":"chat_completions"}});
    let id = if model.starts_with("magpie/") {
        format!("magpie/{model}")
    } else {
        model.to_owned()
    };
    let mut preset = json!({"model":id,"provider":"magpie"});
    if let Some(ctx) = rows::context(row) {
        preset["contextWindowTokens"] = json!(ctx);
        preset["maxTokens"] = json!(ctx.min(rows::output(row).unwrap_or(8192)));
    } else if let Some(output) = rows::output(row) {
        preset["maxTokens"] = json!(output)
    }
    json_keys::edit(input, NANO, &[provider, preset, json!("magpie")])
}

fn ue_provider(base: &str, catalog: &[Value]) -> Result<Value, &'static str> {
    let mut models = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for row in catalog {
        let id = rows::id(row).ok_or(INVALID)?;
        if !seen.insert(id) {
            continue;
        }
        let mut model = json!({"id":id,"displayName":rows::name(row).unwrap_or(id),"supportsTools":true,"supportsVision":rows::images(row),"supportsVideo":false,"supportsReasoning":!rows::efforts(row).is_empty()});
        if let Some(ctx) = rows::context(row) {
            model["contextWindow"] = json!(ctx)
        }
        if let Some(n) = rows::output(row) {
            model["maxOutputTokens"] = json!(n)
        }
        models.push(model);
    }
    if models.is_empty() {
        return Err("UEBox requires at least one visible model");
    }
    // UEBox expects a command, fixed literal only. No user input is interpolated.
    let command = if cfg!(windows) {
        "echo magpie-uebox"
    } else {
        "printf %s 'magpie-uebox'"
    };
    Ok(
        json!({"id":"magpie","displayName":"magpie","kind":"chat","protocol":"openai-responses","baseUrl":base,"apiKey":{"kind":"shell","command":command},"headers":{"x-magpie-agent":"uebox"},"models":models}),
    )
}

pub(super) fn ue_selected(doc: &Value) -> impl Iterator<Item = &Value> {
    doc["roles"]
        .as_object()
        .into_iter()
        .flat_map(|roles| roles.values())
        .filter(|binding| binding["providerId"] == "magpie")
}

fn ue_edit(input: &str, provider: Value) -> Result<String, &'static str> {
    let doc = document(input)?;
    let models = provider["models"].as_array().ok_or(INVALID)?;
    if ue_selected(&doc).any(|binding| !models.iter().any(|m| m["id"] == binding["modelId"])) {
        return Err("Select another model for the affected UEBox role before refreshing");
    }
    if doc.get("version").is_some_and(|v| v != 3) {
        return Err("Unsupported UEBox models.json version");
    }
    let Some(list) = doc.get("providers") else {
        if doc.as_object().is_some_and(|m| m.is_empty()) {
            return json_keys::edit(
                input,
                &[&["version"], &["roles"], &["providers"]],
                &[json!(3), json!({}), json!([provider])],
            );
        }
        return Err(INVALID);
    };
    let list = list.as_array().ok_or(INVALID)?;
    if list.iter().any(|p| p["id"] == "magpie") {
        return Err(CONFLICT);
    }
    let parsed = jsonc::parse_document(input).map_err(|_| INVALID)?;
    let arr = parsed.get_path(&["providers"]).ok_or(INVALID)?;
    let mut out = input.to_owned();
    let sep = if list.is_empty() { "" } else { "," };
    // Keep trailing indentation after the inserted item. Removing the item
    // then recovers the exact array bytes even after UEBox pretty-prints.
    let JsonKind::Array(nodes) = &arr.kind else {
        return Err(INVALID);
    };
    let offset = nodes.last().map_or(arr.span.start + 1, |n| n.span.end);
    out.insert_str(offset, &format!("{sep}{provider}"));
    Ok(out)
}

pub(super) fn edit(
    kind: Adapter,
    input: &str,
    addr: SocketAddr,
    model: &str,
    catalog: &[Value],
) -> Result<(String, Value), String> {
    let base = format!("http://{addr}/agent/{}/v1", kind.package().id);
    let (output, report) = if matches!(kind, Adapter::Nanobot) {
        (
            nano(input, &base, model, catalog)?,
            json!({"model":model,"baseURL":base,"restart":"Start a new nanobot session"}),
        )
    } else {
        (
            ue_edit(input, ue_provider(&base, catalog)?)?,
            json!({"models":catalog.len(),"baseUrl":base,"restart":"Restart UEBox and pick a model from magpie"}),
        )
    };
    document(&output)?;
    Ok((output, report))
}

pub(super) fn restore(
    kind: Adapter,
    original: &str,
    applied: &str,
    current: &str,
) -> Result<String, &'static str> {
    let doc = document(current)?;
    let installed = document(applied)?;
    if matches!(kind, Adapter::Nanobot) {
        validate_nano(&doc)?;
        let mut aligned = current.to_owned();
        for (key, defaults) in [
            (
                "providers",
                json!({"extraHeaders":null,"extraBody":null,"extraQuery":null,"useProxy":false,"thinkingStyle":null}),
            ),
            (
                "modelPresets",
                json!({"extraHeaders":null,"extraQuery":null,"extraBody":null,"maxTokens":8192,"contextWindowTokens":200000,"temperature":0.1,"reasoningEffort":null,"api":null}),
            ),
        ] {
            let mut value = doc[key]["magpie"].clone();
            let want = &installed[key]["magpie"];
            let map = value.as_object_mut().ok_or(CONFLICT)?;
            map.retain(|k, v| want.get(k).is_some() || defaults.get(k) != Some(v));
            if &value != want {
                return Err(CONFLICT);
            }
            if &doc[key]["magpie"] != want {
                aligned = jsonc::set_path(&aligned, &[key, "magpie"], want).map_err(|_| CONFLICT)?
            }
        }
        return json_keys::restore(
            original,
            applied,
            &ordered::align(applied, &aligned, NANO),
            NANO,
        );
    }
    let expected = installed["providers"]
        .as_array()
        .and_then(|a| a.last())
        .filter(|p| p["id"] == "magpie")
        .ok_or(CONFLICT)?;
    let list = doc["providers"].as_array().ok_or(CONFLICT)?;
    let mut indexes = list.iter().enumerate().filter(|(_, v)| v["id"] == "magpie");
    let (i, found) = indexes.next().ok_or(CONFLICT)?;
    if found != expected || indexes.next().is_some() {
        return Err(CONFLICT);
    }
    if current == applied {
        return Ok(original.to_owned());
    }
    let parsed = jsonc::parse_document(current).map_err(|_| INVALID)?;
    let JsonKind::Array(nodes) = &parsed.get_path(&["providers"]).ok_or(INVALID)?.kind else {
        return Err(INVALID);
    };
    let mut out = current.to_owned();
    let span = nodes[i].span;
    let range = if i > 0 {
        nodes[i - 1].span.end..span.end
    } else if nodes.len() > 1 {
        span.start..nodes[1].span.start
    } else {
        span.start..span.end
    };
    out.replace_range(range, "");
    let restored = document(&out)?;
    if document(original)?.get("providers").is_none()
        && restored == json!({"version":3,"roles":{},"providers":[]})
    {
        return Ok(original.to_owned());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn rows() -> Vec<Value> {
        vec![
            json!({"id":"magpie/a","context_length":4096,"max_output_tokens":8192,"modalities":{"input":["image"]},"reasoning_levels":["high"]}),
        ]
    }
    #[test]
    fn native_preset_limits_and_schema_defaults() {
        let input = r#"{"agents":{"defaults":{"modelPreset":"old"}}}"#;
        let result = nano(
            input,
            "http://127.0.0.1:9000/agent/nanobot/v1",
            "magpie/a",
            &rows(),
        )
        .unwrap();
        let mut doc = document(&result).unwrap();
        assert_eq!(doc["modelPresets"]["magpie"]["model"], "magpie/magpie/a");
        assert_eq!(doc["modelPresets"]["magpie"]["maxTokens"], 4096);
        doc["providers"]["magpie"]["useProxy"] = json!(false);
        doc["modelPresets"]["magpie"]["temperature"] = json!(0.1);
        let restored = restore(Adapter::Nanobot, input, &result, &doc.to_string()).unwrap();
        assert_eq!(document(&restored).unwrap(), document(input).unwrap());
        doc["agents"]["defaults"]["fallbackModels"] = json!(["magpie"]);
        assert!(restore(Adapter::Nanobot, input, &result, &doc.to_string()).is_err());
        for bad in [
            r#"{"providers":{"magpie":{}}}"#,
            r#"{"model_presets":{}}"#,
            r#"{"x":0,"x":1}"#,
        ] {
            assert!(nano(bad, "local", "magpie/a", &rows()).is_err())
        }
    }

    #[test]
    fn ue_removes_only_our_provider_even_if_reordered() {
        let provider = ue_provider("local", &rows()).unwrap();
        assert_eq!(provider["models"][0]["supportsVision"], true);
        assert_eq!(provider["models"][0]["supportsReasoning"], true);
        let input =
            r#"{"version":3,"providers":[{"id":"other","user":123456789012345678901234567890}]}"#;
        let applied = ue_edit(input, provider.clone()).unwrap();
        assert!(applied.contains("123456789012345678901234567890"));
        assert!(ue_edit(&applied, provider.clone()).is_err());
        let later = format!(
            r#"{{"providers":[{provider},{{"id":"new"}},{{"id":"other","user":123456789012345678901234567890}}]}}"#
        );
        let cleaned = restore(Adapter::Uebox, input, &applied, &later).unwrap();
        assert!(cleaned.contains("123456789012345678901234567890"));
        assert_eq!(document(&cleaned).unwrap()["providers"][0]["id"], "new");
        let again = ue_edit(&cleaned, provider).unwrap();
        assert_eq!(
            restore(Adapter::Uebox, input, &applied, &again).unwrap(),
            cleaned
        );
        assert!(ue_provider("local", &[]).is_err());
    }
}

#[test]
fn ue_refresh_preserves_indentation_after_client_save() {
    let provider = ue_provider(
        "http://127.0.0.1:8787/agent/uebox/v1",
        &[json!({"id":"demo/alpha"})],
    )
    .unwrap();
    let old = ue_edit("", provider.clone()).unwrap();
    for list in [
        json!([]),
        json!([{"id":"other"}]),
        json!([{"id":"other"},{"id":"later"}]),
    ] {
        let clean = serde_json::to_string_pretty(
            &json!({"version":3,"providers":list,"roles":{},"theme":"dark"}),
        )
        .unwrap();
        let next = ue_edit(&clean, provider.clone()).unwrap();
        assert_eq!(restore(Adapter::Uebox, "", &old, &next).unwrap(), clean);
    }
}
