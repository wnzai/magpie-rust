//! MiniMax Design's custom-model entries, as the original agent packages
//! write them into `hub-config.json`: `@magpie-community/agent-minimax-design`
//! 0.1.0 (Windows) and `@magpie-community/agent-minimax-design-mac` 0.1.0
//! (macOS). Input is the `data` rows of `model_catalog`; output is the
//! original `connect` result, dotted keys in the order the original returns
//! them, each holding one whole entry object.
use serde_json::{Map, Value, json};

/// Which original package to follow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Mode {
    /// agent-minimax-design 0.1.0: every model with an id, limits only when
    /// known, one entry even when empty.
    Windows,
    /// agent-minimax-design-mac 0.1.0: only models Design 4.0's validator
    /// accepts, 50 per entry, and an error when none is left.
    Mac,
}

/// The key prefix of the entry the original writes, and of its overflow.
pub(super) const ENTRY: &str = "config.customModels.user-custom-magpie";
/// Design's model menu knows these levels; others (none, minimal, ultra) are dropped.
const LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
/// Design 4.0 refuses a provider with more models ("Add between 1 and 50 models.").
const LIMIT: usize = 50;
/// Number.MAX_SAFE_INTEGER.
const SAFE_MAX: u64 = (1 << 53) - 1;
/// The Mac original's error, unchanged.
const NONE_LEFT: &str =
    "MiniMax Design needs a model with a valid ID and valid context and output limits.";

/// The original `connect({gateway, models})` for `rows`, with `base_v1` as
/// `gateway.v1` and `key` as `gateway.key`.
pub(super) fn connect(
    mode: Mode,
    base_v1: &str,
    key: &str,
    rows: &[Value],
) -> Result<Vec<(String, Value)>, &'static str> {
    if !loopback_v1(base_v1) {
        return Err("MiniMax Design needs the gateway's loopback /v1 route");
    }
    if key.is_empty()
        || key.len() > 64
        || !key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err("the MiniMax Design key must be 1-64 letters, digits, '.', '_' or '-'");
    }
    let entry = |models: &[Value]| {
        json!({
            "protocol": "openai-compatible",
            "providerName": "Magpie",
            "baseUrl": base_v1,
            "apiKey": key,
            "models": models,
        })
    };
    match mode {
        Mode::Windows => {
            let list: Vec<Value> = rows.iter().filter_map(windows_model).collect();
            Ok(vec![(ENTRY.to_owned(), entry(&list))])
        }
        Mode::Mac => {
            let mut seen = std::collections::BTreeSet::new();
            let list: Vec<Value> = rows
                .iter()
                .filter_map(mac_model)
                .filter(|m| seen.insert(m["id"].as_str().unwrap_or_default().to_owned()))
                .collect();
            if list.is_empty() {
                return Err(NONE_LEFT);
            }
            Ok(list
                .chunks(LIMIT)
                .enumerate()
                .map(|(i, chunk)| {
                    let name = match i {
                        0 => ENTRY.to_owned(),
                        _ => format!("{ENTRY}-{}", i + 1),
                    };
                    (name, entry(chunk))
                })
                .collect())
        }
    }
}

/// `http://<loopback ip>:<port>` plus `/v1` or the agent's own
/// `/agent/minimax-design/v1`, in canonical form.
fn loopback_v1(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    let Some(authority) = rest
        .strip_suffix("/agent/minimax-design/v1")
        .or_else(|| rest.strip_suffix("/v1"))
    else {
        return false;
    };
    authority
        .parse::<std::net::SocketAddr>()
        .is_ok_and(|a| a.ip().is_loopback() && a.port() != 0 && a.to_string() == authority)
}

/// A positive safe integer, the way JavaScript's Number.isSafeInteger sees it.
fn safe(v: Option<&Value>) -> Option<u64> {
    let v = v?;
    let n = v.as_u64().or_else(|| {
        v.as_f64()
            .filter(|f| f.fract() == 0.0 && *f >= 1.0 && *f <= SAFE_MAX as f64)
            .map(|f| f as u64)
    })?;
    (1..=SAFE_MAX).contains(&n).then_some(n)
}

/// The original's `m.context` and `m.output`, under the row names
/// `ModelCaps::publish` writes.
fn limits(row: &Value) -> (Option<u64>, Option<u64>) {
    let context = ["context_window", "context_length", "max_input_tokens"]
        .iter()
        .find_map(|k| safe(row.get(*k)));
    (context, safe(row.get("max_output_tokens")))
}

/// The original's `m.efforts`: plain `reasoning_levels`, else the
/// `supported_reasoning_levels` objects, filtered to Design's levels in the
/// order given.
fn levels(row: &Value) -> Vec<&str> {
    let names: Vec<&str> = match row.get("reasoning_levels").and_then(Value::as_array) {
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
    names.into_iter().filter(|l| LEVELS.contains(l)).collect()
}

fn id(row: &Value) -> Option<&str> {
    row.get("id")?.as_str().filter(|id| !id.is_empty())
}

/// toDesignModel of the Windows original. The original passes any truthy
/// value through; rows only carry validated limits, so others are dropped.
fn windows_model(row: &Value) -> Option<Value> {
    let id = id(row)?;
    let mut out = Map::new();
    out.insert("id".into(), json!(id));
    let (context, output) = limits(row);
    if let Some(c) = context {
        out.insert("contextWindow".into(), json!(c));
    }
    if let Some(o) = output {
        out.insert("maxOutputTokens".into(), json!(o));
    }
    let levels = levels(row);
    if !levels.is_empty() {
        out.insert("reasoningLevels".into(), json!(levels));
    }
    Some(Value::Object(out))
}

/// JavaScript's `\s`, which the Mac original refuses in an id.
fn js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{0b}' | '\u{0c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

/// toDesignModel of the Mac original: a model Design's validator would
/// reject, unknown limits included, is left out.
fn mac_model(row: &Value) -> Option<Value> {
    let id = id(row)?;
    if id.starts_with("__hub_reasoning__") || id.chars().any(|c| js_space(c) || c <= '\u{1f}') {
        return None;
    }
    let (Some(context), Some(output)) = limits(row) else {
        return None;
    };
    if output > context {
        return None;
    }
    let mut out = Map::new();
    out.insert("id".into(), json!(id));
    out.insert("contextWindow".into(), json!(context));
    out.insert("maxOutputTokens".into(), json!(output));
    let mut unique: Vec<&str> = Vec::new();
    for l in levels(row) {
        if !unique.contains(&l) {
            unique.push(l);
        }
    }
    if !unique.is_empty() {
        out.insert("reasoningLevels".into(), json!(unique));
    }
    Some(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model_caps::ModelCaps;

    const BASE: &str = "http://127.0.0.1:3425/v1";
    const KEY: &str = "magpie-minimax-design";

    /// A row as model_catalog serves it: the original catalog shape
    /// (`context`, `output`, `efforts`) published through ModelCaps.
    fn row(id: &str, caps: Value) -> Value {
        let mut row = json!({"id": id, "object": "model", "created": 0, "owned_by": "demo",
            "display_name": "TEST_PRIVATE name", "description": "TEST_PRIVATE"});
        if let Some(caps) = ModelCaps::from_row(&caps) {
            caps.publish(&mut row);
        }
        row
    }
    fn full(id: &str) -> Value {
        row(
            id,
            json!({"context": 1000000, "output": 128000, "efforts": ["low", "high"]}),
        )
    }
    fn models(out: &[(String, Value)]) -> Vec<Value> {
        out.iter()
            .flat_map(|(_, e)| e["models"].as_array().unwrap().clone())
            .collect()
    }

    #[test]
    fn writes_one_whole_entry_like_the_originals() {
        for mode in [Mode::Windows, Mode::Mac] {
            let out = connect(mode, BASE, KEY, &[full("x")]).unwrap();
            assert_eq!(
                out,
                vec![(
                    ENTRY.to_owned(),
                    json!({
                        "protocol": "openai-compatible", "providerName": "Magpie",
                        "baseUrl": BASE, "apiKey": KEY,
                        "models": [{"id": "x", "contextWindow": 1000000, "maxOutputTokens": 128000,
                                    "reasoningLevels": ["low", "high"]}]
                    })
                )]
            );
            assert!(!format!("{out:?}").contains("TEST_PRIVATE"));
        }
        // Windows keeps an entry for an empty catalog; Mac refuses it.
        let empty = connect(Mode::Windows, BASE, KEY, &[]).unwrap();
        assert_eq!(empty.len(), 1);
        assert_eq!(empty[0].1["models"], json!([]));
        assert_eq!(connect(Mode::Mac, BASE, KEY, &[]), Err(NONE_LEFT));
    }

    #[test]
    fn maps_limits_and_levels() {
        let rows = [
            row(
                "workbuddy/deepseek-v4.1-flash",
                json!({"context": 1000000, "output": 128000, "efforts": ["low", "high", "max"]}),
            ),
            row(
                "a",
                json!({"context": 100, "output": 10, "efforts": ["none", "minimal", "xhigh", "ultra"]}),
            ),
            row(
                "b",
                json!({"context": 100, "output": 10, "efforts": ["none"]}),
            ),
            // output above the window is published as the window
            row("c", json!({"context": 8192, "output": 65536})),
            // levels as objects only
            json!({"id": "d", "context_window": 100, "max_output_tokens": 10,
                   "supported_reasoning_levels": [{"effort": "medium"}, {"effort": "minimal"}]}),
        ];
        let expected = vec![
            json!({"id": "workbuddy/deepseek-v4.1-flash", "contextWindow": 1000000,
                   "maxOutputTokens": 128000, "reasoningLevels": ["low", "high", "max"]}),
            json!({"id": "a", "contextWindow": 100, "maxOutputTokens": 10, "reasoningLevels": ["xhigh"]}),
            json!({"id": "b", "contextWindow": 100, "maxOutputTokens": 10}),
            json!({"id": "c", "contextWindow": 8192, "maxOutputTokens": 8192}),
            json!({"id": "d", "contextWindow": 100, "maxOutputTokens": 10, "reasoningLevels": ["medium"]}),
        ];
        for mode in [Mode::Windows, Mode::Mac] {
            assert_eq!(models(&connect(mode, BASE, KEY, &rows).unwrap()), expected);
        }
    }

    #[test]
    fn unknown_limits_are_left_out_on_windows_and_refused_on_mac() {
        let rows = [
            json!(null),
            json!({}),
            json!({"id": ""}),
            json!({"id": 7}),
            row("no-limits", json!({"efforts": ["high"]})),
            row("only-context", json!({"context": 100})),
            row("only-output", json!({"output": 10})),
            json!({"id": "zero", "context_window": 0, "max_output_tokens": 10}),
            json!({"id": "too-large", "context_window": 10, "max_output_tokens": 11}),
            json!({"id": "fraction", "context_window": 100, "max_output_tokens": 1.5}),
            json!({"id": "unsafe", "context_window": 9007199254740992u64, "max_output_tokens": 10}),
            json!({"id": "text", "context_window": "100", "max_output_tokens": 10}),
            full("ok"),
        ];
        let win = models(&connect(Mode::Windows, BASE, KEY, &rows).unwrap());
        assert_eq!(
            win,
            vec![
                json!({"id": "no-limits", "reasoningLevels": ["high"]}),
                json!({"id": "only-context", "contextWindow": 100}),
                json!({"id": "only-output", "maxOutputTokens": 10}),
                json!({"id": "zero", "maxOutputTokens": 10}),
                json!({"id": "too-large", "contextWindow": 10, "maxOutputTokens": 11}),
                json!({"id": "fraction", "contextWindow": 100}),
                json!({"id": "unsafe", "maxOutputTokens": 10}),
                json!({"id": "text", "maxOutputTokens": 10}),
                json!({"id": "ok", "contextWindow": 1000000, "maxOutputTokens": 128000,
                       "reasoningLevels": ["low", "high"]}),
            ]
        );
        let mac = models(&connect(Mode::Mac, BASE, KEY, &rows).unwrap());
        assert_eq!(
            mac.iter().map(|m| &m["id"]).collect::<Vec<_>>(),
            [&json!("ok")]
        );
        assert_eq!(connect(Mode::Mac, BASE, KEY, &rows[..12]), Err(NONE_LEFT));
        // an integral float is a safe integer to JavaScript
        let float = json!({"id": "f", "context_window": 2.0e5, "max_output_tokens": 1e3});
        assert_eq!(
            models(&connect(Mode::Mac, BASE, KEY, &[float]).unwrap())[0],
            json!({"id": "f", "contextWindow": 200000, "maxOutputTokens": 1000})
        );
    }

    #[test]
    fn mac_refuses_ids_design_rejects_and_repeats() {
        let bad = [
            "bad id",
            "tab\tid",
            "nl\nid",
            "nul\u{0}id",
            "esc\u{1b}id",
            "nbsp\u{a0}id",
            "ideo\u{3000}id",
            "bom\u{feff}id",
            "line\u{2028}id",
            "__hub_reasoning__x",
        ];
        let mut rows: Vec<Value> = bad.iter().map(|id| full(id)).collect();
        // JavaScript's \s does not match NEL or DEL, so those ids stay
        rows.push(full("nel\u{85}id"));
        rows.push(full("del\u{7f}id"));
        rows.push(full("x/__hub_reasoning__"));
        rows.push(full("x/__hub_reasoning__"));
        let ids: Vec<Value> = models(&connect(Mode::Mac, BASE, KEY, &rows).unwrap())
            .iter()
            .map(|m| m["id"].clone())
            .collect();
        assert_eq!(
            ids,
            [
                json!("nel\u{85}id"),
                json!("del\u{7f}id"),
                json!("x/__hub_reasoning__")
            ]
        );
        // Windows keeps them all, repeats included, as its original does
        assert_eq!(
            models(&connect(Mode::Windows, BASE, KEY, &rows).unwrap()).len(),
            14
        );
        // repeated levels: Mac keeps the first of each, Windows keeps them as given
        let twice = json!({"id": "t", "context_window": 10, "max_output_tokens": 5,
                           "reasoning_levels": ["high", "low", "high"]});
        let mac = connect(Mode::Mac, BASE, KEY, std::slice::from_ref(&twice)).unwrap();
        assert_eq!(models(&mac)[0]["reasoningLevels"], json!(["high", "low"]));
        let win = connect(Mode::Windows, BASE, KEY, &[twice]).unwrap();
        assert_eq!(
            models(&win)[0]["reasoningLevels"],
            json!(["high", "low", "high"])
        );
    }

    #[test]
    fn mac_splits_past_fifty_without_truncation() {
        let sizes = |n: usize| -> (Vec<String>, Vec<usize>) {
            let rows: Vec<Value> = (0..n).map(|i| full(&format!("vendor/model-{i}"))).collect();
            let out = connect(Mode::Mac, BASE, KEY, &rows).unwrap();
            let ids: Vec<Value> = models(&out).iter().map(|m| m["id"].clone()).collect();
            assert_eq!(
                ids,
                rows.iter().map(|r| r["id"].clone()).collect::<Vec<_>>()
            );
            (
                out.iter().map(|(k, _)| k.clone()).collect(),
                out.iter()
                    .map(|(_, e)| e["models"].as_array().unwrap().len())
                    .collect(),
            )
        };
        assert_eq!(sizes(1).1, [1]);
        assert_eq!(sizes(50), (vec![ENTRY.to_owned()], vec![50]));
        assert_eq!(sizes(51).1, [50, 1]);
        assert_eq!(
            sizes(101),
            (
                vec![ENTRY.to_owned(), format!("{ENTRY}-2"), format!("{ENTRY}-3")],
                vec![50, 50, 1]
            )
        );
        // past nine entries the order stays numeric, not lexical
        let (keys, _) = sizes(501);
        assert_eq!(keys[9], format!("{ENTRY}-10"));
        assert_eq!(keys[10], format!("{ENTRY}-11"));
        // the count is taken after leaving models out
        let mut rows: Vec<Value> = (0..50).map(|i| full(&format!("m{i}"))).collect();
        rows.insert(10, row("no-limits", json!({})));
        assert_eq!(connect(Mode::Mac, BASE, KEY, &rows).unwrap().len(), 1);
        // Windows never splits
        let many: Vec<Value> = (0..120).map(|i| full(&format!("m{i}"))).collect();
        let win = connect(Mode::Windows, BASE, KEY, &many).unwrap();
        assert_eq!(win.len(), 1);
        assert_eq!(win[0].1["models"].as_array().unwrap().len(), 120);
    }

    #[test]
    fn same_input_same_output_and_inputs_untouched() {
        let rows = vec![full("a"), full("b")];
        let before = rows.clone();
        let a = connect(Mode::Mac, BASE, KEY, &rows).unwrap();
        assert_eq!(rows, before);
        assert_eq!(a, connect(Mode::Mac, BASE, KEY, &rows).unwrap());
        let other = "http://[::1]:4000/agent/minimax-design/v1";
        let b = connect(Mode::Windows, other, "magpie-other", &rows).unwrap();
        assert_eq!(b[0].1["baseUrl"], other);
        assert_eq!(b[0].1["apiKey"], "magpie-other");
    }

    #[test]
    fn refuses_other_routes_and_keys() {
        for base in [
            "http://192.0.2.1:3425/v1",
            "http://localhost:3425/v1",
            "https://127.0.0.1:3425/v1",
            "http://127.0.0.1:0/v1",
            "http://127.0.0.1/v1",
            "http://127.0.0.1:3425",
            "http://127.0.0.1:3425/v1/",
            "http://127.0.0.1:3425/agent/other/v1",
            "http://user@127.0.0.1:3425/v1",
            "http://127.0.0.1:03425/v1",
            "",
        ] {
            for mode in [Mode::Windows, Mode::Mac] {
                assert!(connect(mode, base, KEY, &[full("x")]).is_err(), "{base}");
            }
        }
        for key in ["", "a b", "k\"ey", "密钥", &"k".repeat(65)] {
            assert!(connect(Mode::Windows, BASE, key, &[]).is_err(), "{key}");
        }
        assert!(
            connect(
                Mode::Mac,
                "http://127.0.0.1:3425/agent/minimax-design/v1",
                KEY,
                &[full("x")]
            )
            .is_ok()
        );
    }
}
