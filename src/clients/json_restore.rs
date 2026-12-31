//! Restoring Claude Code, Gemini and OpenCode configuration after it changed since connect.
//!
//! `original` is the backup, `installed` is what connect wrote (rebuilt and
//! checked against the marker's digest by the caller) and `current` is the
//! file now. Managed paths must still hold what connect wrote; they go back
//! to the original value or are removed. Every other member keeps its
//! current text, except a part unchanged since connect, which gets the
//! original's exact text back so numbers serde_json could not keep survive.
//! Errors name keys, never values.
use crate::mcp_client::jsonc::{self, JsonKind, JsonNode};
use serde_json::Value;

/// Paths connect may set, merge or remove. NO_PROXY, no_proxy and
/// modelPicker.options are managed whole: any later change is a conflict.
const MANAGED: [&[&str]; 9] = [
    &["env", "ANTHROPIC_BASE_URL"],
    &["env", "NO_PROXY"],
    &["env", "no_proxy"],
    &["env", "ANTHROPIC_MODEL"],
    &["env", "CLAUDE_CODE_ENABLE_GATEWAY_MODEL_DISCOVERY"],
    &["env", "ANTHROPIC_AUTH_TOKEN"],
    &["env", "CLAUDE_CODE_MAX_CONTEXT_TOKENS"],
    &["apiKeyHelper"],
    &["modelPicker", "options"],
];
/// Containers connect creates when missing.
const CONTAINERS: [&str; 2] = ["env", "modelPicker"];

#[derive(Debug, PartialEq)]
pub(super) enum Restored {
    /// Write these bytes.
    Write(Vec<u8>),
    /// The file did not exist before connect and holds nothing else now.
    Remove,
}

struct Doc {
    text: String,
    root: JsonNode,
}

struct Settings<'a> {
    paths: Vec<&'a [&'a str]>,
    containers: &'static [&'static str],
    jsonc: bool,
    allow_trailing_commas: bool,
    claude: bool,
}

impl<'a> Settings<'a> {
    fn for_client(name: &str, model_path: &'a [&'a str]) -> Self {
        let mut paths: Vec<&[&str]> = Vec::new();
        let containers: &'static [&'static str] = match name {
            "claude" => {
                paths.extend(MANAGED);
                &CONTAINERS
            }
            "gemini" => {
                paths.push(&["security", "auth", "selectedType"]);
                paths.push(&["model", "name"]);
                &["security", "model"]
            }
            "opencode" => {
                paths.push(&["provider", "openai", "options", "baseURL"]);
                paths.push(&["provider", "anthropic", "options", "baseURL"]);
                if !model_path.is_empty() {
                    paths.push(&["provider", "magpie-rust", "name"]);
                    paths.push(&["provider", "magpie-rust", "npm"]);
                    paths.push(&["provider", "magpie-rust", "options", "baseURL"]);
                    paths.push(&["provider", "magpie-rust", "options", "apiKey"]);
                    paths.push(model_path);
                    paths.push(&["model"]);
                }
                &["provider"]
            }
            _ => unreachable!(),
        };
        Self {
            paths,
            containers,
            jsonc: matches!(name, "opencode" | "gemini"),
            allow_trailing_commas: name == "opencode",
            claude: name == "claude",
        }
    }

    fn parse(&self, bytes: &[u8], what: &str) -> Result<Doc, String> {
        let bad = || format!("{what} is not a plain JSON object without repeated keys");
        let text = std::str::from_utf8(bytes).map_err(|_| bad())?;
        // Claude Code accepts strict JSON only. Gemini strips comments and then
        // calls JSON.parse, so comments are supported but trailing commas are
        // not. OpenCode accepts comments, trailing commas and a UTF-8 BOM.
        if !self.jsonc {
            serde_json::from_str::<serde::de::IgnoredAny>(text).map_err(|err| {
                format!(
                    "{what} is not valid JSON (plain JSON required), so this client cannot read it (line {}, column {}). Remove // or /* */ comments and trailing commas, then try again",
                    err.line(),
                    err.column()
                )
            })?;
        } else if !self.allow_trailing_commas
            && let Some(offset) = jsonc::trailing_comma_offset(text)
        {
            let (line, column) = text[..offset].chars().fold((1, 1), |(line, column), ch| {
                if ch == '\n' {
                    (line + 1, 1)
                } else {
                    (line, column + 1)
                }
            });
            return Err(format!(
                "{what} contains an unsupported trailing comma (line {line}, column {column}); Gemini CLI accepts comments but requires valid JSON commas"
            ));
        }
        // The parser returns byte offsets into the original document.
        let padded;
        if !self.allow_trailing_commas && text.starts_with('\u{feff}') {
            return Err(format!(
                "{what} starts with an unsupported UTF-8 BOM (line 1, column 1); Gemini CLI cannot read this file"
            ));
        }
        let input = if self.jsonc
            && self.allow_trailing_commas
            && let Some(body) = text.strip_prefix('\u{feff}')
        {
            padded = format!("   {body}");
            &padded
        } else {
            text
        };
        let root = jsonc::parse_document(input).map_err(|_| bad())?;
        if !matches!(root.kind, JsonKind::Object(_)) || repeats(&root) {
            return Err(bad());
        }
        Ok(Doc {
            text: text.to_owned(),
            root,
        })
    }
}

fn repeats(node: &JsonNode) -> bool {
    match &node.kind {
        JsonKind::Object(members) => {
            let mut seen = std::collections::BTreeSet::new();
            members
                .iter()
                .any(|m| !seen.insert(m.key.as_str()) || repeats(&m.value))
        }
        JsonKind::Array(items) => items.iter().any(repeats),
        _ => false,
    }
}

fn value(doc: Option<&Doc>, path: &[&str]) -> Result<Option<Value>, String> {
    let Some(doc) = doc else {
        return Ok(None);
    };
    // A non-object on the way is a structure change, reported by the caller.
    let mut cur = &doc.root;
    for key in path {
        let JsonKind::Object(members) = &cur.kind else {
            return Err(format!("{} has an unexpected structure", path.join(".")));
        };
        match members.iter().find(|m| m.key == *key) {
            Some(m) => cur = &m.value,
            None => return Ok(None),
        }
    }
    cur.to_value().map(Some)
}

fn raw<'a>(doc: &'a Doc, path: &[&str]) -> Option<&'a str> {
    let node = doc.root.get_path(path)?;
    Some(&doc.text[node.span.start..node.span.end])
}

fn is_managed(path: &[&str]) -> bool {
    MANAGED.contains(&path)
}

// Apply only the gateway fields. Serializing the entire document can silently
// round an unrelated integer, even if the backup later restores its digits.
fn model_path(target: Option<&str>) -> Vec<&str> {
    match target {
        Some(id) => vec!["provider", "magpie-rust", "models", id],
        None => Vec::new(),
    }
}
pub(super) fn wire_settings(
    name: &str,
    target: Option<&str>,
    original: &[u8],
    generated: &[u8],
) -> Result<Vec<u8>, String> {
    let model = model_path(target);
    let spec = Settings::for_client(name, &model);
    let orig = spec.parse(original, "client configuration")?;
    let desired = spec.parse(generated, "generated settings")?;
    let mut text = orig.text.clone();
    for &path in &spec.paths {
        let next = value(Some(&desired), path)?;
        if value(Some(&orig), path)? == next {
            continue;
        }
        let err = "cannot safely update client settings";
        text = match next {
            Some(v) => jsonc::set_path(&text, path, &v).map_err(|_| err)?,
            None => jsonc::remove_path_keeping_depth(&text, path, 0)
                .map_err(|_| err)?
                .ok_or(err)?,
        };
    }
    let result = spec.parse(text.as_bytes(), "updated settings")?;
    if result.root.to_value()? != desired.root.to_value()? {
        return Err("Client settings did not round-trip".into());
    }
    Ok(text.into_bytes())
}

/// Change only the managed values that differ between the verified old and
/// new bindings. In particular, do not serialize unrelated JSON/JSONC text.
pub(super) fn rewire_settings(
    name: &str,
    target: Option<&str>,
    installed: &[u8],
    replacement: &[u8],
    current: &[u8],
) -> Result<Vec<u8>, String> {
    let model = model_path(target);
    let spec = Settings::for_client(name, &model);
    let old = spec.parse(installed, "recorded settings")?;
    let new = spec.parse(replacement, "new settings")?;
    let current = spec.parse(current, "current settings")?;
    let mut spans = Vec::new();
    for path in &spec.paths {
        let before = value(Some(&old), path)?;
        let after = value(Some(&new), path)?;
        if before == after {
            continue;
        }
        if value(Some(&current), path)? != before {
            return Err(format!("{} changed since connect", path.join(".")));
        }
        let node = current
            .root
            .get_path(path)
            .ok_or("managed settings changed")?;
        let next = raw(&new, path).ok_or("cannot replace managed settings")?;
        spans.push((node.span.start, node.span.end, next));
    }
    spans.sort_by_key(|span| span.0);
    let mut text = current.text;
    for (start, end, replacement) in spans.into_iter().rev() {
        text.replace_range(start..end, replacement);
    }
    spec.parse(text.as_bytes(), "rewired settings")?;
    Ok(text.into_bytes())
}

// JSON numbers outside the native integer range can compare equal after
// rounding. Do not replace a user-supplied spelling with the old text.
pub(crate) fn canonical_numbers(node: &JsonNode) -> bool {
    match &node.kind {
        JsonKind::Number(n) => node
            .to_value()
            .is_ok_and(|v| serde_json::to_string(&v).is_ok_and(|raw| raw == *n)),
        JsonKind::Object(m) => m.iter().all(|m| canonical_numbers(&m.value)),
        JsonKind::Array(items) => items.iter().all(canonical_numbers),
        _ => true,
    }
}

/// Spans in `current` that are unchanged since connect and were the same
/// value in the original: they take the original's exact text.
fn unchanged(
    orig: &Doc,
    installed: &Value,
    cur: &Doc,
    node: &JsonNode,
    path: &mut Vec<String>,
    out: &mut Vec<(usize, usize, String)>,
) -> Result<(), String> {
    let refs: Vec<&str> = path.iter().map(String::as_str).collect();
    if is_managed(&refs) {
        return Ok(());
    }
    let Some(o) = orig.root.get_path(&refs) else {
        return Ok(());
    };
    let Some(i) = refs.iter().try_fold(installed, |v, k| v.get(*k)) else {
        return Ok(());
    };
    let c = node.to_value()?;
    if !path.is_empty() && c == *i && o.to_value()? == *i && canonical_numbers(node) {
        let text = orig.text[o.span.start..o.span.end].to_owned();
        if cur.text[node.span.start..node.span.end] != text {
            out.push((node.span.start, node.span.end, text));
        }
        return Ok(());
    }
    if let (JsonKind::Object(members), JsonKind::Object(_)) = (&node.kind, &o.kind) {
        for m in members {
            path.push(m.key.clone());
            unchanged(orig, installed, cur, &m.value, path, out)?;
            path.pop();
        }
    }
    Ok(())
}

#[cfg(test)]
fn restore(original: Option<&[u8]>, installed: &[u8], current: &[u8]) -> Result<Restored, String> {
    restore_client("claude", None, original, installed, current)
}
pub(super) fn restore_client(
    name: &str,
    target: Option<&str>,
    original: Option<&[u8]>,
    installed: &[u8],
    current: &[u8],
) -> Result<Restored, String> {
    let model = model_path(target);
    let spec = Settings::for_client(name, &model);
    let orig = original
        .filter(|b| !b.iter().all(u8::is_ascii_whitespace))
        .map(|b| spec.parse(b, "the backup"))
        .transpose()?;
    let inst = spec.parse(installed, "the recorded installed settings")?;
    let installed_value = inst.root.to_value()?;
    let cur = spec.parse(
        current,
        if spec.claude {
            "settings.json"
        } else {
            "client configuration"
        },
    )?;
    for &key in spec.containers {
        if cur
            .root
            .get_path(&[key])
            .is_some_and(|n| !matches!(n.kind, JsonKind::Object(_)))
        {
            return Err(format!("{key} has an unexpected structure"));
        }
    }

    let mut managed = Vec::new();
    for &path in &spec.paths {
        let o = value(orig.as_ref(), path)?;
        let i = value(Some(&inst), path)?;
        if o == i {
            continue;
        }
        if value(Some(&cur), path)? != i {
            return Err(format!(
                "{} changed since connect; restore it by hand or review .magpie-rust.bak",
                path.join(".")
            ));
        }
        managed.push((path, o.is_some(), i.is_some()));
    }

    // 1. Replace spans: unchanged parts and managed values that existed before.
    let mut spans = Vec::new();
    if let Some(orig) = &orig {
        if spec.claude {
            unchanged(
                orig,
                &installed_value,
                &cur,
                &cur.root,
                &mut Vec::new(),
                &mut spans,
            )?;
        }
        for (path, had, wrote) in &managed {
            if *had && *wrote {
                let node = cur.root.get_path(path).ok_or("settings.json changed")?;
                let text = raw(orig, path).ok_or("the backup changed")?.to_owned();
                spans.push((node.span.start, node.span.end, text));
            }
        }
    }
    spans.sort_by_key(|s| s.0);
    if spans.windows(2).any(|w| w[0].1 > w[1].0) {
        return Err("settings.json cannot be restored safely".into());
    }
    let mut text = cur.text.clone();
    for (start, end, with) in spans.into_iter().rev() {
        text.replace_range(start..end, &with);
    }

    // 2. Remove what connect added, keeping containers the original had.
    for (path, had, wrote) in &managed {
        if !*had && *wrote {
            let kept = (1..path.len())
                .take_while(|&d| {
                    orig.as_ref()
                        .is_some_and(|o| o.root.get_path(&path[..d]).is_some())
                })
                .count();
            text = jsonc::remove_path_keeping_depth(&text, path, kept)
                .map_err(|_| "settings.json cannot be restored safely")?
                .ok_or("settings.json changed")?;
        }
    }
    // 3. Put back what connect removed (apiKeyHelper), with its exact text.
    for (path, had, wrote) in &managed {
        if *had && !*wrote {
            let orig = orig.as_ref().ok_or("the backup changed")?;
            let old = raw(orig, path).ok_or("the backup changed")?;
            let placeholder = Value::Null;
            text = jsonc::set_path(&text, path, &placeholder)
                .map_err(|_| "settings.json cannot be restored safely")?;
            let doc = jsonc::parse_document(&text).map_err(|_| "settings.json changed")?;
            let node = doc.get_path(path).ok_or("settings.json changed")?;
            text.replace_range(node.span.start..node.span.end, old);
        }
    }

    // Check the result before handing it back.
    let out = spec.parse(text.as_bytes(), "the restored settings")?;
    for (path, ..) in &managed {
        if value(Some(&out), path)? != value(orig.as_ref(), path)? {
            return Err("settings.json cannot be restored safely".into());
        }
    }
    if original.is_none() && jsonc::has_no_user_content(&out.text) {
        return Ok(Restored::Remove);
    }
    Ok(Restored::Write(text.into_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// What connect writes: managed changes on top of the original, pretty printed.
    fn wire(original: &str) -> String {
        let mut doc: Value = if original.trim().is_empty() {
            json!({})
        } else {
            serde_json::from_str(original).unwrap()
        };
        let env = doc
            .as_object_mut()
            .unwrap()
            .entry("env")
            .or_insert(json!({}));
        env["ANTHROPIC_BASE_URL"] = json!("http://127.0.0.1:8787");
        env["NO_PROXY"] = json!("127.0.0.1,localhost,::1");
        env["ANTHROPIC_MODEL"] = json!("demo/m");
        env["CLAUDE_CODE_ENABLE_GATEWAY_MODEL_DISCOVERY"] = json!("1");
        env["ANTHROPIC_AUTH_TOKEN"] = json!("magpie-rust-local");
        doc.as_object_mut().unwrap().remove("apiKeyHelper");
        serde_json::to_string_pretty(&doc).unwrap()
    }
    fn edit(text: &str, f: impl FnOnce(&mut Value)) -> String {
        let mut v: Value = serde_json::from_str(text).unwrap();
        f(&mut v);
        serde_json::to_string_pretty(&v).unwrap()
    }
    fn written(r: Restored) -> Value {
        match r {
            Restored::Write(b) => serde_json::from_slice(&b).unwrap(),
            Restored::Remove => panic!("removed"),
        }
    }

    #[test]
    fn gemini_jsonc_bind_and_disconnect_preserve_bytes() {
        let original = "{\n  // keep this note\n  \"security\": {\n    /* auth comment */\n    \"auth\": {\"selectedType\": \"oauth-personal\"}\n  },\n  \"model\": {\"name\": \"gemini-2.5-pro\"},\n  \"url\": \"http://example.invalid//literal\"\n}\n".replace('\n', "\r\n");
        let generated = r#"{"security":{"auth":{"selectedType":"gemini-api-key"}},"model":{"name":"gemini-2.5-flash"},"url":"http://example.invalid//literal"}"#;
        let installed = wire_settings(
            "gemini",
            Some("gemini-2.5-flash"),
            original.as_bytes(),
            generated.as_bytes(),
        )
        .unwrap();
        let installed_text = String::from_utf8(installed.clone()).unwrap();
        assert!(installed_text.contains("// keep this note"));
        assert!(installed_text.contains("/* auth comment */"));
        assert!(installed_text.contains("http://example.invalid//literal"));
        assert!(installed_text.contains("\r\n"));
        let rebound = wire_settings(
            "gemini",
            Some("gemini-2.5-flash"),
            &installed,
            generated.as_bytes(),
        )
        .unwrap();
        let restored = restore_client(
            "gemini",
            Some("gemini-2.5-flash"),
            Some(original.as_bytes()),
            &rebound,
            &rebound,
        )
        .unwrap();
        assert_eq!(restored, Restored::Write(original.into_bytes()));
    }

    #[test]
    fn gemini_rejects_utf8_bom() {
        let err = Settings::for_client("gemini", &[])
            .parse(b"\xef\xbb\xbf{}", "settings.json")
            .err()
            .expect("Gemini must reject UTF-8 BOM");
        assert!(err.contains("UTF-8 BOM"), "{err}");
        assert!(err.contains("line 1, column 1"), "{err}");
    }

    #[test]
    fn gemini_rejects_trailing_commas_with_location() {
        let err = Settings::for_client("gemini", &[])
            .parse(b"{\n  \"model\": {}, // note\n}\n", "settings.json")
            .err()
            .expect("trailing comma must be rejected");
        assert!(err.contains("trailing comma"), "{err}");
        assert!(err.contains("line 2"), "{err}");
    }

    #[test]
    fn strict_clients_explain_jsonc_parse_errors() {
        let spec = Settings::for_client("claude", &[]);
        let err = spec
            .parse(
                b"{\n  // keep this note\n  \"env\": {}\n}\n",
                "settings.json",
            )
            .err()
            .expect("JSONC must be rejected");
        assert!(err.contains("not valid JSON"), "{err}");
        assert!(err.contains("line 2, column 3"), "{err}");
        assert!(err.contains("cannot read it"), "{err}");
    }

    const ORIG: &str = "{\n  \"env\": {\"ANTHROPIC_BASE_URL\": \"https://relay.example.invalid\", \"ANTHROPIC_DEFAULT_OPUS_MODEL\": \"claude-opus-5-5\"},\n  \"apiKeyHelper\": \"/opt/helper --flag\",\n  \"permissions\": {\"allow\": [\"Bash(git status)\"]},\n  \"cleanupPeriodDays\": 123456789012345678901234567890,\n  \"ratio\": 1.50\n}\n";

    #[test]
    fn user_edits_stay_and_managed_values_come_back() {
        let installed = wire(ORIG);
        let current = edit(&installed, |v| {
            v["theme"] = json!("dark");
            v["permissions"]["allow"]
                .as_array_mut()
                .unwrap()
                .push(json!("Bash(ls)"));
            v["env"]["MY_VAR"] = json!("1");
        });
        let out = written(
            restore(
                Some(ORIG.as_bytes()),
                installed.as_bytes(),
                current.as_bytes(),
            )
            .unwrap(),
        );
        assert_eq!(
            out["env"],
            json!({"ANTHROPIC_BASE_URL": "https://relay.example.invalid",
                   "ANTHROPIC_DEFAULT_OPUS_MODEL": "claude-opus-5-5", "MY_VAR": "1"})
        );
        assert_eq!(out["apiKeyHelper"], "/opt/helper --flag");
        assert_eq!(out["theme"], "dark");
        assert_eq!(
            out["permissions"]["allow"],
            json!(["Bash(git status)", "Bash(ls)"])
        );
    }

    #[test]
    fn untouched_parts_get_the_exact_original_text() {
        let installed = wire(ORIG);
        // serde_json could not keep these numbers when connect rewrote the file.
        assert!(!installed.contains("123456789012345678901234567890"));
        let current = edit(&installed, |v| v["theme"] = json!("dark"));
        let Restored::Write(bytes) = restore(
            Some(ORIG.as_bytes()),
            installed.as_bytes(),
            current.as_bytes(),
        )
        .unwrap() else {
            panic!()
        };
        let text = String::from_utf8(bytes).unwrap();
        assert!(
            text.contains("\"cleanupPeriodDays\": 123456789012345678901234567890"),
            "{text}"
        );
        assert!(text.contains("\"ratio\": 1.50"), "{text}");
        // a reformat with nothing else changed reads back as the original
        let compact: Value = serde_json::from_str(&installed).unwrap();
        let compact = serde_json::to_string(&compact).unwrap();
        let Restored::Write(bytes) = restore(
            Some(ORIG.as_bytes()),
            installed.as_bytes(),
            compact.as_bytes(),
        )
        .unwrap() else {
            panic!()
        };
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains("123456789012345678901234567890") && text.contains("1.50"));
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap()["env"],
            serde_json::from_str::<Value>(ORIG).unwrap()["env"]
        );
    }

    #[test]
    fn a_user_number_edit_is_kept_as_written() {
        let installed = wire(ORIG);
        let current = installed.replace("1.5", "2.25");
        let Restored::Write(bytes) = restore(
            Some(ORIG.as_bytes()),
            installed.as_bytes(),
            current.as_bytes(),
        )
        .unwrap() else {
            panic!()
        };
        assert!(
            String::from_utf8(bytes)
                .unwrap()
                .contains("\"ratio\": 2.25")
        );
    }

    #[test]
    fn managed_changes_and_bad_files_are_refused() {
        let installed = wire(ORIG);
        let cases: Vec<(String, &str)> = vec![
            (
                edit(&installed, |v| v["env"]["ANTHROPIC_MODEL"] = json!("other")),
                "env.ANTHROPIC_MODEL",
            ),
            (
                edit(&installed, |v| {
                    v["env"]["NO_PROXY"] = json!("127.0.0.1,localhost,::1,corp")
                }),
                "env.NO_PROXY",
            ),
            (
                edit(&installed, |v| {
                    v["env"]
                        .as_object_mut()
                        .unwrap()
                        .remove("ANTHROPIC_AUTH_TOKEN");
                }),
                "env.ANTHROPIC_AUTH_TOKEN",
            ),
            (
                edit(&installed, |v| v["apiKeyHelper"] = json!("/other")),
                "apiKeyHelper",
            ),
            (edit(&installed, |v| v["env"] = json!("flat")), "structure"),
            (
                installed.replacen('{', "{\"a\": 1, \"a\": 2,", 1),
                "repeated keys",
            ),
            (installed.replacen('{', "{ // note\n", 1), "plain JSON"),
            ("[]".to_owned(), "plain JSON"),
        ];
        for (current, why) in cases {
            let err = restore(
                Some(ORIG.as_bytes()),
                installed.as_bytes(),
                current.as_bytes(),
            )
            .unwrap_err();
            assert!(err.contains(why), "{why}: {err}");
            assert!(
                !err.contains("relay.example") && !err.contains("/opt/helper"),
                "{err}"
            );
        }
        // modelPicker.options is managed whole
        let picker = "{\"modelPicker\": {\"options\": [{\"model\": \"a\"}]}}";
        let mut inst: Value = serde_json::from_str(&wire(picker)).unwrap();
        inst["modelPicker"]["options"] = json!([{"model": "demo/m"}, {"model": "a"}]);
        let inst = serde_json::to_string_pretty(&inst).unwrap();
        let changed = edit(&inst, |v| {
            v["modelPicker"]["options"]
                .as_array_mut()
                .unwrap()
                .push(json!({"model": "b"}))
        });
        assert!(
            restore(Some(picker.as_bytes()), inst.as_bytes(), changed.as_bytes())
                .unwrap_err()
                .contains("modelPicker.options")
        );
        let kept = edit(&inst, |v| v["theme"] = json!("x"));
        let out =
            written(restore(Some(picker.as_bytes()), inst.as_bytes(), kept.as_bytes()).unwrap());
        assert_eq!(out["modelPicker"]["options"], json!([{"model": "a"}]));
        // a repeated key in the backup is refused too
        let dup = "{\"x\": 1, \"x\": 2}";
        assert!(
            restore(
                Some(dup.as_bytes()),
                wire("{\"x\": 2}").as_bytes(),
                wire("{\"x\": 2}").as_bytes()
            )
            .is_err()
        );
    }

    #[test]
    fn a_file_connect_created_is_removed_or_keeps_only_user_members() {
        let installed = wire("");
        let reformatted: Value = serde_json::from_str(&installed).unwrap();
        let reformatted = serde_json::to_string(&reformatted).unwrap();
        assert_eq!(
            restore(None, installed.as_bytes(), reformatted.as_bytes()).unwrap(),
            Restored::Remove
        );
        let with_user = edit(&installed, |v| {
            v["theme"] = json!("dark");
            v["env"]["MY_VAR"] = json!("1");
        });
        let out = written(restore(None, installed.as_bytes(), with_user.as_bytes()).unwrap());
        assert_eq!(out, json!({"env": {"MY_VAR": "1"}, "theme": "dark"}));
        // containers the original had stay, even when emptied
        let orig = "{\"env\": {}}";
        let installed = wire(orig);
        let current = edit(&installed, |v| v["theme"] = json!("dark"));
        let out = written(
            restore(
                Some(orig.as_bytes()),
                installed.as_bytes(),
                current.as_bytes(),
            )
            .unwrap(),
        );
        assert_eq!(out, json!({"env": {}, "theme": "dark"}));
    }

    #[test]
    fn crlf_files_keep_their_line_endings() {
        let orig = ORIG.replace('\n', "\r\n");
        let installed = wire(&orig).replace('\n', "\r\n");
        let current = edit(&installed, |v| v["theme"] = json!("dark")).replace('\n', "\r\n");
        let Restored::Write(bytes) = restore(
            Some(orig.as_bytes()),
            installed.as_bytes(),
            current.as_bytes(),
        )
        .unwrap() else {
            panic!()
        };
        let text = String::from_utf8(bytes).unwrap();
        assert!(!text.replace("\r\n", "").contains('\n'), "{text:?}");
        assert_eq!(
            serde_json::from_str::<Value>(&text).unwrap()["apiKeyHelper"],
            "/opt/helper --flag"
        );
    }
}
