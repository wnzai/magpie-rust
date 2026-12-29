//! Reversible edits to the two settings magpie-rust manages in Freefall's
//! `~/.config/freefall/config.toml`: top-level `provider` and
//! `base_urls.openai-compatible`. Everything else, including comments and
//! `[keys]`, stays as written. Errors never contain configuration values.

use toml_edit::{DocumentMut, Item, Table, Value};

const PROVIDER: &str = "provider";
const BASE_URLS: &str = "base_urls";
const COMPATIBLE: &str = "openai-compatible";

const CHARS: &str = "unsupported characters or mixed line endings in Freefall config.toml";
const PARSE: &str = "Freefall config.toml is not valid TOML";
const UNSUPPORTED: &str =
    "unsupported layout for settings magpie-rust manages in Freefall config.toml";
const INPUT: &str = "invalid model or gateway address for Freefall config.toml";
const DRIFT: &str = "settings magpie-rust wrote to Freefall config.toml changed since connect; restore them by hand";
const STATE: &str = "saved Freefall config.toml state is inconsistent";

/// Line endings of a document magpie-rust can write back unchanged.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Endings {
    Lf,
    Crlf,
}

/// Returns `input` with Freefall's planner pointed at the gateway. `model`
/// already starts with `openai-compatible:` and `base` ends with
/// `/agent/freefall/v1`. Refuses any file it could not restore exactly.
pub(super) fn edit(input: &str, model: &str, base: &str) -> Result<String, &'static str> {
    let valid = |v: &str, ok: bool| {
        ok && v.trim() == v && !v.chars().any(|c| c.is_control() || bad_char(c))
    };
    if !valid(
        model,
        model
            .strip_prefix("openai-compatible:")
            .is_some_and(|m| !m.is_empty()),
    ) || !valid(
        base,
        (base.starts_with("http://") || base.starts_with("https://"))
            && base.ends_with("/agent/freefall/v1"),
    ) {
        return Err(INPUT);
    }
    let (mut text, endings) = normalize(input)?;
    // toml_edit glues a key added after an unterminated last line onto it
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    let mut doc = parse(&text)?;
    check_layout(&doc)?;
    set_value(doc.as_table_mut(), PROVIDER, model);
    if !doc.contains_key(BASE_URLS) {
        doc.insert(BASE_URLS, Item::Table(Table::new()));
    }
    let urls = doc[BASE_URLS].as_table_like_mut().ok_or(UNSUPPORTED)?;
    match urls.get_mut(COMPATIBLE).and_then(Item::as_value_mut) {
        Some(old) => {
            let decor = old.decor().clone();
            *old = Value::from(base);
            *old.decor_mut() = decor;
        }
        None => {
            urls.insert(COMPATIBLE, toml_edit::value(base));
        }
    }
    let applied = denormalize(doc.to_string(), endings);
    // Never hand back an edit that a later restore could not undo exactly.
    if restore(input, &applied, &applied).ok().as_deref() != Some(input)
        || rebuild(input, &applied, &applied).ok().as_deref() != Some(input)
    {
        return Err(UNSUPPORTED);
    }
    Ok(applied)
}

/// Puts `provider` and `base_urls.openai-compatible` in `current` back as
/// they were in `original`, where `applied` is what [`edit`] wrote. An
/// unchanged file comes back byte for byte; other changes made since are
/// kept. Any change to either managed value refuses the whole restore.
pub(super) fn restore(
    original: &str,
    applied: &str,
    current: &str,
) -> Result<String, &'static str> {
    if rebuild(original, applied, applied).map_err(|_| STATE)? != original {
        return Err(STATE);
    }
    if current == applied {
        return Ok(original.to_owned());
    }
    rebuild(original, applied, current)
}

fn rebuild(original: &str, applied: &str, current: &str) -> Result<String, &'static str> {
    let (orig_text, orig_end) = normalize(original).map_err(|_| STATE)?;
    let (app_text, app_end) = normalize(applied).map_err(|_| STATE)?;
    let orig = parse(&orig_text).map_err(|_| STATE)?;
    let app = parse(&app_text).map_err(|_| STATE)?;
    if orig_end != app_end && !orig_text.is_empty() {
        return Err(STATE);
    }
    let wrote_provider = managed(&app, PROVIDER).ok_or(STATE)?;
    let wrote_base = managed_base(&app).ok_or(STATE)?;
    let (mut text, endings) = normalize(current)?;
    let unterminated = !text.is_empty() && !text.ends_with('\n');
    if unterminated {
        text.push('\n');
    }
    let mut doc = parse(&text)?;
    // Compare the whole value, its comment included, as edit left it.
    if managed(&doc, PROVIDER) != Some(wrote_provider) || managed_base(&doc) != Some(wrote_base) {
        return Err(DRIFT);
    }
    // toml_edit stores leading comments on the *key*, not the value.
    // Removing an inserted key/table would otherwise drop later notes.
    if !orig.contains_key(PROVIDER) {
        check_key_notes(doc.as_table(), app.as_table(), PROVIDER)?;
    }
    if managed_base(&orig).is_none() {
        let now = doc[BASE_URLS].as_table_like().ok_or(DRIFT)?;
        let before = app[BASE_URLS].as_table_like().ok_or(STATE)?;
        check_key_notes(now, before, COMPATIBLE)?;
        if !orig.contains_key(BASE_URLS) && now.len() == 1 {
            let header = doc[BASE_URLS].as_table().ok_or(DRIFT)?;
            let previous = app[BASE_URLS].as_table().ok_or(STATE)?;
            if notes(header.decor()) != notes(previous.decor()) {
                return Err(DRIFT);
            }
        }
    }
    let root = doc.as_table_mut();
    match orig.get(PROVIDER).and_then(Item::as_value) {
        Some(was) => *root[PROVIDER].as_value_mut().ok_or(DRIFT)? = was.clone(),
        None => {
            root.remove(PROVIDER);
        }
    }
    let had_table = orig.contains_key(BASE_URLS);
    let was_base = orig
        .get(BASE_URLS)
        .and_then(Item::as_table_like)
        .and_then(|t| t.get(COMPATIBLE))
        .and_then(Item::as_value)
        .cloned();
    let urls = root[BASE_URLS].as_table_like_mut().ok_or(DRIFT)?;
    match was_base {
        Some(was) => {
            *urls
                .get_mut(COMPATIBLE)
                .and_then(Item::as_value_mut)
                .ok_or(DRIFT)? = was
        }
        None => {
            urls.remove(COMPATIBLE);
        }
    }
    if !had_table && urls.is_empty() {
        root.remove(BASE_URLS);
    }
    let mut out = doc.to_string();
    // The original's unterminated last line, which edit terminated, ends the
    // file again; a current file the user left unterminated stays so.
    let orig_open = !orig_text.is_empty() && !orig_text.ends_with('\n');
    if (orig_open || unterminated) && out.ends_with('\n') {
        let tail = orig_text.rsplit('\n').next().unwrap_or_default();
        if unterminated || out[..out.len() - 1].ends_with(tail) {
            out.pop();
        }
    }
    Ok(denormalize(out, endings))
}

pub(super) fn notes(decor: &toml_edit::Decor) -> [&str; 2] {
    [decor.prefix(), decor.suffix()].map(|v| v.and_then(|r| r.as_str()).unwrap_or_default().trim())
}

pub(super) fn check_key_notes(
    now: &dyn toml_edit::TableLike,
    before: &dyn toml_edit::TableLike,
    key: &str,
) -> Result<(), &'static str> {
    let a = now.key(key).ok_or(DRIFT)?;
    let b = before.key(key).ok_or(STATE)?;
    if notes(a.leaf_decor()) != notes(b.leaf_decor())
        || notes(a.dotted_decor()) != notes(b.dotted_decor())
    {
        return Err(DRIFT);
    }
    Ok(())
}

/// The managed value as written, comment and spacing included, if it is a
/// plain string.
fn managed(doc: &DocumentMut, key: &str) -> Option<String> {
    doc.get(key)
        .and_then(Item::as_value)
        .filter(|v| v.is_str())
        .map(ToString::to_string)
}

fn managed_base(doc: &DocumentMut) -> Option<String> {
    doc.get(BASE_URLS)
        .and_then(Item::as_table_like)
        .and_then(|t| t.get(COMPATIBLE))
        .and_then(Item::as_value)
        .filter(|v| v.is_str())
        .map(ToString::to_string)
}

fn check_layout(doc: &DocumentMut) -> Result<(), &'static str> {
    if let Some(item) = doc.get(PROVIDER)
        && !item.as_value().is_some_and(Value::is_str)
    {
        return Err(UNSUPPORTED);
    }
    if let Some(item) = doc.get(BASE_URLS) {
        // A table made only by [base_urls.x] headers has no place to add a
        // key, and an array of tables is a different setting altogether.
        let table_ok = match item {
            Item::Table(t) => t.is_dotted() || !t.is_implicit(),
            Item::Value(Value::InlineTable(_)) => true,
            _ => false,
        };
        if !table_ok {
            return Err(UNSUPPORTED);
        }
        if let Some(entry) = item.as_table_like().and_then(|t| t.get(COMPATIBLE))
            && !entry.as_value().is_some_and(Value::is_str)
        {
            return Err(UNSUPPORTED);
        }
    }
    Ok(())
}

pub(super) fn set_value(table: &mut Table, key: &str, value: &str) {
    match table.get_mut(key).and_then(Item::as_value_mut) {
        Some(old) => {
            let decor = old.decor().clone();
            *old = Value::from(value);
            *old.decor_mut() = decor;
        }
        None => {
            table.insert(key, toml_edit::value(value));
        }
    }
}

fn parse(text: &str) -> Result<DocumentMut, &'static str> {
    text.parse::<DocumentMut>().map_err(|_| PARSE)
}

/// Converts a uniformly CRLF document to LF for editing. Lone carriage
/// returns and mixed endings are refused.
pub(super) fn normalize(input: &str) -> Result<(String, Endings), &'static str> {
    if input.chars().any(bad_char) {
        return Err(CHARS);
    }
    let crlf = input.matches("\r\n").count();
    let lf = input.matches('\n').count();
    let cr = input.matches('\r').count();
    if cr != crlf || (crlf > 0 && crlf != lf) {
        return Err(CHARS);
    }
    if crlf > 0 {
        Ok((input.replace("\r\n", "\n"), Endings::Crlf))
    } else {
        Ok((input.to_owned(), Endings::Lf))
    }
}

pub(super) fn denormalize(text: String, endings: Endings) -> String {
    match endings {
        Endings::Lf => text,
        Endings::Crlf => text.replace('\n', "\r\n"),
    }
}

// A byte order mark or line separators that a reader could treat
// differently from toml_edit.
fn bad_char(c: char) -> bool {
    matches!(c, '\u{feff}' | '\u{2028}' | '\u{2029}' | '\u{85}')
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODEL: &str = "openai-compatible:demo/vision";
    const BASE: &str = "http://127.0.0.1:8787/agent/freefall/v1";

    fn wire(input: &str) -> Result<String, &'static str> {
        edit(input, MODEL, BASE)
    }

    const MINE: &str = "# my freefall settings\n\
provider = \"anthropic:claude-x\" # main\n\
voice = true\n\
\n\
[keys]\n\
anthropic = \"ANTHROPIC_API_KEY\"\n\
\n\
[base_urls]\n\
# local models\n\
ollama = \"http://localhost:11434\"\n\
openai-compatible = \"http://localhost:1234/v1\" # lm studio\n";

    #[test]
    fn never_delete_later_comments_attached_to_inserted_keys() {
        let original = "voice = true\n";
        let applied = wire(original).unwrap();
        for (old, new) in [
            ("provider =", "# mine\nprovider ="),
            ("[base_urls]", "# mine\n[base_urls]"),
            ("[base_urls]", "[base_urls] # mine"),
            ("openai-compatible =", "# mine\nopenai-compatible ="),
        ] {
            let edited = applied.replace(old, new);
            assert_ne!(edited, applied);
            assert_eq!(restore(original, &applied, &edited), Err(DRIFT));
        }
    }

    #[test]
    fn existing_values_change_in_place_with_comments_kept() {
        let applied = wire(MINE).unwrap();
        let expected = MINE
            .replace(
                "provider = \"anthropic:claude-x\" # main",
                &format!("provider = \"{MODEL}\" # main"),
            )
            .replace(
                "openai-compatible = \"http://localhost:1234/v1\" # lm studio",
                &format!("openai-compatible = \"{BASE}\" # lm studio"),
            );
        assert_eq!(applied, expected);
        assert_eq!(restore(MINE, &applied, &applied).unwrap(), MINE);
    }

    #[test]
    fn missing_values_are_added_and_removed_again() {
        for original in [
            "",
            "voice = true\n",
            "# only a comment\n",
            "[keys]\nopenai-compatible = \"OPENAI_COMPATIBLE_API_KEY\"\n",
            "[base_urls]\nollama = \"http://localhost:11434\"\n",
            "base_urls = { ollama = \"http://l\" }\nvoice = true\n",
            "base_urls.ollama = \"http://l\"\nvoice = true\n",
            "provider = \"openai\"\n",
        ] {
            let applied = wire(original).unwrap();
            let doc: DocumentMut = applied.parse().unwrap();
            assert_eq!(doc[PROVIDER].as_str(), Some(MODEL), "{original:?}");
            assert_eq!(
                doc[BASE_URLS][COMPATIBLE].as_str(),
                Some(BASE),
                "{original:?}"
            );
            assert_eq!(restore(original, &applied, &applied).unwrap(), original);
            // [keys] and other settings are never touched
            let before: DocumentMut = original.parse().unwrap();
            assert_eq!(
                before.get("keys").map(ToString::to_string),
                doc.get("keys").map(ToString::to_string)
            );
        }
    }

    #[test]
    fn uniform_crlf_round_trips_and_mixed_endings_are_refused() {
        let original = MINE.replace('\n', "\r\n");
        let applied = wire(&original).unwrap();
        assert_eq!(
            applied.matches('\n').count(),
            applied.matches("\r\n").count()
        );
        assert_eq!(restore(&original, &applied, &applied).unwrap(), original);
        let current = format!("{applied}editor = \"vim\"\r\n");
        let restored = restore(&original, &applied, &current).unwrap();
        assert_eq!(restored, format!("{original}editor = \"vim\"\r\n"));
        for bad in [
            "voice = true\r\nother = 1\n",
            "voice = true\rother = 1\n",
            "voice = true\r",
            "\u{feff}voice = true\n",
        ] {
            assert_eq!(wire(bad), Err(CHARS), "{bad:?}");
        }
        assert_eq!(
            restore(&original, &applied, &format!("{applied}x = 1\n")),
            Err(CHARS)
        );
    }

    #[test]
    fn edge_layouts_restore_exactly() {
        for original in [
            "",
            "\n",
            "\n\n",
            "voice = true",
            "provider = \"openai\"",
            "provider = \"openai\" # c",
            "# trailing comment only",
            "[base_urls]\nollama = \"http://l\"",
            "[base_urls]\nopenai-compatible = \"http://x/v1\"",
            "voice = true\r\n",
            "voice = true\r\nprovider = \"openai\"",
            "[keys]\r\nx = \"Y\"\r\n\r\n[base_urls]\r\nollama = \"http://l\"\r\n",
            // dotted keys, with and without the managed one
            "base_urls.ollama = \"http://l\"\n",
            "base_urls.openai-compatible = \"http://x/v1\"\nvoice = true\n",
            "base_urls.openai-compatible = \"http://x/v1\" # mine\r\nprovider = \"a\"\r\n",
            "[server]\nbase_urls.ollama = \"x\"\n",
            "base_urls = { openai-compatible = \"http://x/v1\", ollama = \"l\" }\n",
        ] {
            let applied = wire(original).unwrap_or_else(|e| panic!("{original:?}: {e}"));
            let doc: DocumentMut = applied.replace("\r\n", "\n").parse().unwrap();
            assert_eq!(doc[PROVIDER].as_str(), Some(MODEL), "{original:?}");
            assert_eq!(
                doc[BASE_URLS][COMPATIBLE].as_str(),
                Some(BASE),
                "{original:?}"
            );
            if original.contains("\r\n") {
                assert_eq!(
                    applied.matches('\n').count(),
                    applied.matches("\r\n").count()
                );
            }
            assert_eq!(
                restore(original, &applied, &applied).unwrap(),
                original,
                "{original:?}"
            );
            let nl = if original.contains("\r\n") {
                "\r\n"
            } else {
                "\n"
            };
            let current = format!("{applied}{nl}[speech]{nl}engine = \"local\"{nl}");
            let restored = restore(original, &applied, &current).unwrap();
            assert!(restored.ends_with(&format!("[speech]{nl}engine = \"local\"{nl}")));
            let back: DocumentMut = restored.replace("\r\n", "\n").parse().unwrap();
            let orig: DocumentMut = original.replace("\r\n", "\n").parse().unwrap();
            assert_eq!(
                back.get(PROVIDER).map(ToString::to_string),
                orig.get(PROVIDER).map(ToString::to_string)
            );
        }
    }

    #[test]
    fn unrelated_changes_since_connect_survive_restore() {
        let applied = wire(MINE).unwrap();
        let current =
            applied.replace("voice = true", "voice = false") + "\n[speech]\nengine = \"local\"\n";
        let restored = restore(MINE, &applied, &current).unwrap();
        assert_eq!(
            restored,
            MINE.replace("voice = true", "voice = false") + "\n[speech]\nengine = \"local\"\n"
        );
        // a table edit created is kept when the user added to it since
        let original = "voice = true\n";
        let applied = wire(original).unwrap();
        let current = applied.replace(
            &format!("{COMPATIBLE} = \"{BASE}\"\n"),
            &format!("{COMPATIBLE} = \"{BASE}\"\nollama = \"http://l\"\n"),
        );
        let restored = restore(original, &applied, &current).unwrap();
        let doc: DocumentMut = restored.parse().unwrap();
        assert!(doc.get(PROVIDER).is_none());
        assert_eq!(doc[BASE_URLS]["ollama"].as_str(), Some("http://l"));
        assert!(doc[BASE_URLS].get(COMPATIBLE).is_none());
    }

    #[test]
    fn reconnecting_keeps_the_first_original_restorable() {
        let first = wire(MINE).unwrap();
        let second = edit(&first, "openai-compatible:other/model", BASE).unwrap();
        assert!(second.contains("provider = \"openai-compatible:other/model\" # main"));
        assert_eq!(restore(MINE, &second, &second).unwrap(), MINE);
    }

    #[test]
    fn drift_in_a_managed_value_refuses_the_whole_restore() {
        let applied = wire(MINE).unwrap();
        let provider_line = format!("provider = \"{MODEL}\" # main");
        let base_line = format!("openai-compatible = \"{BASE}\" # lm studio");
        for changed in [
            applied.replace(&provider_line, "provider = \"anthropic:mine\" # main"),
            applied.replace(&provider_line, &format!("provider = \"{MODEL}\" # edited")),
            applied.replace(&format!("{provider_line}\n"), ""),
            applied.replace(&base_line, "openai-compatible = \"http://elsewhere/v1\""),
            applied.replace(&format!("{base_line}\n"), ""),
            applied.replace("[base_urls]", "[urls]"),
        ] {
            let err = restore(MINE, &applied, &changed).unwrap_err();
            assert!(matches!(err, DRIFT | PARSE), "{err}");
            assert!(!err.contains("claude") && !err.contains("localhost"));
        }
        assert_eq!(restore(MINE, &applied, "provider = ["), Err(PARSE));
    }

    #[test]
    fn inconsistent_saved_state_is_refused() {
        let applied = wire(MINE).unwrap();
        assert_eq!(restore("voice = 1\n", &applied, &applied), Err(STATE));
        assert_eq!(
            restore(MINE, "voice = true\n", "voice = true\n"),
            Err(STATE)
        );
        let tampered = applied.replace("voice = true", "voice = false");
        assert_eq!(restore(MINE, &tampered, &tampered), Err(STATE));
        assert_eq!(restore("x = \"\r\n", &applied, &applied), Err(STATE));
    }

    #[test]
    fn unsupported_layouts_are_refused() {
        for input in [
            "provider = 1\n",
            "provider = [\"a\"]\n",
            "[provider]\nname = \"x\"\n",
            "base_urls = \"http://x\"\n",
            "[[base_urls]]\nollama = \"x\"\n",
            "[base_urls.ollama]\nurl = \"x\"\n",
            "[base_urls]\nopenai-compatible = 1\n",
            "[base_urls.openai-compatible]\nurl = \"x\"\n",
        ] {
            assert_eq!(wire(input), Err(UNSUPPORTED), "{input:?}");
        }
        for input in ["provider = \"a\"\nprovider = \"b\"\n", "= x\n", "a = \"\n"] {
            assert_eq!(wire(input), Err(PARSE), "{input:?}");
        }
    }

    #[test]
    fn inputs_are_validated() {
        for (model, base) in [
            ("demo/vision", BASE),
            ("openai-compatible:", BASE),
            (" openai-compatible:m", BASE),
            ("openai-compatible:a\nb", BASE),
            (MODEL, "http://127.0.0.1:8787/v1"),
            (MODEL, "ftp://h/agent/freefall/v1"),
            (MODEL, "http://h/agent/freefall/v1\n"),
            (MODEL, "http://h/agent/freefall/v1 "),
        ] {
            assert_eq!(edit("", model, base), Err(INPUT), "{model:?} {base:?}");
        }
        let quoted = edit("", "openai-compatible:a\"b\\c", BASE).unwrap();
        let doc: DocumentMut = quoted.parse().unwrap();
        assert_eq!(doc[PROVIDER].as_str(), Some("openai-compatible:a\"b\\c"));
    }
}
