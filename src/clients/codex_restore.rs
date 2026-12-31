//! Restoring Codex's config.toml after it changed since connect.
//!
//! `original` is the backup, `installed` is what connect wrote (rebuilt and
//! checked against the marker's digest by the caller) and `current` is the
//! file now. Connect writes either `openai_base_url` (plain connect) or
//! `model`, `model_provider` and `[model_providers.magpie-rust]` (a target),
//! plus a header comment. Those must still mean what connect wrote; they go
//! back to the original or are removed. Everything else keeps its current
//! text. Every comment in the current file must survive, or the restore is
//! refused. Errors name keys, never values.
use super::json_restore::Restored;
use toml_edit::{Decor, DocumentMut, Item, Table, Value};

/// The comment connect puts on the first line.
const HEADER: &str = "# Magpie-Rust managed endpoint";
/// Top-level keys connect may set.
const KEYS: [&str; 3] = ["openai_base_url", "model", "model_provider"];
const PROVIDERS: &str = "model_providers";
const ENTRY: &str = "magpie-rust";
const ENTRY_NAME: &str = "model_providers.magpie-rust";
const LOST: &str = "a comment in config.toml next to Magpie-Rust's settings cannot be kept; restore it by hand or review .magpie-rust.bak";

fn parse(bytes: &[u8], what: &str) -> Result<(DocumentMut, bool), String> {
    let bad = || format!("{what} is not valid UTF-8 TOML");
    let text = std::str::from_utf8(bytes).map_err(|_| bad())?;
    if text.starts_with('\u{feff}') {
        return Err(bad());
    }
    // toml_edit refuses repeated keys and tables.
    let doc = text.parse::<DocumentMut>().map_err(|_| bad())?;
    Ok((doc, text.contains("\r\n")))
}

fn value_meaning(v: &Value) -> String {
    match v {
        Value::Array(a) => format!(
            "[{}]",
            a.iter().map(value_meaning).collect::<Vec<_>>().join(",")
        ),
        Value::InlineTable(t) => {
            let mut parts: Vec<String> = t
                .iter()
                .map(|(k, v)| format!("{k:?}={}", value_meaning(v)))
                .collect();
            parts.sort();
            format!("{{{}}}", parts.join(","))
        }
        other => {
            let mut v = other.clone();
            v.decor_mut().clear();
            v.to_string()
        }
    }
}

/// A value's meaning, without its formatting or comments. Inline and
/// standard tables with the same entries mean the same; an array of tables
/// is never mistaken for an absent key.
fn meaning(item: Option<&Item>) -> Option<String> {
    let item = item?;
    match item {
        Item::None => None,
        Item::Value(Value::InlineTable(t)) => {
            let mut parts: Vec<String> = t
                .iter()
                .map(|(k, v)| format!("{k:?}={}", value_meaning(v)))
                .collect();
            parts.sort();
            Some(format!("table{{{}}}", parts.join(",")))
        }
        Item::Value(v) => Some(value_meaning(v)),
        Item::Table(t) => {
            let mut parts: Vec<String> = t
                .iter()
                .map(|(k, v)| format!("{k:?}={}", meaning(Some(v)).unwrap_or_default()))
                .collect();
            parts.sort();
            Some(format!("table{{{}}}", parts.join(",")))
        }
        Item::ArrayOfTables(a) => Some(format!(
            "tables[{}]",
            a.iter()
                .map(|t| meaning(Some(&Item::Table(t.clone()))).unwrap_or_default())
                .collect::<Vec<_>>()
                .join(",")
        )),
    }
}

fn entry(doc: &DocumentMut) -> Result<Option<&Item>, String> {
    match doc.get(PROVIDERS) {
        None => Ok(None),
        Some(Item::Table(t)) => Ok(t.get(ENTRY)),
        Some(Item::Value(Value::InlineTable(t))) => {
            Ok(t.get(ENTRY).map(|_| &doc[PROVIDERS][ENTRY]))
        }
        Some(_) => Err("model_providers changed to an unexpected structure".into()),
    }
}

/// The managed parts of a document, by name.
fn managed(doc: &DocumentMut) -> Result<Vec<(&'static str, Option<String>)>, String> {
    let mut out: Vec<(&'static str, Option<String>)> =
        KEYS.iter().map(|k| (*k, meaning(doc.get(k)))).collect();
    out.push((ENTRY_NAME, meaning(entry(doc)?)));
    Ok(out)
}

fn text_of(raw: Option<&toml_edit::RawString>) -> String {
    raw.and_then(|r| r.as_str()).unwrap_or_default().to_owned()
}

/// Comment lines found in a decoration.
fn push_comments(decor: &Decor, out: &mut Vec<String>) {
    for raw in [decor.prefix(), decor.suffix()] {
        push_text(&text_of(raw), out);
    }
}
fn push_text(text: &str, out: &mut Vec<String>) {
    for line in text.lines() {
        if let Some(i) = line.find('#') {
            out.push(line[i..].trim_end().to_owned());
        }
    }
}
fn value_comments(v: &Value, out: &mut Vec<String>) {
    push_comments(v.decor(), out);
    match v {
        Value::Array(a) => {
            a.iter().for_each(|v| value_comments(v, out));
            push_text(a.trailing().as_str().unwrap_or_default(), out);
        }
        Value::InlineTable(t) => {
            for (k, v) in t.iter() {
                if let Some(key) = t.key(k) {
                    push_comments(key.leaf_decor(), out);
                }
                value_comments(v, out);
            }
        }
        _ => {}
    }
}
fn table_comments(t: &Table, out: &mut Vec<String>) {
    push_comments(t.decor(), out);
    for (k, item) in t.iter() {
        if let Some(key) = t.key(k) {
            push_comments(key.leaf_decor(), out);
        }
        item_comments(item, out);
    }
}
fn item_comments(item: &Item, out: &mut Vec<String>) {
    match item {
        Item::Value(v) => value_comments(v, out),
        Item::Table(t) => table_comments(t, out),
        Item::ArrayOfTables(a) => a.iter().for_each(|t| table_comments(t, out)),
        Item::None => {}
    }
}
/// Every comment in a document, the managed header aside.
fn comments(doc: &DocumentMut) -> Vec<String> {
    let mut out = Vec::new();
    table_comments(doc.as_table(), &mut out);
    push_text(doc.trailing().as_str().unwrap_or_default(), &mut out);
    out.retain(|c| c != HEADER);
    out.sort();
    out
}

pub(super) fn restore(
    original: Option<&[u8]>,
    installed: &[u8],
    current: &[u8],
) -> Result<Restored, String> {
    let original = original.filter(|b| !b.iter().all(u8::is_ascii_whitespace));
    let orig = original.map(|b| parse(b, "the backup")).transpose()?;
    let orig_doc = orig.as_ref().map(|(d, _)| d);
    let (inst, _) = parse(installed, "the recorded installed config")?;
    let (mut cur, crlf) = parse(current, "config.toml")?;
    let kept = comments(&cur);

    let was = managed(orig_doc.unwrap_or(&DocumentMut::new()))?;
    let wrote = managed(&inst)?;
    let now = managed(&cur)?;
    let mut changed = Vec::new();
    for ((name, w), ((_, n), (_, o))) in wrote.iter().zip(now.iter().zip(&was)) {
        if w == o {
            continue;
        }
        if n != w {
            return Err(format!(
                "{name} changed since connect; restore it by hand or review .magpie-rust.bak"
            ));
        }
        changed.push(*name);
    }

    for name in &changed {
        if *name == ENTRY_NAME {
            restore_entry(orig_doc, &mut cur)?;
            continue;
        }
        match orig_doc.and_then(|d| d.get(name)).filter(|i| !i.is_none()) {
            // The original's value under the current key and its comments.
            Some(item) => {
                let slot = cur.get_mut(name).ok_or("config.toml changed")?;
                let mut item = item.clone();
                if let (Some(now), Some(restored)) = (slot.as_value(), item.as_value_mut()) {
                    let mut c = Vec::new();
                    push_comments(now.decor(), &mut c);
                    if !c.is_empty() {
                        *restored.decor_mut() = now.decor().clone();
                    }
                }
                *slot = item;
            }
            None => remove_keeping_comments(&mut cur, name),
        }
    }

    let mut text = cur.to_string();
    // Only strip a header at the start. A matching line inside a
    // multi-line string belongs to the user.
    if let Some(rest) = text.strip_prefix(&format!("{HEADER}\n")) {
        text = rest.to_owned();
    }
    if crlf {
        text = text.replace("\r\n", "\n").replace('\n', "\r\n");
    }

    // Check the result before handing it back.
    let (out, _) = parse(text.as_bytes(), "the restored config")?;
    let mut expected = now;
    for (before, after) in was.into_iter().zip(&mut expected) {
        if changed.contains(&before.0) {
            *after = before;
        }
    }
    if managed(&out)? != expected {
        return Err("config.toml cannot be restored safely".into());
    }
    let mut left = comments(&out);
    for c in &kept {
        match left.iter().position(|l| l == c) {
            Some(i) => {
                left.remove(i);
            }
            None => return Err(LOST.into()),
        }
    }
    if original.is_none() && out.iter().next().is_none() && text.trim().is_empty() {
        return Ok(Restored::Remove);
    }
    Ok(Restored::Write(text.into_bytes()))
}

/// Replace the one endpoint in an edited, verified Codex configuration,
/// retaining the value decoration and all unrelated TOML content.
pub(super) fn rewire(
    target: bool,
    installed: &[u8],
    replacement: &[u8],
    current: &[u8],
) -> Result<Vec<u8>, String> {
    fn endpoint(doc: &DocumentMut, target: bool) -> Option<&str> {
        let item = if target {
            entry(doc).ok()??.as_table_like()?.get("base_url")?
        } else {
            doc.get("openai_base_url")?
        };
        item.as_str()
    }
    let (old, _) = parse(installed, "recorded config")?;
    let (new, _) = parse(replacement, "new config")?;
    let (mut cur, crlf) = parse(current, "current config")?;
    let before = endpoint(&old, target).ok_or("recorded endpoint missing")?;
    let after = endpoint(&new, target).ok_or("new endpoint missing")?;
    if endpoint(&cur, target) != Some(before) {
        return Err("Codex endpoint changed since connect".into());
    }
    let slot = if target {
        cur.get_mut(PROVIDERS)
            .and_then(Item::as_table_like_mut)
            .and_then(|table| table.get_mut(ENTRY))
            .and_then(Item::as_table_like_mut)
            .and_then(|table| table.get_mut("base_url"))
    } else {
        cur.get_mut("openai_base_url")
    }
    .and_then(Item::as_value_mut)
    .ok_or("Codex endpoint changed")?;
    let decor = slot.decor().clone();
    *slot = Value::from(after);
    *slot.decor_mut() = decor;
    let text = super::apply_line_endings(cur.to_string(), crlf);
    let (check, _) = parse(text.as_bytes(), "rewired config")?;
    if endpoint(&check, target) != Some(after) {
        return Err("cannot safely replace the Codex endpoint".into());
    }
    Ok(text.into_bytes())
}

/// Removes a top-level key and moves the comments above it to whatever
/// follows: the next key, else the first table, else the end of the file.
fn remove_keeping_comments(doc: &mut DocumentMut, name: &str) {
    let root = doc.as_table_mut();
    let keys: Vec<String> = root.iter().map(|(k, _)| k.to_owned()).collect();
    let Some(at) = keys.iter().position(|k| k == name) else {
        return;
    };
    let mut prefix = text_of(root.key(name).and_then(|k| k.leaf_decor().prefix()));
    // A comment at the end of the removed line becomes a line of its own.
    let mut trailing = Vec::new();
    if let Some(v) = root.get(name).and_then(Item::as_value) {
        push_text(&text_of(v.decor().suffix()), &mut trailing);
    }
    for c in trailing {
        prefix.push_str(&c);
        prefix.push('\n');
    }
    root.remove(name);
    move_prefix(doc, &prefix, &keys[at + 1..]);
}

/// Puts `prefix` in front of the next plain key in `after`, else the first
/// table in file order, else the end of the file.
fn move_prefix(doc: &mut DocumentMut, prefix: &str, after: &[String]) {
    if prefix.trim().is_empty() {
        return;
    }
    let root = doc.as_table_mut();
    for k in after {
        if root.get(k).is_some_and(Item::is_value)
            && let Some(mut key) = root.key_mut(k)
        {
            let rest = text_of(key.leaf_decor().prefix());
            key.leaf_decor_mut().set_prefix(format!("{prefix}{rest}"));
            return;
        }
    }
    let mut tables: Vec<(usize, Vec<String>)> = Vec::new();
    collect_tables(root, &mut Vec::new(), &mut tables);
    tables.sort();
    if let Some((_, path)) = tables.first() {
        let mut t = &mut *root;
        for k in path {
            t = t
                .get_mut(k)
                .and_then(Item::as_table_mut)
                .expect("table path");
        }
        let rest = text_of(t.decor().prefix());
        t.decor_mut().set_prefix(format!("{prefix}{rest}"));
        return;
    }
    let trailing = doc.trailing().as_str().unwrap_or_default().to_owned();
    doc.set_trailing(format!("{prefix}{trailing}"));
}

/// Every explicit table header in the document with its position.
fn collect_tables(t: &Table, path: &mut Vec<String>, out: &mut Vec<(usize, Vec<String>)>) {
    for (k, item) in t.iter() {
        if let Some(child) = item.as_table() {
            path.push(k.to_owned());
            if !child.is_implicit()
                && let Some(pos) = child.position()
            {
                out.push((pos, path.clone()));
            }
            collect_tables(child, path, out);
            path.pop();
        }
    }
}

/// Puts `[model_providers.magpie-rust]` back as the original had it, or
/// removes it and a `model_providers` table connect created and nothing else
/// uses now. Comments above the entry's header move to the next table.
fn restore_entry(orig: Option<&DocumentMut>, cur: &mut DocumentMut) -> Result<(), String> {
    const SHAPE: &str = "model_providers changed to an unexpected structure";
    let orig_table = orig.and_then(|d| d.get(PROVIDERS));
    let old = match orig {
        Some(d) => entry(d)?.cloned(),
        None => None,
    };
    let providers = cur
        .get_mut(PROVIDERS)
        .and_then(Item::as_table_mut)
        .ok_or(SHAPE)?;
    let above = providers
        .get(ENTRY)
        .and_then(Item::as_table)
        .map(|t| text_of(t.decor().prefix()))
        .unwrap_or_default();
    match old {
        Some(mut item) => {
            // Comments added above the header stay above it.
            if let (Some(t), false) = (item.as_table_mut(), above.trim().is_empty()) {
                t.decor_mut().set_prefix(above.clone());
            }
            providers.insert(ENTRY, item);
        }
        None => {
            providers.remove(ENTRY);
        }
    }
    let empty = providers.is_empty();
    match orig_table {
        None if empty => {
            cur.remove(PROVIDERS);
        }
        Some(Item::Table(t)) if empty => {
            // Keep the original's own header, explicit or implicit.
            let implicit = t.is_implicit();
            if let Some(now) = cur.get_mut(PROVIDERS).and_then(Item::as_table_mut) {
                now.set_implicit(implicit);
            }
        }
        _ => {}
    }
    if entry(orig.unwrap_or(&DocumentMut::new()))?.is_none() {
        move_prefix(cur, &above, &[]);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;

    const ADDR: &str = "127.0.0.1:8787";

    /// What `serialized_patch` writes for Codex, mirrored here so the tests
    /// do not depend on the parent module.
    fn wire(original: &str, target: Option<&str>) -> String {
        let addr: SocketAddr = ADDR.parse().unwrap();
        let base = format!("http://{addr}");
        let crlf = original.contains("\r\n");
        let mut doc = original.parse::<DocumentMut>().unwrap();
        if target.is_some() {
            if let Some(m) = target.filter(|m| !m.ends_with("/*")) {
                doc["model"] = toml_edit::value(m);
            }
            doc["model_provider"] = toml_edit::value("magpie-rust");
            if !doc.contains_key("model_providers") {
                let mut mp = Table::new();
                mp.set_implicit(true);
                doc["model_providers"] = Item::Table(mp);
            }
            let mut entry = Table::new();
            entry["name"] = toml_edit::value("Magpie-Rust");
            entry["base_url"] = toml_edit::value(format!("{base}/v1"));
            entry["wire_api"] = toml_edit::value("responses");
            entry["requires_openai_auth"] = toml_edit::value(false);
            doc["model_providers"]
                .as_table_mut()
                .unwrap()
                .insert("magpie-rust", Item::Table(entry));
        } else {
            doc["openai_base_url"] = toml_edit::value(format!("{base}/v1"));
        }
        let out = format!("{HEADER}\n{doc}");
        if crlf {
            out.replace("\r\n", "\n").replace('\n', "\r\n")
        } else {
            out
        }
    }
    fn text(r: Restored) -> String {
        match r {
            Restored::Write(b) => String::from_utf8(b).unwrap(),
            Restored::Remove => panic!("removed"),
        }
    }
    fn run(orig: Option<&str>, installed: &str, current: &str) -> Result<Restored, String> {
        restore(
            orig.map(str::as_bytes),
            installed.as_bytes(),
            current.as_bytes(),
        )
    }

    /// A config with comments, a user provider, a profile and a big integer.
    const ORIG: &str = "# my codex settings\nmodel = \"o3\" # chosen by hand\nmodel_provider = \"openai\"\napproval_policy = \"on-request\"\nopenai_base_url = \"https://relay.example.invalid/v1\"\nhistory_max = 123456789012345678\n\n[model_providers.corp]\nname = \"Corp\" # internal\nbase_url = \"https://corp.example.invalid/v1\"\nenv_key = \"CORP_KEY\"\n\n[profiles.fast]\nmodel = \"o4-mini\"\n";

    #[test]
    fn the_test_wiring_matches_the_real_codex_patch() {
        let addr: SocketAddr = ADDR.parse().unwrap();
        let crlf = ORIG.replace('\n', "\r\n");
        for orig in [
            "",
            ORIG,
            "[model_providers]\n",
            crlf.as_str(),
            "[[skills]]\nname = \"a\"\n",
        ] {
            for target in [None, Some("demo/m"), Some("demo/*")] {
                let real = super::super::serialized_patch(
                    "codex",
                    (!orig.is_empty()).then_some(orig.as_bytes()),
                    addr,
                    target,
                )
                .unwrap();
                assert_eq!(
                    String::from_utf8(real).unwrap(),
                    wire(orig, target),
                    "{orig:?} {target:?}"
                );
            }
        }
    }

    #[test]
    fn untouched_files_come_back_exactly() {
        for target in [None, Some("demo/m"), Some("demo/*")] {
            let installed = wire(ORIG, target);
            assert_eq!(
                text(run(Some(ORIG), &installed, &installed).unwrap()),
                ORIG,
                "{target:?}"
            );
        }
    }

    #[test]
    fn user_keys_tables_and_comments_added_later_stay() {
        for target in [None, Some("demo/m")] {
            let installed = wire(ORIG, target);
            let current = format!(
                "{installed}\n# added later\n[mcp_servers.docs]\ncommand = \"docs-mcp\" # mine\n"
            )
            .replace(
                "approval_policy = \"on-request\"",
                "approval_policy = \"never\" # changed",
            )
            .replace(
                "[profiles.fast]\n",
                "[profiles.fast]\nsandbox = \"read-only\"\n",
            );
            let out = text(run(Some(ORIG), &installed, &current).unwrap());
            let want = format!(
                "{ORIG}\n# added later\n[mcp_servers.docs]\ncommand = \"docs-mcp\" # mine\n"
            )
            .replace(
                "approval_policy = \"on-request\"",
                "approval_policy = \"never\" # changed",
            )
            .replace(
                "[profiles.fast]\n",
                "[profiles.fast]\nsandbox = \"read-only\"\n",
            );
            assert_eq!(out, want, "{target:?}");
            assert!(out.contains("history_max = 123456789012345678"));
        }
    }

    #[test]
    fn reordered_tables_and_keys_restore_the_managed_values() {
        let installed = wire(ORIG, Some("demo/m"));
        // Move the profile table first and the user provider last.
        let doc: DocumentMut = installed.parse().unwrap();
        let mut moved = DocumentMut::new();
        moved["profiles"] = doc["profiles"].clone();
        for (k, v) in doc.iter() {
            if k != "profiles" {
                moved[k] = v.clone();
            }
        }
        let current = moved.to_string();
        let out = text(run(Some(ORIG), &installed, &current).unwrap());
        let restored: DocumentMut = out.parse().unwrap();
        assert_eq!(restored["model"].as_str(), Some("o3"));
        assert_eq!(restored["model_provider"].as_str(), Some("openai"));
        assert!(restored["model_providers"].get("magpie-rust").is_none());
        assert_eq!(
            restored["model_providers"]["corp"]["name"].as_str(),
            Some("Corp")
        );
        assert_eq!(
            restored["profiles"]["fast"]["model"].as_str(),
            Some("o4-mini")
        );
        assert!(out.contains("# chosen by hand"), "{out}");
    }

    #[test]
    fn managed_changes_and_bad_files_are_refused() {
        let installed = wire(ORIG, Some("demo/m"));
        let cases = [
            (
                installed.replace("model = \"demo/m\"", "model = \"other\""),
                "model changed",
            ),
            (
                installed.replace(
                    "model_provider = \"magpie-rust\"",
                    "model_provider = \"corp\"",
                ),
                "model_provider changed",
            ),
            (
                installed.replace("wire_api = \"responses\"", "wire_api = \"chat\""),
                "model_providers.magpie-rust changed",
            ),
            (
                installed.replace(
                    "requires_openai_auth = false",
                    "requires_openai_auth = false\nenv_key = \"X\"",
                ),
                "model_providers.magpie-rust changed",
            ),
            (
                installed.replace(
                    "[model_providers.magpie-rust]",
                    "[model_providers.magpie-rust]\n[model_providers.magpie-rust]",
                ),
                "valid UTF-8 TOML",
            ),
            (format!("{installed}\nmodel = \"x\"\n"), "valid UTF-8 TOML"),
            (
                "model_providers = 1\nmodel = \"demo/m\"\n".to_owned(),
                "changed",
            ),
            ("\u{feff}model = 1".to_owned(), "valid UTF-8 TOML"),
        ];
        for (current, why) in cases {
            let err = run(Some(ORIG), &installed, &current).unwrap_err();
            assert!(err.contains(why), "{why}: {err}");
            for secret in [
                "relay.example",
                "corp.example",
                "127.0.0.1",
                "demo/m",
                "other",
            ] {
                assert!(!err.contains(secret), "{err}");
            }
        }
        let plain = wire(ORIG, None);
        let edited = plain.replace("http://127.0.0.1:8787/v1", "http://127.0.0.1:9/v1");
        assert!(
            run(Some(ORIG), &plain, &edited)
                .unwrap_err()
                .contains("openai_base_url")
        );
        // a broken backup is refused
        assert!(run(Some("model = = 1"), &plain, &plain).is_err());
    }

    #[test]
    fn a_file_connect_created_is_removed_or_keeps_user_parts() {
        for target in [None, Some("demo/m")] {
            let installed = wire("", target);
            assert_eq!(run(None, &installed, &installed).unwrap(), Restored::Remove);
            let current = format!("{installed}\n[mcp_servers.docs]\ncommand = \"docs-mcp\"\n");
            let out = text(run(None, &installed, &current).unwrap());
            let doc: DocumentMut = out.parse().unwrap();
            assert_eq!(
                doc["mcp_servers"]["docs"]["command"].as_str(),
                Some("docs-mcp")
            );
            assert!(doc.get("model_providers").is_none() && doc.get("openai_base_url").is_none());
            assert!(!out.contains(HEADER), "{out}");
        }
        // an emptied model_providers table the original had stays
        let orig = "[model_providers]\n";
        let installed = wire(orig, Some("demo/m"));
        let current = format!("approval_policy = \"never\"\n{installed}");
        let out = text(run(Some(orig), &installed, &current).unwrap());
        assert!(out.contains("[model_providers]"), "{out}");
        assert!(!out.contains("model_providers.magpie-rust"), "{out}");
    }

    #[test]
    fn preserve_unmanaged_model_and_header_in_multiline_value() {
        let installed = wire("", None);
        let current = format!("model = 'custom'\nnotes = \"\"\"a\n{HEADER}\nb\"\"\"\n{installed}");
        let out = text(run(None, &installed, &current).unwrap());
        let doc = out.parse::<DocumentMut>().unwrap();
        assert_eq!(doc["model"].as_str(), Some("custom"));
        assert_eq!(
            doc["notes"].as_str(),
            Some(format!("a\n{HEADER}\nb").as_str())
        );
    }

    #[test]
    fn comments_added_near_managed_settings_stay_or_refuse() {
        let orig = "approval_policy = \"never\"\n\n[profiles.fast]\nmodel = \"o4-mini\"\n";
        let installed = wire(orig, Some("demo/m"));
        // above a key connect added, after it, and above the managed table
        let current = installed
            .replace(
                "model = \"demo/m\"",
                "# my note\nmodel = \"demo/m\" # trailing note",
            )
            .replace(
                "[model_providers.magpie-rust]",
                "# about the provider\n[model_providers.magpie-rust]",
            );
        match run(Some(orig), &installed, &current) {
            Ok(r) => {
                let out = text(r);
                for c in ["# my note", "# trailing note", "# about the provider"] {
                    assert!(out.contains(c), "{c}: {out}");
                }
                let doc: DocumentMut = out.parse().unwrap();
                assert!(doc.get("model").is_none() && doc.get("model_provider").is_none());
                assert!(doc.get("model_providers").is_none());
                assert_eq!(doc["profiles"]["fast"]["model"].as_str(), Some("o4-mini"));
                assert!(!out.contains("demo/m"));
            }
            Err(e) => panic!("{e}"),
        }
        // a comment on a key put back to its original value stays with it
        let installed = wire(ORIG, Some("demo/m"));
        let current = installed.replace("model = \"demo/m\"", "model = \"demo/m\" # from connect");
        let out = text(run(Some(ORIG), &installed, &current).unwrap());
        assert!(out.contains("model = \"o3\" # from connect"), "{out}");
        // a comment inside the managed entry that cannot move is refused
        let current =
            installed.replace("wire_api = \"responses\"", "wire_api = \"responses\" # why");
        let err = run(Some(ORIG), &installed, &current).unwrap_err();
        assert!(err.contains("comment"), "{err}");
    }

    #[test]
    fn arrays_of_tables_are_not_mistaken_for_absent_keys() {
        // a user array of tables named like a managed key is a change, not an absence
        let installed = wire(ORIG, Some("demo/m"));
        let current = installed.replace("model_provider = \"magpie-rust\"\n", "")
            + "\n[[model_provider]]\nname = \"x\"\n";
        let err = run(Some(ORIG), &installed, &current).unwrap_err();
        assert!(err.contains("model_provider changed"), "{err}");
        // and the managed entry as an array of tables is refused too
        let installed = wire("", Some("demo/m"));
        let current = installed.replace(
            "[model_providers.magpie-rust]",
            "[[model_providers.magpie-rust]]",
        );
        assert!(
            run(None, &installed, &current)
                .unwrap_err()
                .contains("model_providers.magpie-rust changed")
        );
        // unrelated arrays of tables are kept
        let orig = "[[skills]]\nname = \"a\"\n";
        let installed = wire(orig, None);
        let current = format!("{installed}\n[[skills]]\nname = \"b\"\n");
        let out = text(run(Some(orig), &installed, &current).unwrap());
        let doc: DocumentMut = out.parse().unwrap();
        assert_eq!(doc["skills"].as_array_of_tables().unwrap().len(), 2);
        assert!(doc.get("openai_base_url").is_none());
    }

    #[test]
    fn an_existing_entry_and_crlf_come_back() {
        // The original already had a magpie-rust provider; connect replaced it.
        let orig = "model = \"o3\"\r\n\r\n[model_providers.magpie-rust]\r\nname = \"Mine\" # keep\r\nbase_url = \"http://127.0.0.1:1/v1\"\r\n";
        let installed = wire(orig, Some("demo/m"));
        let current = installed.replace(
            "model = \"demo/m\"\r\n",
            "model = \"demo/m\"\r\napproval_policy = \"never\"\r\n",
        );
        let out = text(run(Some(orig), &installed, &current).unwrap());
        assert!(!out.replace("\r\n", "").contains('\n'), "{out:?}");
        let doc: DocumentMut = out.parse().unwrap();
        assert_eq!(doc["model"].as_str(), Some("o3"));
        assert_eq!(doc["approval_policy"].as_str(), Some("never"));
        assert_eq!(
            doc["model_providers"]["magpie-rust"]["name"].as_str(),
            Some("Mine")
        );
        assert!(out.contains("# keep"), "{out}");
    }
}
