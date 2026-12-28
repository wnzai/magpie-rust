//! The Lorca provider the original `@magpie-community/agent-lorca` 0.1.0
//! writes into `~/.lorca/credentials.json` as `custom."custom:magpie"`,
//! built from the rows of `model_catalog`.
use crate::mcp_client::jsonc;
use serde_json::{Map, Value, json};

/// The original's provider key under `custom`.
pub(super) const PROVIDER: &str = "custom:magpie";
/// Members of the provider the original writes, in its order. Each is managed
/// on its own, so a member Lorca or the user adds to the provider stays.
pub(super) const MEMBERS: [&str; 6] =
    ["name", "api", "base_url", "api_key", "models", "created_at"];
/// Lorca's thinking levels for Magpie's efforts; others are dropped, because
/// Lorca discards every custom provider when one has a level it does not know.
const LEVELS: [(&str, &str); 8] = [
    ("none", "off"),
    ("off", "off"),
    ("minimal", "minimal"),
    ("low", "low"),
    ("medium", "medium"),
    ("high", "high"),
    ("xhigh", "xhigh"),
    ("max", "max"),
];
/// Largest integer every JSON reader keeps exactly.
const SAFE_MAX: u64 = (1 << 53) - 1;

/// The provider object, members in the original's order. `models` is always
/// present, empty included: Lorca refuses a custom provider without it.
pub(super) fn provider(base_v1: &str, key: &str, rows: &[Value], created_at: u64) -> Vec<Value> {
    let models: Vec<Value> = rows.iter().filter_map(model).collect();
    vec![
        json!("Magpie"),
        json!("chat-completions"),
        json!(base_v1),
        json!(key),
        Value::Array(models),
        json!(created_at),
    ]
}

fn positive(v: Option<&Value>) -> Option<u64> {
    v?.as_u64().filter(|n| (1..=SAFE_MAX).contains(n))
}

/// The original's model(): id, name, context_window, max_output, images and
/// levels, from a `/v1/models` row as ModelCaps publishes it.
fn model(row: &Value) -> Option<Value> {
    let id = row.get("id")?.as_str().filter(|s| !s.is_empty())?;
    let mut out = Map::new();
    out.insert("id".into(), json!(id));
    if let Some(name) = row
        .get("display_name")
        .or_else(|| row.get("name"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        out.insert("name".into(), json!(name));
    }
    if let Some(c) = ["context_window", "context_length", "max_input_tokens"]
        .iter()
        .find_map(|k| positive(row.get(*k)))
    {
        out.insert("context_window".into(), json!(c));
    }
    if let Some(o) = positive(row.get("max_output_tokens")) {
        out.insert("max_output".into(), json!(o));
    }
    let images = row
        .get("modalities")
        .and_then(|m| m.get("input"))
        .and_then(Value::as_array)
        .is_some_and(|list| list.iter().any(|m| m == "image"));
    out.insert("images".into(), json!(images));
    let efforts: Vec<String> = match row.get("reasoning_levels").and_then(Value::as_array) {
        Some(list) => list
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        None => row
            .get("supported_reasoning_levels")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|l| l.get("effort").and_then(Value::as_str))
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
    };
    let mut levels: Vec<&str> = Vec::new();
    for e in &efforts {
        let e = e.to_ascii_lowercase();
        if let Some((_, l)) = LEVELS.iter().find(|(m, _)| *m == e)
            && !levels.contains(l)
        {
            levels.push(l);
        }
    }
    if !levels.is_empty() {
        out.insert("levels".into(), json!(levels));
    }
    Some(Value::Object(out))
}

/// Whether any object in `text` repeats a key. Lorca's reader is not
/// guaranteed to keep the same member serde_json keeps, so such files are
/// left alone.
pub(super) fn has_duplicate_keys(text: &str) -> bool {
    fn walk(node: &jsonc::JsonNode) -> bool {
        match &node.kind {
            jsonc::JsonKind::Object(members) => {
                let mut seen = std::collections::BTreeSet::new();
                members
                    .iter()
                    .any(|m| !seen.insert(m.key.as_str()) || walk(&m.value))
            }
            jsonc::JsonKind::Array(items) => items.iter().any(walk),
            _ => false,
        }
    }
    jsonc::parse_document(text).is_ok_and(|doc| walk(&doc))
}

fn entry(text: &str) -> Option<Value> {
    let doc: Value = serde_json::from_str(text).ok()?;
    doc.get("custom")?.get(PROVIDER).cloned()
}

/// Whether `text` already has a `custom."custom:magpie"` member.
pub(super) fn taken(text: &str) -> bool {
    !text.trim().is_empty() && entry(text).is_some()
}

/// The created_at connect wrote, kept across refreshes.
pub(super) fn created_at(text: &str) -> Option<u64> {
    positive(entry(text)?.get("created_at"))
}

// A client may reserialize its file or move its default model first.
// Compare complete model objects, with duplicates counted, before aligning
// only the array span. Never rewrite the rest of the user's document.
fn same_models(a: &[Value], b: &[Value]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    fn ordered(rows: &[Value]) -> Vec<&Value> {
        let mut entries: Vec<_> = rows.iter().collect();
        entries.sort_by_key(|m| m.get("id").and_then(Value::as_str));
        entries
    }
    a == b || ordered(a) == ordered(b)
}

pub(super) fn align(applied: &str, current: &str) -> String {
    if applied == current {
        return current.to_owned();
    }
    const PATH: [&str; 3] = ["custom", PROVIDER, "models"];
    let span = |text: &str| -> Option<(usize, usize, Value)> {
        let doc = jsonc::parse_document(text).ok()?;
        let node = doc.get_path(&PATH)?;
        let value: Value = serde_json::from_str(&text[node.span.start..node.span.end]).ok()?;
        Some((node.span.start, node.span.end, value))
    };
    let (Some((a0, a1, want)), Some((c0, c1, have))) = (span(applied), span(current)) else {
        return current.to_owned();
    };
    let (Some(want), Some(have)) = (want.as_array(), have.as_array()) else {
        return current.to_owned();
    };
    if !same_models(want, have) {
        return current.to_owned();
    }
    let mut out = current.to_owned();
    out.replace_range(c0..c1, &applied[a0..a1]);
    out
}

/// Whether the provider in `current` is what connect would write now for
/// `want` (members from [`provider`]), with model order and created_at aside.
pub(super) fn current_matches(current: &str, want: &[Value]) -> bool {
    let Some(have) = entry(current) else {
        return false;
    };
    MEMBERS.iter().zip(want).all(|(k, w)| match *k {
        "created_at" => true,
        "models" => {
            let (Some(h), Some(w)) = (have.get(*k).and_then(Value::as_array), w.as_array()) else {
                return false;
            };
            same_models(h, w)
        }
        _ => have.get(*k) == Some(w),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model_caps::ModelCaps;

    const BASE: &str = "http://127.0.0.1:3425/agent/lorca/v1";

    fn row(id: &str, caps: Value) -> Value {
        let mut row = json!({"id": id, "object": "model", "owned_by": "demo",
            "display_name": format!("{id} (demo)"), "description": "TEST_PRIVATE"});
        if let Some(caps) = ModelCaps::from_row(&caps) {
            caps.publish(&mut row);
        }
        row
    }

    #[test]
    fn maps_rows_like_the_original() {
        let rows = [
            row(
                "demo/a",
                json!({"context": 131072, "output": 8192, "images": true,
                "efforts": ["none", "low", "medium", "high", "xhigh", "max", "ultra"]}),
            ),
            row("demo/b", json!({"images": false, "efforts": ["minimal"]})),
            json!({"id": "demo/c"}),
            json!({"id": ""}),
            json!(null),
            json!({"name": "no id"}),
            json!({"id": "demo/d", "reasoning_levels": ["HIGH", "turbo", "high", "None"]}),
            json!({"id": "demo/e", "supported_reasoning_levels": [{"effort": "low"}],
                   "context_window": 0, "max_output_tokens": -1}),
        ];
        let p = provider(BASE, "magpie-lorca", &rows, 1_794_836_955);
        assert_eq!(
            p,
            vec![
                json!("Magpie"),
                json!("chat-completions"),
                json!(BASE),
                json!("magpie-lorca"),
                json!([
                    {"id":"demo/a","name":"demo/a (demo)","context_window":131072,"max_output":8192,
                     "images":true,"levels":["off","low","medium","high","xhigh","max"]},
                    {"id":"demo/b","name":"demo/b (demo)","images":false,"levels":["minimal"]},
                    {"id":"demo/c","images":false},
                    {"id":"demo/d","images":false,"levels":["high","off"]},
                    {"id":"demo/e","images":false,"levels":["low"]}
                ]),
                json!(1_794_836_955u64),
            ]
        );
        assert!(!format!("{p:?}").contains("TEST_PRIVATE"));
        // an empty catalog keeps the models array
        assert_eq!(provider(BASE, "k", &[], 1)[4], json!([]));
    }

    #[test]
    fn reads_the_existing_entry() {
        let text = "{\"custom\": {\"custom:magpie\": {\"created_at\": 42, \"models\": []}}}";
        assert!(taken(text));
        assert_eq!(created_at(text), Some(42));
        for other in [
            "",
            "{}",
            "{\"custom\": {}}",
            "{\"custom\": {\"custom:other\": {}}}",
        ] {
            assert!(!taken(other), "{other}");
            assert_eq!(created_at(other), None);
        }
        assert_eq!(
            created_at("{\"custom\": {\"custom:magpie\": {\"created_at\": -1}}}"),
            None
        );
    }

    #[test]
    fn aligns_only_a_reordered_model_list() {
        let applied = "{\"custom\": {\"custom:magpie\": {\"models\": [{\"id\": \"a\"}, {\"id\": \"b\"}], \"x\": 1}}}";
        let moved = "{\"custom\": {\"custom:magpie\": {\"models\": [{\"id\":\"b\"},{\"id\":\"a\"}], \"x\": 2}}}";
        assert_eq!(
            align(applied, moved),
            "{\"custom\": {\"custom:magpie\": {\"models\": [{\"id\": \"a\"}, {\"id\": \"b\"}], \"x\": 2}}}"
        );
        for other in [
            "{\"custom\": {\"custom:magpie\": {\"models\": [{\"id\":\"b\"}], \"x\": 2}}}",
            "{\"custom\": {\"custom:magpie\": {\"models\": [{\"id\":\"b\"},{\"id\":\"c\"}]}}}",
            "{\"custom\": {\"custom:magpie\": {\"models\": [{\"id\":\"a\"},{\"id\":\"a\"}]}}}",
            "{\"custom\": {}}",
            "not json",
        ] {
            assert_eq!(align(applied, other), other);
        }
        let want = provider(BASE, "k", &[json!({"id": "a"}), json!({"id": "b"})], 9);
        let mut have = json!({"custom": {"custom:magpie": {
            "name": "Magpie", "api": "chat-completions", "base_url": BASE, "api_key": "k",
            "models": [{"id": "b", "images": false}, {"id": "a", "images": false}], "created_at": 1,
            "note": "mine"}}});
        assert!(current_matches(&have.to_string(), &want));
        have["custom"]["custom:magpie"]["base_url"] = json!("http://127.0.0.1:1/agent/lorca/v1");
        assert!(!current_matches(&have.to_string(), &want));
        assert!(!current_matches("{}", &want));
    }
}
