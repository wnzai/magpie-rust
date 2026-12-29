//! The provider the original `@magpie-community/agent-kilo` 0.1.0 writes
//! into `~/.config/kilo/kilo.jsonc` as `provider.magpie`, built from the
//! rows of `model_catalog`, in the original's member order.
use super::catalog_rows as rows;
use super::ordered::Node;
use serde_json::{Value, json};

/// Kilo lists variants in key order, weakest first; unknown levels go last.
const ORDER: [&str; 8] = [
    "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
];

fn rank(effort: &str) -> usize {
    ORDER
        .iter()
        .position(|o| *o == effort)
        .unwrap_or(ORDER.len())
}

/// The original's catalog entry for one model.
fn entry(row: &Value) -> Node {
    let mut e = Node::map();
    e.set("name", json!(rows::name(row).or(rows::id(row))));
    e.set("tool_call", json!(true));
    if rows::images(row) {
        e.set("attachment", json!(true));
        let mut m = Node::map();
        m.set("input", json!(["text", "image"]));
        m.set("output", json!(["text"]));
        e.set("modalities", m);
    }
    if let Some(context) = rows::context(row) {
        let mut l = Node::map();
        l.set("context", json!(context));
        l.set("output", json!(rows::output(row).unwrap_or(0)));
        e.set("limit", l);
    }
    // Unique in first-seen order, then a stable sort by strength.
    let mut levels: Vec<String> = Vec::new();
    for level in rows::efforts(row) {
        if !levels.contains(&level) {
            levels.push(level);
        }
    }
    levels.sort_by_key(|l| rank(l));
    // An empty set keeps Kilo from inventing reasoning levels.
    let mut variants = Node::map();
    for level in levels {
        let mut v = Node::map();
        v.set("reasoningEffort", json!(level));
        variants.set(&level, v);
    }
    e.set("variants", variants);
    e
}

/// `provider.magpie`: every model the gateway offers Kilo, in catalog order.
pub(super) fn provider(base_v1: &str, key: &str, catalog: &[Value]) -> Node {
    let mut models = Node::map();
    for row in catalog {
        if let Some(id) = rows::id(row) {
            models.set(id, entry(row));
        }
    }
    let mut options = Node::map();
    options.set("baseURL", json!(base_v1));
    options.set("apiKey", json!(key));
    let mut p = Node::map();
    p.set("name", json!("magpie"));
    p.set("npm", json!("@ai-sdk/openai-compatible"));
    p.set("options", options);
    p.set("models", models);
    p
}

/// Number of models a provider value declares.
pub(super) fn count(provider: &Node) -> usize {
    provider.value()["models"]
        .as_object()
        .map_or(0, serde_json::Map::len)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model_caps::ModelCaps;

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
        let catalog = [
            row(
                "demo/z",
                json!({"context": 131072, "output": 8192, "images": true,
                       "efforts": ["max", "turbo", "low", "high", "low", "none"]}),
            ),
            row("demo/a", json!({"images": false})),
            json!({"id": "demo/m", "context_window": 0, "max_output_tokens": 5}),
            json!({"id": ""}),
            json!(null),
        ];
        let p = provider("http://127.0.0.1:1/agent/kilo/v1", "magpie-kilo", &catalog);
        let text = serde_json::to_string(&p).unwrap();
        assert_eq!(
            text,
            concat!(
                r#"{"name":"magpie","npm":"@ai-sdk/openai-compatible","#,
                r#""options":{"baseURL":"http://127.0.0.1:1/agent/kilo/v1","apiKey":"magpie-kilo"},"#,
                r#""models":{"demo/z":{"name":"demo/z (demo)","tool_call":true,"attachment":true,"#,
                r#""modalities":{"input":["text","image"],"output":["text"]},"#,
                r#""limit":{"context":131072,"output":8192},"#,
                r#""variants":{"none":{"reasoningEffort":"none"},"low":{"reasoningEffort":"low"},"#,
                r#""high":{"reasoningEffort":"high"},"max":{"reasoningEffort":"max"}}},"#,
                r#""demo/a":{"name":"demo/a (demo)","tool_call":true,"variants":{}},"#,
                r#""demo/m":{"name":"demo/m","tool_call":true,"variants":{}}}}"#
            )
        );
        assert!(!text.contains("TEST_PRIVATE"));
        assert_eq!(count(&p), 3);
        // A level outside the known order goes last, as in the original.
        let raw = json!({"id": "r", "reasoning_levels": ["turbo", "high", "minimal"]});
        let v = provider("b", "k", &[raw]);
        let order: Vec<String> = serde_json::to_value(&v).unwrap()["models"]["r"]["variants"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        assert_eq!(order.len(), 3);
        assert!(serde_json::to_string(&v).unwrap().contains(
            r#""variants":{"minimal":{"reasoningEffort":"minimal"},"high":{"reasoningEffort":"high"},"turbo":{"reasoningEffort":"turbo"}}"#
        ));
        assert_eq!(count(&provider("x", "k", &[])), 0);
    }
}
