//! The `magpie` mode the original `@magpie-community/agent-wave` 0.1.1
//! writes into `~/.config/waveterm/waveai.json`, in the original's member order.
use super::catalog_rows as rows;
use super::ordered::Node;
use serde_json::{Value, json};

/// The mode key under the top level of waveai.json.
pub(super) const MODE: &str = "magpie";

/// Wave's thinking levels are low, medium and high. Take the first of
/// medium, high, low that the model offers, or none.
fn thinking(row: &Value) -> Option<&'static str> {
    let efforts = rows::efforts(row);
    ["medium", "high", "low"]
        .into_iter()
        .find(|l| efforts.iter().any(|e| e == l))
}

/// The original's mode for `row`, served at `base_v1` with `key`.
pub(super) fn mode(base_v1: &str, key: &str, row: &Value) -> Node {
    let id = rows::id(row).unwrap_or_default();
    let name = rows::name(row).unwrap_or(id);
    let caps = if rows::images(row) {
        json!(["tools", "images"])
    } else {
        json!(["tools"])
    };
    let mut m = Node::map();
    m.set(
        "display:name",
        json!(if name.is_empty() {
            "Magpie".to_owned()
        } else {
            format!("Magpie · {name}")
        }),
    );
    m.set("display:order", json!(1));
    m.set("display:icon", json!("crow"));
    m.set("ai:model", json!(id));
    m.set("ai:endpoint", json!(format!("{base_v1}/chat/completions")));
    m.set("ai:apitype", json!("openai-chat"));
    m.set("ai:apitoken", json!(key));
    m.set("ai:capabilities", caps);
    if let Some(level) = thinking(row) {
        m.set("ai:thinkinglevel", json!(level));
    }
    m
}

/// The base URL a written mode's endpoint names.
pub(super) fn base_of(mode: &Value) -> Option<&str> {
    mode.get("ai:endpoint")?
        .as_str()?
        .strip_suffix("/chat/completions")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model_caps::ModelCaps;

    #[test]
    fn writes_the_original_mode() {
        let mut row = json!({"id": "demo/alpha", "display_name": "alpha (demo)",
            "description": "TEST_PRIVATE"});
        ModelCaps::from_row(&json!({"images": true, "efforts": ["low", "high", "max"]}))
            .unwrap()
            .publish(&mut row);
        let m = mode("http://127.0.0.1:1/agent/wave/v1", "magpie-wave", &row);
        let text = serde_json::to_string(&m).unwrap();
        assert_eq!(
            text,
            concat!(
                r#"{"display:name":"Magpie · alpha (demo)","display:order":1,"display:icon":"crow","#,
                r#""ai:model":"demo/alpha","ai:endpoint":"http://127.0.0.1:1/agent/wave/v1/chat/completions","#,
                r#""ai:apitype":"openai-chat","ai:apitoken":"magpie-wave","#,
                r#""ai:capabilities":["tools","images"],"ai:thinkinglevel":"high"}"#
            )
        );
        assert_eq!(
            base_of(&m.value()),
            Some("http://127.0.0.1:1/agent/wave/v1")
        );
        // No name, no images, no level Wave knows.
        let plain = mode(
            "b",
            "k",
            &json!({"id": "demo/b", "reasoning_levels": ["max"]}),
        )
        .value();
        assert_eq!(plain["display:name"], "Magpie · demo/b");
        assert_eq!(plain["ai:capabilities"], json!(["tools"]));
        assert!(plain.get("ai:thinkinglevel").is_none());
        let mid = mode(
            "b",
            "k",
            &json!({"id": "x", "reasoning_levels": ["low", "medium"]}),
        );
        assert_eq!(mid.value()["ai:thinkinglevel"], "medium");
    }
}
