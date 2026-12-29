//! Fields the original agent packages read from a Magpie model, taken from
//! a `/v1/models` row as `model_catalog` and ModelCaps publish it.
use serde_json::Value;

/// Largest integer every JSON reader keeps exactly.
const SAFE_MAX: u64 = (1 << 53) - 1;

pub(super) fn id(row: &Value) -> Option<&str> {
    row.get("id")?.as_str().filter(|s| !s.is_empty())
}

/// The display name, or None to fall back on the id.
pub(super) fn name(row: &Value) -> Option<&str> {
    row.get("display_name")
        .or_else(|| row.get("name"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

fn positive(v: Option<&Value>) -> Option<u64> {
    v?.as_u64().filter(|n| (1..=SAFE_MAX).contains(n))
}

pub(super) fn context(row: &Value) -> Option<u64> {
    ["context_window", "context_length", "max_input_tokens"]
        .iter()
        .find_map(|k| positive(row.get(*k)))
}

pub(super) fn output(row: &Value) -> Option<u64> {
    positive(row.get("max_output_tokens"))
}

pub(super) fn images(row: &Value) -> bool {
    row.get("modalities")
        .and_then(|m| m.get("input"))
        .and_then(Value::as_array)
        .is_some_and(|list| list.iter().any(|m| m == "image"))
}

/// The model's reasoning efforts as published, in their order.
pub(super) fn efforts(row: &Value) -> Vec<String> {
    match row.get("reasoning_levels").and_then(Value::as_array) {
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
    }
}

/// The row `rows` offers for `model`, if any.
pub(super) fn find<'a>(rows: &'a [Value], model: &str) -> Option<&'a Value> {
    rows.iter().find(|r| id(r) == Some(model))
}
