//! JSON objects written in the original package's member order.
//! serde_json here sorts keys; Kilo lists variants in key order, so the
//! managed value's text is spliced in after the shared editor placed it.
use crate::mcp_client::jsonc;
use serde::ser::{Serialize, SerializeMap, Serializer};
use serde_json::Value;

/// An object in insertion order, or a plain value.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Node {
    Map(Vec<(String, Node)>),
    Leaf(Value),
}

impl Node {
    pub(super) fn map() -> Self {
        Self::Map(Vec::new())
    }
    /// Sets `key`, keeping the position of an existing key as JavaScript does.
    pub(super) fn set(&mut self, key: &str, value: impl Into<Node>) {
        if let Self::Map(members) = self {
            let value = value.into();
            match members.iter_mut().find(|(k, _)| k == key) {
                Some((_, v)) => *v = value,
                None => members.push((key.to_owned(), value)),
            }
        }
    }
    /// The same data as an unordered value, for comparisons.
    pub(super) fn value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

impl From<Value> for Node {
    fn from(v: Value) -> Self {
        Self::Leaf(v)
    }
}

impl Serialize for Node {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Leaf(v) => v.serialize(s),
            Self::Map(members) => {
                let mut m = s.serialize_map(Some(members.len()))?;
                for (k, v) in members {
                    m.serialize_entry(k, v)?;
                }
                m.end()
            }
        }
    }
}

/// Replaces the value at `path` in `text` with `node`, pretty-printed in
/// member order and indented like the line that holds its key.
pub(super) fn splice(text: &str, path: &[&str], node: &Node) -> Result<String, &'static str> {
    const LAYOUT: &str =
        "unsupported layout for settings magpie-rust manages in the agent JSON file";
    let (bom, body) = match text.strip_prefix('\u{feff}') {
        Some(rest) => ("\u{feff}", rest),
        None => ("", text),
    };
    let doc = jsonc::parse_document(body).map_err(|_| LAYOUT)?;
    let span = doc.get_path(path).ok_or(LAYOUT)?.span;
    let line = body[..span.start].rfind('\n').map_or(0, |i| i + 1);
    let base: String = body[line..span.start]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect();
    let unit = indent_unit(body);
    let mut buf = Vec::new();
    let fmt = serde_json::ser::PrettyFormatter::with_indent(unit.as_bytes());
    node.serialize(&mut serde_json::Serializer::with_formatter(&mut buf, fmt))
        .map_err(|_| LAYOUT)?;
    let pretty = String::from_utf8(buf).map_err(|_| LAYOUT)?;
    let newline = if body.contains("\r\n") { "\r\n" } else { "\n" };
    let rendered = pretty.replace('\n', &format!("{newline}{base}"));
    let mut out = String::with_capacity(body.len() + rendered.len());
    out.push_str(bom);
    out.push_str(&body[..span.start]);
    out.push_str(&rendered);
    out.push_str(&body[span.end..]);
    Ok(out)
}

/// `current` with each managed value that still holds the same data as in
/// `applied`, but was reformatted (by the agent rewriting its file), put
/// back in the text `applied` used. Values with comments, or changed data,
/// stay as they are so the shared restore sees the drift.
pub(super) fn align(applied: &str, current: &str, paths: &[&[&str]]) -> String {
    if applied == current {
        return current.to_owned();
    }
    let mut out = current.to_owned();
    for path in paths {
        let span = |text: &str| -> Option<(usize, usize, Value)> {
            let doc = jsonc::parse_document(text).ok()?;
            let node = doc.get_path(path)?;
            let raw = &text[node.span.start..node.span.end];
            if jsonc::has_comments(raw) {
                return None;
            }
            Some((node.span.start, node.span.end, node.to_value().ok()?))
        };
        let (Some((a0, a1, want)), Some((c0, c1, have))) = (span(applied), span(&out)) else {
            continue;
        };
        if want == have && applied[a0..a1] != out[c0..c1] {
            out.replace_range(c0..c1, &applied[a0..a1]);
        }
    }
    out
}

/// The file's indentation step: the leading blanks of its first indented
/// line, or two spaces.
fn indent_unit(text: &str) -> String {
    text.lines()
        .map(|l| {
            l.chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect::<String>()
        })
        .find(|i| !i.is_empty())
        .unwrap_or_else(|| "  ".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keeps_member_order_and_indentation() {
        let mut n = Node::map();
        n.set("zeta", json!(1));
        n.set("alpha", json!([1, 2]));
        n.set("zeta", json!(2));
        assert_eq!(n.value(), json!({"alpha": [1, 2], "zeta": 2}));
        let text = "{\n    \"a\": {\n        \"b\": \"x\"\n    }\n}\n";
        let out = splice(text, &["a", "b"], &n).unwrap();
        assert_eq!(
            out,
            "{\n    \"a\": {\n        \"b\": {\n            \"zeta\": 2,\n            \"alpha\": [\n                1,\n                2\n            ]\n        }\n    }\n}\n"
        );
        let crlf = "\u{feff}{\r\n\t\"b\": 0\r\n}\r\n";
        let out = splice(crlf, &["b"], &n).unwrap();
        assert_eq!(
            out,
            "\u{feff}{\r\n\t\"b\": {\r\n\t\t\"zeta\": 2,\r\n\t\t\"alpha\": [\r\n\t\t\t1,\r\n\t\t\t2\r\n\t\t]\r\n\t}\r\n}\r\n"
        );
        assert!(splice(text, &["missing"], &n).is_err());
    }

    #[test]
    fn aligns_only_reformatted_equal_values() {
        let applied = "{\n  \"m\": {\n    \"a\": 1,\n    \"b\": [2]\n  },\n  \"x\": 1\n}\n";
        let compact = "{\"m\":{\"b\":[2],\"a\":1},\"x\":2}";
        assert_eq!(
            align(applied, compact, &[&["m"]]),
            "{\"m\":{\n    \"a\": 1,\n    \"b\": [2]\n  },\"x\":2}"
        );
        for other in [
            "{\"m\":{\"a\":1,\"b\":[3]}}",
            "{\"m\":{\"a\":1, /* mine */ \"b\":[2]}}",
            "{\"x\":1}",
            "not json",
        ] {
            assert_eq!(align(applied, other, &[&["m"]]), other);
        }
    }
}
