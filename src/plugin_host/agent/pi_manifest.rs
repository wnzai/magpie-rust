//! The Pi-Desktop 0.2.0 plugin manifest the original pi-desktop agent writes:
//! Magpie declared as provider cards of at most 64 models, each model with
//! the limits, image input and thinking levels its `/v1/models` row tells,
//! plus the top-level `magpie` block with the gateway and key.
use serde_json::{Map, Value, json};

/// Pi-Desktop's thinking levels, weakest first. Magpie's "none" is "off";
/// its "ultra" has no Pi-Desktop level.
const LEVELS: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];
/// Pi-Desktop's host refuses a plugin provider declaring more models.
const MAX_MODELS: usize = 64;
/// The route the caller hands out to Pi-Desktop.
const PATH: &str = "/agent/pi-desktop-app/v1";
/// Largest integer every JSON reader keeps exactly.
const SAFE_MAX: u64 = (1 << 53) - 1;

/// Builds the whole manifest from the `data` rows of `/v1/models`.
pub(super) fn manifest(base_v1: &str, key: &str, rows: &[Value]) -> Result<Value, &'static str> {
    if !loopback_route(base_v1) {
        return Err("Pi-Desktop needs the gateway's loopback /agent/pi-desktop-app/v1 route");
    }
    if key.is_empty()
        || key.len() > 64
        || !key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err("the Pi-Desktop key must be 1-64 letters, digits, '.', '_' or '-'");
    }
    let mut seen = std::collections::BTreeSet::new();
    let models: Vec<Value> = rows
        .iter()
        .filter_map(|row| {
            let id = row.get("id")?.as_str().filter(|id| !id.is_empty())?;
            seen.insert(id).then(|| entry(id, row))
        })
        .collect();
    let providers: Vec<Value> = split(models)
        .into_iter()
        .enumerate()
        .map(|(i, models)| {
            let (id, name) = match i {
                0 => ("magpie".to_owned(), "Magpie".to_owned()),
                _ => (format!("magpie-{}", i + 1), format!("Magpie {}", i + 1)),
            };
            json!({
                "id": id,
                "name": name,
                "category": {"en": "Local gateway", "zh-CN": "本地网关"},
                "description": {
                    "en": format!("Models from the Magpie gateway on this computer. Enter the key {key}."),
                    "zh-CN": format!("本机 Magpie 网关提供的模型。密钥填 {key}。"),
                },
                "baseUrl": base_v1,
                "apiStyle": "chat_completions",
                "authKind": "api_key",
                "models": models,
            })
        })
        .collect();
    Ok(json!({
        "schemaVersion": 1,
        "id": "local.magpie-gateway",
        "name": "Magpie Gateway",
        "version": "0.2.0",
        "description": "Adds the local Magpie gateway as a model provider: every model Magpie offers Pi-Desktop, with its multi-vendor routing, groups and fallback. 把本机 Magpie 网关加为模型服务。",
        "author": "magpie-community",
        "homepage": "https://github.com/magpie-community/plugins/tree/main/packages/pi-desktop",
        "main": "manifest.json",
        "contributes": {"providers": providers},
        "permissions": ["provider.register"],
        "engines": {"piDesktop": ">=0.22.0"},
        "magpie": {"baseUrl": base_v1, "apiKey": key, "apiStyle": "chat_completions"},
    }))
}

/// `http://<loopback ip>:<port>/agent/pi-desktop-app/v1`, nothing more.
fn loopback_route(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    let Some(authority) = rest.strip_suffix(PATH) else {
        return false;
    };
    authority
        .parse::<std::net::SocketAddr>()
        .is_ok_and(|a| a.ip().is_loopback() && a.port() != 0 && a.to_string() == authority)
}

fn positive(v: Option<&Value>) -> Option<u64> {
    v?.as_u64().filter(|n| (1..=SAFE_MAX).contains(n))
}

/// One model as the original's modelEntry declares it.
fn entry(id: &str, row: &Value) -> Value {
    let mut out = Map::new();
    out.insert("id".into(), json!(id));
    let name = ["display_name", "name"]
        .iter()
        .find_map(|k| row.get(*k)?.as_str().filter(|s| !s.is_empty()))
        .unwrap_or(id);
    out.insert("name".into(), json!(name));
    let context = ["context_window", "context_length", "max_input_tokens"]
        .iter()
        .find_map(|k| positive(row.get(*k)));
    if let Some(c) = context {
        out.insert("contextWindow".into(), json!(c));
    }
    if let Some(o) = positive(row.get("max_output_tokens")) {
        out.insert("maxTokens".into(), json!(context.map_or(o, |c| o.min(c))));
    }
    let images = row
        .get("modalities")
        .and_then(|m| m.get("input"))
        .and_then(Value::as_array)
        .is_some_and(|list| list.iter().any(|m| m == "image"));
    if images {
        out.insert("supportsImages".into(), json!(true));
    }
    let efforts: Vec<&str> = match row.get("reasoning_levels").and_then(Value::as_array) {
        Some(list) => list.iter().filter_map(Value::as_str).collect(),
        None => row
            .get("supported_reasoning_levels")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|l| l.get("effort").and_then(Value::as_str))
                    .collect()
            })
            .unwrap_or_default(),
    };
    let levels: Vec<&str> = LEVELS
        .iter()
        .copied()
        .filter(|l| efforts.contains(&if *l == "off" { "none" } else { l }))
        .collect();
    if let Some(start) = default_level(&levels) {
        out.insert("thinkingLevels".into(), json!(levels));
        out.insert("defaultThinkingLevel".into(), json!(start));
    }
    Value::Object(out)
}

/// "high" when the model has it, else the nearest level above, else below.
fn default_level<'a>(levels: &[&'a str]) -> Option<&'a str> {
    let at = LEVELS.iter().position(|l| *l == "high").unwrap_or(0);
    let has = |i: usize| levels.iter().copied().find(|l| *l == LEVELS[i]);
    (at..LEVELS.len())
        .find_map(has)
        .or_else(|| (0..at).rev().find_map(has))
}

/// The vendor: the id up to the first "/".
fn vendor(model: &Value) -> &str {
    let id = model["id"].as_str().unwrap_or_default();
    id.split('/').next().unwrap_or(id)
}

/// The original's splitModels: chunks of at most 64, a vendor's run of
/// models kept together when it fits in a new chunk, and one empty chunk for
/// no models.
fn split(models: Vec<Value>) -> Vec<Vec<Value>> {
    let mut chunks: Vec<Vec<Value>> = vec![Vec::new()];
    let mut rest = models.into_iter().peekable();
    while let Some(first) = rest.next() {
        let mut run = vec![first];
        while rest.peek().is_some_and(|m| vendor(m) == vendor(&run[0])) {
            run.extend(rest.next());
        }
        let last = chunks.last().map_or(0, Vec::len);
        if last > 0 && last + run.len() > MAX_MODELS {
            chunks.push(Vec::new());
        }
        for model in run {
            if chunks.last().map_or(0, Vec::len) == MAX_MODELS {
                chunks.push(Vec::new());
            }
            chunks.last_mut().expect("never empty").push(model);
        }
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = "http://127.0.0.1:3499/agent/pi-desktop-app/v1";
    const KEY: &str = "magpie-rust-local";

    fn models(rows: &[Value]) -> Vec<Value> {
        let out = manifest(BASE, KEY, rows).unwrap();
        out["contributes"]["providers"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|p| p["models"].as_array().unwrap().clone())
            .collect()
    }

    /// A row as Rust /v1/models publishes it after ModelCaps::publish.
    fn row(id: &str, levels: &[&str]) -> Value {
        json!({
            "id": id, "object": "model", "created": 0, "owned_by": "demo",
            "display_name": "Example", "description": "TEST_PRIVATE note",
            "context_window": 262144, "context_length": 262144, "max_input_tokens": 262144,
            "max_output_tokens": 32768,
            "modalities": {"input": ["text", "image"]},
            "reasoning": true,
            "reasoning_levels": levels,
            "supported_reasoning_levels": levels.iter().map(|l| json!({"effort": l})).collect::<Vec<_>>(),
        })
    }

    fn catalog(count: usize, vendor: impl Fn(usize) -> String) -> Vec<Value> {
        (0..count)
            .map(|i| {
                json!({"id": format!("{}/m{i}", vendor(i)), "display_name": format!("M{i}"),
                       "reasoning_levels": ["low", "high"]})
            })
            .collect()
    }

    fn sizes(rows: &[Value]) -> Vec<(String, String, usize)> {
        manifest(BASE, KEY, rows).unwrap()["contributes"]["providers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                (
                    p["id"].as_str().unwrap().into(),
                    p["name"].as_str().unwrap().into(),
                    p["models"].as_array().unwrap().len(),
                )
            })
            .collect()
    }

    #[test]
    fn writes_the_whole_original_manifest() {
        let out = manifest(BASE, KEY, &[row("relay/vendor/model:variant", &[])]).unwrap();
        let mut expected = json!({
            "schemaVersion": 1,
            "id": "local.magpie-gateway",
            "name": "Magpie Gateway",
            "version": "0.2.0",
            "description": "Adds the local Magpie gateway as a model provider: every model Magpie offers Pi-Desktop, with its multi-vendor routing, groups and fallback. 把本机 Magpie 网关加为模型服务。",
            "author": "magpie-community",
            "homepage": "https://github.com/magpie-community/plugins/tree/main/packages/pi-desktop",
            "main": "manifest.json",
            "contributes": {"providers": [{
                "id": "magpie", "name": "Magpie",
                "category": {"en": "Local gateway", "zh-CN": "本地网关"},
                "description": {
                    "en": "Models from the Magpie gateway on this computer. Enter the key magpie-rust-local.",
                    "zh-CN": "本机 Magpie 网关提供的模型。密钥填 magpie-rust-local。"
                },
                "baseUrl": BASE, "apiStyle": "chat_completions", "authKind": "api_key",
                "models": [{"id": "relay/vendor/model:variant", "name": "Example",
                            "contextWindow": 262144, "maxTokens": 32768, "supportsImages": true}]
            }]},
            "permissions": ["provider.register"],
            "engines": {"piDesktop": ">=0.22.0"},
            "magpie": {"baseUrl": BASE, "apiKey": KEY, "apiStyle": "chat_completions"}
        });
        assert_eq!(out, expected);
        assert!(!out.to_string().contains("TEST_PRIVATE"));
        // Pi-Desktop 0.22's rules for the fields used.
        let p = &out["contributes"]["providers"][0];
        assert!(p["description"]["en"].as_str().unwrap().len() <= 280);
        // the original's key is carried the same way
        let orig = manifest(BASE, "magpie-pi-desktop-app", &[]).unwrap();
        expected["contributes"]["providers"][0]["description"] = json!({
            "en": "Models from the Magpie gateway on this computer. Enter the key magpie-pi-desktop-app.",
            "zh-CN": "本机 Magpie 网关提供的模型。密钥填 magpie-pi-desktop-app。"
        });
        expected["contributes"]["providers"][0]["models"] = json!([]);
        expected["magpie"]["apiKey"] = json!("magpie-pi-desktop-app");
        assert_eq!(orig, expected);
    }

    #[test]
    fn declares_levels_like_the_original() {
        // pi-desktop.test.mjs: efforts none, low, high, max, ultra
        assert_eq!(
            models(&[row(
                "relay/vendor/model:variant",
                &["none", "low", "high", "max", "ultra"]
            )]),
            vec![json!({
                "id": "relay/vendor/model:variant", "name": "Example", "contextWindow": 262144,
                "maxTokens": 32768, "supportsImages": true,
                "thinkingLevels": ["off", "low", "high", "max"], "defaultThinkingLevel": "high"
            })]
        );
        let got = models(&[
            row("a/always", &["low", "medium", "high"]),
            row("x/top", &["xhigh", "max", "ultra"]),
            row("x/low", &["none", "low", "medium"]),
            row("x/off", &["none"]),
            row("x/ultra", &["ultra"]),
        ]);
        let levels = |i: usize| {
            (
                got[i]["thinkingLevels"].clone(),
                got[i]["defaultThinkingLevel"].clone(),
            )
        };
        assert_eq!(levels(0), (json!(["low", "medium", "high"]), json!("high")));
        assert_eq!(levels(1), (json!(["xhigh", "max"]), json!("xhigh")));
        assert_eq!(
            levels(2),
            (json!(["off", "low", "medium"]), json!("medium"))
        );
        assert_eq!(levels(3), (json!(["off"]), json!("off")));
        // only ultra: no Pi-Desktop level, so neither key
        assert_eq!(levels(4), (Value::Null, Value::Null));
        // supported_reasoning_levels objects alone are read too
        let objs = json!({"id": "o/m", "supported_reasoning_levels": [{"effort": "minimal"}, {"effort": "xhigh"}]});
        assert_eq!(
            models(&[objs]),
            vec![
                json!({"id": "o/m", "name": "o/m", "thinkingLevels": ["minimal", "xhigh"], "defaultThinkingLevel": "xhigh"})
            ]
        );
    }

    #[test]
    fn drops_unknown_limits_and_caps_output_at_the_window() {
        assert_eq!(
            models(&[
                json!({"id": "a/b", "context_window": 0, "max_output_tokens": -1, "reasoning_levels": []}),
                json!({"id": "c/d", "display_name": "D", "context_length": 8192, "max_output_tokens": 65536}),
                json!({"id": "e/f", "max_output_tokens": 4096, "modalities": {"input": ["text"]}}),
                json!({"id": "g/h", "name": "H", "max_input_tokens": 2048, "context_window": "x",
                       "max_output_tokens": 1.5, "modalities": "image"}),
                json!({"id": "i/j", "display_name": "", "context_window": 9007199254740992u64}),
            ]),
            vec![
                json!({"id": "a/b", "name": "a/b"}),
                json!({"id": "c/d", "name": "D", "contextWindow": 8192, "maxTokens": 8192}),
                json!({"id": "e/f", "name": "e/f", "maxTokens": 4096}),
                json!({"id": "g/h", "name": "H", "contextWindow": 2048}),
                json!({"id": "i/j", "name": "i/j"}),
            ]
        );
    }

    #[test]
    fn skips_rows_without_an_id_and_repeated_ids() {
        let mut again = row("relay/vendor/model:variant", &[]);
        again["display_name"] = json!("again");
        let got = models(&[
            row("relay/vendor/model:variant", &[]),
            Value::Null,
            json!({"display_name": "no id"}),
            json!({"id": ""}),
            json!({"id": 7}),
            json!(["x"]),
            again,
        ]);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0]["name"], "Example");
    }

    #[test]
    fn splits_at_64_keeping_a_vendor_together() {
        let v = |i: usize| format!("v{i}");
        assert_eq!(
            sizes(&catalog(64, v)),
            [("magpie".into(), "Magpie".into(), 64)]
        );
        assert_eq!(
            sizes(&catalog(65, v)),
            [
                ("magpie".into(), "Magpie".into(), 64),
                ("magpie-2".into(), "Magpie 2".into(), 1)
            ]
        );
        let big = |i: usize| {
            if i < 60 {
                format!("v{i}")
            } else {
                "big".into()
            }
        };
        let got: Vec<usize> = sizes(&catalog(70, big)).iter().map(|s| s.2).collect();
        assert_eq!(got, [60, 10]);
        let got: Vec<usize> = sizes(&catalog(150, |_| "one".into()))
            .iter()
            .map(|s| s.2)
            .collect();
        assert_eq!(got, [64, 64, 22]);
        // a vendor that does not fit the current card but fills more than one
        let mix = |i: usize| {
            if i < 10 {
                format!("v{i}")
            } else {
                "big".into()
            }
        };
        let got: Vec<usize> = sizes(&catalog(140, mix)).iter().map(|s| s.2).collect();
        assert_eq!(got, [10, 64, 64, 2]);
        // a vendor split by another one is two runs
        let ab = |i: usize| {
            if (20..30).contains(&i) {
                "b".into()
            } else {
                "a".into()
            }
        };
        let got: Vec<usize> = sizes(&catalog(100, ab)).iter().map(|s| s.2).collect();
        assert_eq!(got, [30, 64, 6]);
        // the 97-model case of pi-plugin.test.mjs, order and ids kept
        let rows = catalog(97, v);
        assert_eq!(
            sizes(&rows),
            [
                ("magpie".into(), "Magpie".into(), 64),
                ("magpie-2".into(), "Magpie 2".into(), 33)
            ]
        );
        let all = models(&rows);
        assert_eq!(all.len(), 97);
        for (i, m) in all.iter().enumerate() {
            assert_eq!(
                m,
                &json!({"id": format!("v{i}/m{i}"), "name": format!("M{i}"),
                        "thinkingLevels": ["low", "high"], "defaultThinkingLevel": "high"})
            );
        }
        // no models: one card without any
        assert_eq!(sizes(&[]), [("magpie".into(), "Magpie".into(), 0)]);
        // a vendor-less id is its own vendor
        assert_eq!(sizes(&[json!({"id": "plain"})]).len(), 1);
    }

    #[test]
    fn same_input_same_output_and_inputs_untouched() {
        let rows = vec![row("a/b", &["low"]), row("c/d", &["high"])];
        let before = rows.clone();
        let a = manifest(BASE, KEY, &rows).unwrap();
        assert_eq!(rows, before);
        assert_eq!(
            a.to_string(),
            manifest(BASE, KEY, &rows).unwrap().to_string()
        );
        let other = "http://[::1]:4000/agent/pi-desktop-app/v1";
        let b = manifest(other, "magpie-other", &rows).unwrap();
        assert_eq!(b["magpie"]["baseUrl"], other);
        assert_eq!(b["magpie"]["apiKey"], "magpie-other");
        assert_eq!(b["contributes"]["providers"][0]["baseUrl"], other);
    }

    #[test]
    fn refuses_other_routes_and_keys() {
        for base in [
            "http://192.0.2.1:3499/agent/pi-desktop-app/v1",
            "http://localhost:3499/agent/pi-desktop-app/v1",
            "https://127.0.0.1:3499/agent/pi-desktop-app/v1",
            "http://127.0.0.1:0/agent/pi-desktop-app/v1",
            "http://127.0.0.1/agent/pi-desktop-app/v1",
            "http://127.0.0.1:3499/v1",
            "http://127.0.0.1:3499/agent/pi-desktop/v1",
            "http://127.0.0.1:3499/agent/pi-desktop-app/v1/",
            "http://user@127.0.0.1:3499/agent/pi-desktop-app/v1",
            "http://127.0.0.1:03499/agent/pi-desktop-app/v1",
            "http://::1:3499/agent/pi-desktop-app/v1",
            "",
        ] {
            assert!(manifest(base, KEY, &[]).is_err(), "{base}");
        }
        for key in ["", "a b", "k\"ey", "密钥", &"k".repeat(65)] {
            assert!(manifest(BASE, key, &[]).is_err(), "{key}");
        }
        assert!(
            manifest(
                "http://127.0.0.2:1/agent/pi-desktop-app/v1",
                &"k".repeat(64),
                &[]
            )
            .is_ok()
        );
    }
}
