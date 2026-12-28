//! Reversible edits to a fixed set of keys in a JSON or JSONC agent file.
//! Every other member, comment and sibling stays as written. Errors never
//! contain configuration values.
use crate::mcp_client::jsonc::{self, JsonKind, JsonNode, Span};
use serde_json::Value;

pub(super) type Path = &'static [&'static str];

const CHARS: &str = "unsupported characters or mixed line endings in the agent JSON file";
const PARSE: &str = "the agent JSON file is not a JSON object";
const UNSUPPORTED: &str =
    "unsupported layout for settings magpie-rust manages in the agent JSON file";
const DUPLICATE: &str = "duplicate keys where magpie-rust manages settings in the agent JSON file";
const DRIFT: &str =
    "settings magpie-rust wrote to the agent JSON file changed since connect; restore them by hand";
const STATE: &str = "saved agent JSON state is inconsistent";

#[derive(Clone, Copy, PartialEq)]
struct Form {
    bom: bool,
    crlf: bool,
}

/// Sets each path to its value and returns the new text. Refuses any file
/// that [`restore`] could not return byte for byte.
pub(super) fn edit(
    input: &str,
    paths: &[&[&str]],
    values: &[Value],
) -> Result<String, &'static str> {
    debug_assert_eq!(paths.len(), values.len());
    let (text, form) = normalize(input)?;
    if !text.trim().is_empty() {
        let doc = parse(&text)?;
        for path in paths {
            locate(&doc, path)?;
        }
    }
    let mut out = text;
    for (path, value) in paths.iter().zip(values) {
        out = jsonc::set_path(&out, path, value).map_err(|_| UNSUPPORTED)?;
    }
    let applied = denormalize(out, form);
    if rebuild(input, &applied, &applied, paths).ok().as_deref() != Some(input) {
        return Err(UNSUPPORTED);
    }
    Ok(applied)
}

/// Puts the managed paths in `current` back as they were in `original`,
/// where `applied` is what [`edit`] wrote. An unchanged file comes back byte
/// for byte; other changes made since are kept. A managed value whose text
/// changed in any way, comments inside it included, refuses the restore.
pub(super) fn restore(
    original: &str,
    applied: &str,
    current: &str,
    paths: &[&[&str]],
) -> Result<String, &'static str> {
    if rebuild(original, applied, applied, paths).map_err(|_| STATE)? != original {
        return Err(STATE);
    }
    if current == applied {
        return Ok(original.to_owned());
    }
    rebuild(original, applied, current, paths)
}

fn rebuild(
    original: &str,
    applied: &str,
    current: &str,
    paths: &[&[&str]],
) -> Result<String, &'static str> {
    let (orig, _) = normalize(original).map_err(|_| STATE)?;
    let (app, _) = normalize(applied).map_err(|_| STATE)?;
    let (cur, form) = normalize(current)?;
    let orig_doc = if orig.trim().is_empty() {
        None
    } else {
        Some(parse(&orig).map_err(|_| STATE)?)
    };
    let app_doc = parse(&app).map_err(|_| STATE)?;
    if cur.trim().is_empty() {
        return Err(DRIFT);
    }
    let cur_doc = parse(&cur).map_err(|e| if e == PARSE { DRIFT } else { e })?;
    for path in paths {
        let wrote = locate(&app_doc, path).map_err(|_| STATE)?.ok_or(STATE)?;
        let now = locate(&cur_doc, path).map_err(|_| DRIFT)?.ok_or(DRIFT)?;
        if app[wrote.start..wrote.end] != cur[now.start..now.end] {
            return Err(DRIFT);
        }
    }
    let mut out = cur;
    for path in paths.iter().rev() {
        let doc = parse(&out)?;
        let span = locate(&doc, path)?.ok_or(DRIFT)?;
        let was = match &orig_doc {
            Some(d) => locate(d, path).map_err(|_| STATE)?,
            None => None,
        };
        match was {
            Some(old) => out.replace_range(span.start..span.end, &orig[old.start..old.end]),
            None => {
                // Keep each enclosing object the original already had.
                let kept = (1..path.len())
                    .take_while(|&i| {
                        orig_doc
                            .as_ref()
                            .and_then(|d| d.get_path(&path[..i]))
                            .is_some()
                    })
                    .count();
                out = jsonc::remove_path_keeping_depth(&out, path, kept)
                    .map_err(|_| UNSUPPORTED)?
                    .ok_or(DRIFT)?;
            }
        }
    }
    // A file that did not exist, or held only blanks, comes back that way.
    if orig.trim().is_empty()
        && jsonc::has_no_user_content(&out)
        && jsonc::parse_value(&out).is_ok_and(|v| v == Value::Object(Default::default()))
    {
        out = orig;
    }
    Ok(denormalize(out, form))
}

/// The span of the value at `path`. Every object on the way must be an
/// object with that key at most once.
fn locate(doc: &JsonNode, path: &[&str]) -> Result<Option<Span>, &'static str> {
    let mut cur = doc;
    for (depth, key) in path.iter().enumerate() {
        let JsonKind::Object(members) = &cur.kind else {
            return Err(UNSUPPORTED);
        };
        let mut found = members.iter().filter(|m| m.key == *key);
        let Some(member) = found.next() else {
            return Ok(None);
        };
        if found.next().is_some() {
            return Err(DUPLICATE);
        }
        if depth + 1 < path.len() && !matches!(member.value.kind, JsonKind::Object(_)) {
            return Err(UNSUPPORTED);
        }
        cur = &member.value;
    }
    Ok(Some(cur.span))
}

fn parse(text: &str) -> Result<JsonNode, &'static str> {
    let doc = jsonc::parse_document(text).map_err(|_| PARSE)?;
    if !matches!(doc.kind, JsonKind::Object(_)) {
        return Err(PARSE);
    }
    Ok(doc)
}

/// Strips a byte order mark and converts uniform CRLF to LF. Lone carriage
/// returns and mixed endings are refused.
fn normalize(input: &str) -> Result<(String, Form), &'static str> {
    let (bom, body) = match input.strip_prefix('\u{feff}') {
        Some(rest) => (true, rest),
        None => (false, input),
    };
    if body.contains(['\u{feff}', '\u{2028}', '\u{2029}']) {
        return Err(CHARS);
    }
    let crlf = body.matches("\r\n").count();
    if body.matches('\r').count() != crlf || (crlf > 0 && body.matches('\n').count() != crlf) {
        return Err(CHARS);
    }
    let text = if crlf > 0 {
        body.replace("\r\n", "\n")
    } else {
        body.to_owned()
    };
    Ok((
        text,
        Form {
            bom,
            crlf: crlf > 0,
        },
    ))
}

fn denormalize(text: String, form: Form) -> String {
    let text = if form.crlf {
        text.replace('\n', "\r\n")
    } else {
        text
    };
    if form.bom {
        format!("\u{feff}{text}")
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const OCR: [Path; 3] = [&["provider"], &["custom_providers", "magpie"], &["model"]];

    fn ocr_values() -> Vec<Value> {
        vec![
            json!("magpie"),
            json!({"url":"http://127.0.0.1:8787","protocol":"anthropic","api_key":"magpie-rust-local"}),
            json!("demo/alpha"),
        ]
    }

    fn wire(input: &str) -> Result<String, &'static str> {
        edit(input, &OCR, &ocr_values())
    }

    const MINE: &str = r#"{
  // my review settings
  "provider": "openai",
  "model": "gpt-5", /* main */
  "custom_providers": {
    "corp": { "url": "https://corp.example", "protocol": "openai", "api_key": "FAKE_CORP" }
  },
  "effort": "high",
  "language": "zh"
}
"#;

    #[test]
    fn nested_siblings_and_comments_survive_and_restore_exactly() {
        let applied = wire(MINE).unwrap();
        let doc = jsonc::parse_value(&applied).unwrap();
        assert_eq!(doc["provider"], "magpie");
        assert_eq!(doc["model"], "demo/alpha");
        assert_eq!(doc["custom_providers"]["magpie"]["protocol"], "anthropic");
        assert_eq!(doc["custom_providers"]["corp"]["api_key"], "FAKE_CORP");
        assert_eq!(doc["effort"], "high");
        assert!(applied.contains("// my review settings") && applied.contains("/* main */"));
        assert_eq!(restore(MINE, &applied, &applied, &OCR).unwrap(), MINE);
    }

    #[test]
    fn layouts_round_trip() {
        for original in [
            "",
            "\n",
            "{}",
            "{}\n",
            "{\n}\n",
            "{ \"language\": \"en\" }",
            "{\"provider\":\"x\",\"custom_providers\":{}}",
            "{\r\n  \"provider\": \"x\",\r\n  \"custom_providers\": {\"a\": {\"url\": \"u\"}}\r\n}\r\n",
            "\u{feff}{\"model\": \"m\"}\n",
            "{\n  \"custom_providers\": {\n    // keep this note\n    \"magpie\": { /* old */ \"url\": \"http://old\" }\n  }\n}\n",
            "{\"model\": 7, \"provider\": null,}\n",
        ] {
            let applied = wire(original).unwrap_or_else(|e| panic!("{original:?}: {e}"));
            assert_eq!(
                restore(original, &applied, &applied, &OCR).unwrap(),
                original,
                "{original:?}"
            );
            if original.contains("\r\n") {
                assert_eq!(
                    applied.matches('\n').count(),
                    applied.matches("\r\n").count()
                );
            }
        }
    }

    #[test]
    fn later_unrelated_edits_are_kept() {
        let applied = wire(MINE).unwrap();
        let current = applied
            .replace(
                "\"language\": \"zh\"",
                "\"language\": \"en\",\n  \"max_tokens\": 4096",
            )
            .replace(
                "\"corp\": {",
                "\"other\": { \"url\": \"https://o\" },\n    \"corp\": {",
            );
        let restored = restore(MINE, &applied, &current, &OCR).unwrap();
        let doc = jsonc::parse_value(&restored).unwrap();
        assert_eq!(doc["provider"], "openai");
        assert_eq!(doc["model"], "gpt-5");
        assert_eq!(doc["language"], "en");
        assert_eq!(doc["max_tokens"], 4096);
        assert_eq!(doc["custom_providers"]["other"]["url"], "https://o");
        assert!(doc["custom_providers"].get("magpie").is_none());
        // a provider table edit created is pruned only when nothing else is left in it
        let applied = wire("{}").unwrap();
        let mut current = jsonc::set_path(
            &applied,
            &["custom_providers", "mine"],
            &json!({"url": "https://m"}),
        )
        .unwrap();
        let restored = restore("{}", &applied, &current, &OCR).unwrap();
        assert_eq!(
            jsonc::parse_value(&restored).unwrap(),
            json!({"custom_providers": {"mine": {"url": "https://m"}}})
        );
        current = applied.clone();
        assert_eq!(restore("{}", &applied, &current, &OCR).unwrap(), "{}");
    }

    #[test]
    fn any_change_to_a_managed_value_refuses() {
        let applied = wire(MINE).unwrap();
        for changed in [
            applied.replace("\"anthropic\"", "\"openai\""),
            applied.replace("\"magpie-rust-local\"", "\"FAKE_HAND\""),
            applied.replace("\"protocol\":", "/* mine */ \"protocol\":"),
            applied.replace("\"demo/alpha\"", "\"demo/beta\""),
            applied.replace("\"provider\": \"magpie\",", ""),
            applied.replace(
                "\"provider\": \"magpie\",",
                "\"provider\": \"magpie\", \"provider\": \"magpie\",",
            ),
            "[]".to_owned(),
            String::new(),
        ] {
            let err = restore(MINE, &applied, &changed, &OCR).unwrap_err();
            assert!(matches!(err, DRIFT | DUPLICATE), "{err}");
            assert!(!err.contains("FAKE"));
        }
    }

    #[test]
    fn unsupported_files_are_refused() {
        for input in [
            "[]",
            "\"x\"",
            "// only a comment\n",
            "{\"custom_providers\": []}",
            "{\"custom_providers\": \"magpie\"}",
            "{\"model\": 1, \"model\": 2}",
            "{\"custom_providers\": {\"magpie\": {}, \"magpie\": {}}}",
            "{\"a\": 1",
        ] {
            assert!(wire(input).is_err(), "{input:?}");
        }
        for input in ["{\r\n\"a\": 1\n}", "{\"a\": 1}\r", "{\"a\": \"\u{2028}\"}"] {
            assert_eq!(wire(input), Err(CHARS), "{input:?}");
        }
        assert_eq!(restore("x", "{}", "{}", &OCR), Err(STATE));
        let applied = wire(MINE).unwrap();
        assert_eq!(restore("{}\n", &applied, &applied, &OCR), Err(STATE));
    }
}
