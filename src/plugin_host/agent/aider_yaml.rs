//! Conservative editor for the four top-level keys magpie-rust manages in
//! Aider's `.aider.conf.yml`. It understands a small block-mapping subset of
//! YAML, line by line, and refuses anything it cannot edit or restore without
//! guessing. Errors never contain configuration values.

use std::collections::BTreeSet;

const MODEL: &str = "model";
const BASE: &str = "openai-api-base";
const KEY: &str = "openai-api-key";
const WARNINGS: &str = "show-model-warnings";
const KEYS: [&str; 4] = [MODEL, BASE, KEY, WARNINGS];
// Spellings that an option parser could read as one of the managed keys.
const ALIASES: [&str; 3] = ["openai_api_base", "openai_api_key", "show_model_warnings"];

const CHARS: &str = "unsupported characters or mixed line endings in .aider.conf.yml";
const UNSUPPORTED: &str = "unsupported or ambiguous YAML structure in .aider.conf.yml";
const DUPLICATE: &str = "duplicate or ambiguous top-level key in .aider.conf.yml";
const VALUE: &str = "unsupported value for a key magpie-rust manages in .aider.conf.yml";
const INPUT: &str = "invalid model, gateway address or key for .aider.conf.yml";
const DRIFT: &str =
    "keys magpie-rust wrote to .aider.conf.yml changed since connect; restore them by hand";
const STATE: &str = "saved .aider.conf.yml state is inconsistent";

pub(super) struct Line<'a> {
    pub(super) text: &'a str,
    // "", "\n" or "\r\n"
    pub(super) end: &'a str,
}

// What may follow a value on later lines.
#[derive(Clone, Copy, PartialEq)]
enum Next {
    // an empty value: a nested block may follow
    Open,
    // a block scalar's content
    Block,
    // nothing: the value is complete on its line
    Done,
}

#[derive(Clone, Copy, PartialEq)]
enum Level {
    Map,
    Seq,
}

// Indentation of the nested blocks of one top-level entry.
#[derive(Default)]
struct Nest {
    levels: Vec<(usize, Level)>,
    open: bool,
    // a block scalar: its parent's indentation and its content's, once seen
    block: Option<(usize, Option<usize>)>,
}

pub(super) struct Doc<'a> {
    pub(super) lines: Vec<Line<'a>>,
    pub(super) nl: &'static str,
    // line index of each managed key, in the order the scan was given them
    pub(super) entries: Vec<Option<usize>>,
    // the last top-level value is a block scalar, whose content a new line
    // terminator could change
    pub(super) last_block: bool,
}

/// Returns `input` with Aider pointed at the gateway. `model` already has the
/// `openai/` prefix and `base` ends with `/v1`. Existing managed keys are
/// replaced in place, keeping their comments; missing ones are appended.
pub(super) fn edit(
    input: &str,
    model: &str,
    base: &str,
    key: &str,
) -> Result<String, &'static str> {
    for value in [model, base, key] {
        if value.is_empty()
            || value.trim() != value
            || value.chars().any(|c| c.is_control() || bad_char(c))
        {
            return Err(INPUT);
        }
    }
    let doc = parse(input)?;
    let values = [quote(model), quote(base), quote(key), "false".to_owned()];
    let mut out = String::with_capacity(input.len() + 160);
    for (i, line) in doc.lines.iter().enumerate() {
        match managed_at(&doc, i) {
            Some(k) => out.push_str(&managed_line(line.text, k, &values[k])),
            None => out.push_str(line.text),
        }
        out.push_str(line.end);
    }
    let missing: Vec<usize> = (0..KEYS.len())
        .filter(|&k| doc.entries[k].is_none())
        .collect();
    if !missing.is_empty() {
        if doc.lines.last().is_some_and(|l| l.end.is_empty()) {
            if doc.last_block {
                return Err(UNSUPPORTED);
            }
            out.push_str(doc.nl);
        }
        for k in missing {
            out.push_str(KEYS[k]);
            out.push_str(": ");
            out.push_str(&values[k]);
            out.push_str(doc.nl);
        }
    }
    Ok(out)
}

/// Puts the four managed keys of `current` back as they were in `original`,
/// where `applied` is what [`edit`] wrote. An unchanged file comes back byte
/// for byte; other changes made since are kept. Any change to a managed key
/// refuses the whole restore.
pub(super) fn restore(
    original: &str,
    applied: &str,
    current: &str,
) -> Result<String, &'static str> {
    let orig = parse(original).map_err(|_| STATE)?;
    let app = parse(applied).map_err(|_| STATE)?;
    if app.entries.iter().any(Option::is_none)
        || rebuild(&orig, &app, &app).map_err(|_| STATE)? != original
    {
        return Err(STATE);
    }
    if current == applied {
        return Ok(original.to_owned());
    }
    let cur = parse(current)?;
    rebuild(&orig, &app, &cur)
}

fn rebuild(orig: &Doc, app: &Doc, cur: &Doc) -> Result<String, &'static str> {
    for k in 0..KEYS.len() {
        let wrote = app.entries[k].map(|i| app.lines[i].text);
        if cur.entries[k].map(|i| cur.lines[i].text) != wrote {
            return Err(DRIFT);
        }
    }
    let mut out = String::new();
    for (i, line) in cur.lines.iter().enumerate() {
        match managed_at(cur, i) {
            Some(k) => {
                if let Some(j) = orig.entries[k] {
                    out.push_str(orig.lines[j].text);
                    out.push_str(line.end);
                }
            }
            None => {
                out.push_str(line.text);
                out.push_str(line.end);
            }
        }
    }
    // edit terminated an unterminated last line before appending keys
    if orig.entries.iter().any(Option::is_none)
        && let Some(last) = orig.lines.last()
        && last.end.is_empty()
        && let Some(head) = out
            .strip_suffix(cur.nl)
            .and_then(|s| s.strip_suffix(last.text))
        && (head.is_empty() || head.ends_with('\n'))
    {
        out.truncate(out.len() - cur.nl.len());
    }
    Ok(out)
}

fn managed_at(doc: &Doc, line: usize) -> Option<usize> {
    doc.entries.iter().position(|e| *e == Some(line))
}

fn parse(input: &str) -> Result<Doc<'_>, &'static str> {
    scan(input, &KEYS, &ALIASES)
}

/// Checks `input` against the conservative block-mapping subset. `keys` are
/// top-level keys whose values must be one-line scalars with nothing nested
/// under them; `aliases` are spellings refused as ambiguous.
pub(super) fn scan<'a>(
    input: &'a str,
    keys: &[&str],
    aliases: &[&str],
) -> Result<Doc<'a>, &'static str> {
    // PyYAML rejects tabs in many places Aider users would not expect
    if input.chars().any(|c| c == '\t' || bad_char(c)) {
        return Err(CHARS);
    }
    let mut lines = Vec::new();
    let (mut lf, mut crlf) = (false, false);
    let mut rest = input;
    while !rest.is_empty() {
        let (raw, end, next) = match rest.find('\n') {
            Some(i) => (&rest[..i], "\n", &rest[i + 1..]),
            None => (rest, "", ""),
        };
        let (text, end) = match raw.strip_suffix('\r') {
            Some(text) if !end.is_empty() => (text, "\r\n"),
            _ => (raw, end),
        };
        if text.contains('\r') {
            return Err(CHARS);
        }
        lf |= end == "\n";
        crlf |= end == "\r\n";
        lines.push(Line { text, end });
        rest = next;
    }
    if lf && crlf {
        return Err(CHARS);
    }
    let mut seen = BTreeSet::new();
    let mut entries = vec![None; keys.len()];
    // None before the first entry; Some(true) inside a managed one
    let mut managed: Option<bool> = None;
    let mut nest = Nest::default();
    // a compact sequence may follow at column 0
    let mut compact = false;
    for (i, line) in lines.iter().enumerate() {
        let text = line.text;
        let body = text.trim_start_matches(' ');
        if body.is_empty() {
            continue;
        }
        let n = text.len() - body.len();
        if let Some((parent, content)) = nest.block {
            if content.map_or(n > parent, |c| n >= c) {
                nest.block = Some((parent, Some(content.unwrap_or(n))));
                continue;
            }
            nest.block = None;
            if n > parent && !body.starts_with('#') {
                return Err(UNSUPPORTED);
            }
        }
        if body.starts_with('#') {
            continue;
        }
        if n > 0 {
            match managed {
                Some(true) => return Err(VALUE),
                Some(false) => nest.line(n, body)?,
                None => return Err(UNSUPPORTED),
            }
            compact = false;
            continue;
        }
        if body == "-" || body.starts_with("- ") {
            match managed {
                Some(true) => return Err(VALUE),
                _ if compact => {}
                _ => return Err(UNSUPPORTED),
            }
            nest = Nest {
                levels: vec![(0, Level::Seq)],
                ..Nest::default()
            };
            nest.item(0, body)?;
            continue;
        }
        let (name, value) = split_key(text).ok_or(UNSUPPORTED)?;
        if aliases.contains(&name) || !seen.insert(name) {
            return Err(DUPLICATE);
        }
        nest = Nest {
            levels: vec![(0, Level::Map)],
            ..Nest::default()
        };
        if let Some(k) = keys.iter().position(|k| *k == name) {
            scalar_end(value)?;
            entries[k] = Some(i);
            managed = Some(true);
            compact = false;
        } else {
            managed = Some(false);
            nest.value(0, value)?;
            compact = nest.open;
        }
    }
    let last_block = nest.block.is_some();
    Ok(Doc {
        lines,
        nl: if crlf { "\r\n" } else { "\n" },
        entries,
        last_block,
    })
}

// Characters YAML 1.1 readers treat as line breaks or refuse outright.
pub(super) fn bad_char(c: char) -> bool {
    matches!(
        c,
        '\u{0}'..='\u{8}'
            | '\u{b}'
            | '\u{c}'
            | '\u{e}'..='\u{1f}'
            | '\u{7f}'..='\u{9f}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{feff}'
            | '\u{fffe}'
            | '\u{ffff}'
    )
}

/// A plain top-level key: `name:` followed by a space or the line end.
/// Returns the key and the rest of the line after the separating blanks.
pub(super) fn split_key(text: &str) -> Option<(&str, &str)> {
    let end = text
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')))
        .unwrap_or(text.len());
    let name = &text[..end];
    if !name.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    let rest = text[end..].strip_prefix(':')?;
    // PyYAML, which Aider uses, rejects a tab as the separator
    if !(rest.is_empty() || rest.starts_with(' ')) {
        return None;
    }
    Some((name, rest.trim_start_matches([' ', '\t'])))
}

/// End of a managed key's single-line scalar in `value`; the rest may only be
/// blanks and a comment.
pub(super) fn scalar_end(value: &str) -> Result<usize, &'static str> {
    let end = match value.chars().next() {
        None | Some('#') => return Ok(0),
        Some(q @ ('"' | '\'')) => quoted_end(value, q).ok_or(VALUE)?,
        Some('-' | '?' | ':') if value[1..].starts_with([' ', '\t']) || value.len() == 1 => {
            return Err(VALUE);
        }
        Some(c) if ",[]{}&*!|>%@`".contains(c) || value.starts_with("<<") => {
            return Err(VALUE);
        }
        Some(_) => {
            let stop = value
                .find(" #")
                .into_iter()
                .chain(value.find("\t#"))
                .min()
                .unwrap_or(value.len());
            let plain = value[..stop].trim_end_matches([' ', '\t']);
            if plain.contains(": ") || plain.contains(":\t") || plain.ends_with(':') {
                return Err(VALUE);
            }
            return Ok(plain.len());
        }
    };
    let tail = &value[end..];
    let after = tail.trim_start_matches([' ', '\t']);
    if after.is_empty() || (after.starts_with('#') && after.len() < tail.len()) {
        Ok(end)
    } else {
        Err(VALUE)
    }
}

fn quoted_end(value: &str, quote: char) -> Option<usize> {
    let bytes = value.as_bytes();
    let q = quote as u8;
    let mut i = 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if q == b'"' => i += 1,
            b'\'' if q == b'\'' && bytes.get(i + 1) == Some(&b'\'') => i += 1,
            b if b == q => return Some(i + 1),
            _ => {}
        }
        i += 1;
    }
    None
}

impl Nest {
    /// An indented line of an unmanaged entry, at indentation `n`. Only
    /// sequence items and `key: value` lines at known indentations are
    /// accepted; plain multi-line scalars are refused.
    fn line(&mut self, n: usize, body: &str) -> Result<(), &'static str> {
        let item = body == "-" || body.starts_with("- ");
        let kind = if item { Level::Seq } else { Level::Map };
        while self.levels.last().is_some_and(|&(i, _)| i > n) {
            self.levels.pop();
            self.open = false;
        }
        // a mapping key after a compact sequence at its own indentation
        let len = self.levels.len();
        if kind == Level::Map
            && len >= 2
            && self.levels[len - 1] == (n, Level::Seq)
            && self.levels[len - 2] == (n, Level::Map)
        {
            self.levels.pop();
            self.open = false;
        }
        let &(top, top_kind) = self.levels.last().ok_or(UNSUPPORTED)?;
        if n > top || (n == top && top_kind == Level::Map && kind == Level::Seq) {
            if !self.open {
                return Err(UNSUPPORTED);
            }
            self.levels.push((n, kind));
        } else if n < top || top_kind != kind {
            return Err(UNSUPPORTED);
        }
        if item {
            self.item(n, body)
        } else {
            let (_, value) = split_key(body).ok_or(UNSUPPORTED)?;
            self.value(n, value)
        }
    }

    /// A sequence item `- ...` whose dash is at column `n`.
    fn item(&mut self, n: usize, body: &str) -> Result<(), &'static str> {
        let rest = body[1..].trim_start_matches(' ');
        let col = n + body.len() - rest.len();
        if rest.is_empty() || rest.starts_with('#') {
            self.open = true;
            return Ok(());
        }
        if rest.starts_with(['-', '?']) {
            return Err(UNSUPPORTED);
        }
        match split_key(rest) {
            Some((_, value)) => {
                self.levels.push((col, Level::Map));
                self.value(col, value)
            }
            None => self.value(n, rest),
        }
    }

    /// The value after a key or dash on a line indented `parent`.
    fn value(&mut self, parent: usize, value: &str) -> Result<(), &'static str> {
        let next = other_value(value)?;
        self.open = next == Next::Open;
        if next == Next::Block {
            self.block = Some((parent, None));
        }
        Ok(())
    }
}

/// Checks the one-line start of a value magpie-rust leaves alone, and says
/// what indented lines may follow it. Anchors, aliases and tags are refused.
fn other_value(value: &str) -> Result<Next, &'static str> {
    match value.chars().next() {
        None | Some('#') => Ok(Next::Open),
        Some('[' | '{') => flow_closed(value).map(|()| Next::Done),
        Some('|' | '>') => {
            let flags = &value[1..];
            let rest = flags.trim_start_matches(|c: char| matches!(c, '+' | '-' | '1'..='9'));
            let after = rest.trim_start_matches(' ');
            // at most a chomping and an indentation indicator (`+2`); a
            // comment after them may be any length
            let header = &flags[..flags.len() - rest.len()];
            if header.len() > 2
                || header.matches(['+', '-']).count() > 1
                || header.matches(|c: char| c.is_ascii_digit()).count() > 1
                || !(after.is_empty() || (after.starts_with('#') && after.len() < rest.len()))
            {
                return Err(UNSUPPORTED);
            }
            Ok(Next::Block)
        }
        Some(_) => scalar_end(value)
            .map(|_| Next::Done)
            .map_err(|_| UNSUPPORTED),
    }
}

/// A flow collection must close on its own line, followed only by a comment.
fn flow_closed(value: &str) -> Result<(), &'static str> {
    let mut brackets = Vec::new();
    let mut quote = None;
    let mut prev = ' ';
    let mut chars = value.char_indices();
    while let Some((i, c)) = chars.next() {
        match (quote, c) {
            (Some('"'), '\\') => {
                chars.next();
            }
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '[') => brackets.push(']'),
            (None, '{') => brackets.push('}'),
            (None, ']' | '}') => {
                if brackets.pop() != Some(c) {
                    return Err(UNSUPPORTED);
                }
                if brackets.is_empty() {
                    return match scalar_end(&format!("\"\"{}", &value[i + 1..])) {
                        Ok(_) => Ok(()),
                        Err(_) => Err(UNSUPPORTED),
                    };
                }
            }
            (None, '#') if prev == ' ' || prev == '\t' => return Err(UNSUPPORTED),
            _ => {}
        }
        prev = c;
    }
    Err(UNSUPPORTED)
}

pub(super) fn quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        if matches!(c, '"' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

fn managed_line(text: &str, k: usize, value: &str) -> String {
    let rest = text[KEYS[k].len() + 1..].trim_start_matches([' ', '\t']);
    let end = scalar_end(rest).unwrap_or(rest.len());
    let suffix = &rest[end..];
    if end == 0 && !suffix.is_empty() {
        format!("{}: {value} {suffix}", KEYS[k])
    } else {
        format!("{}: {value}{suffix}", KEYS[k])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRETS: [&str; 4] = ["sk-mine", "magpie-rust-aider", "gpt-5", "deepseek"];

    fn wire(input: &str) -> Result<String, &'static str> {
        edit(
            input,
            "openai/deepseek/pro",
            "http://127.0.0.1:3425/v1",
            "magpie-rust-aider",
        )
    }

    const APPENDED: &str = "model: \"openai/deepseek/pro\"\nopenai-api-base: \"http://127.0.0.1:3425/v1\"\nopenai-api-key: \"magpie-rust-aider\"\nshow-model-warnings: false\n";

    const MINE: &str = "# my aider settings\n\
model: gpt-5 # main\n\
openai-api-base: 'https://api.openai.com/v1'\n\
openai-api-key: sk-mine\n\
show-model-warnings: true\n\
dark-mode: true\n\
read:\n  - CONVENTIONS.md\n\
note: \"model: not a key\"\n\
# model: old\n\
prompt: |\n  model: fake\n  more\n\
nested:\n  inner: |+2 # a long comment after the block flags is fine\n      model: x\n  other: 1\n";

    #[test]
    fn empty_file_gets_four_keys_and_restores_to_nothing() {
        let applied = wire("").unwrap();
        assert_eq!(applied, APPENDED);
        assert_eq!(restore("", &applied, &applied).unwrap(), "");
        let other = wire("dark-mode: true\n").unwrap();
        assert_eq!(other, format!("dark-mode: true\n{APPENDED}"));
    }

    #[test]
    fn existing_keys_are_replaced_in_place_with_comments_kept() {
        let applied = wire(MINE).unwrap();
        let expected = MINE
            .replace(
                "model: gpt-5 # main",
                "model: \"openai/deepseek/pro\" # main",
            )
            .replace(
                "openai-api-base: 'https://api.openai.com/v1'",
                "openai-api-base: \"http://127.0.0.1:3425/v1\"",
            )
            .replace(
                "openai-api-key: sk-mine",
                "openai-api-key: \"magpie-rust-aider\"",
            )
            .replace("show-model-warnings: true", "show-model-warnings: false");
        assert_eq!(applied, expected);
        assert_eq!(restore(MINE, &applied, &applied).unwrap(), MINE);
    }

    #[test]
    fn line_endings_and_missing_final_newline_round_trip() {
        for original in [
            "a: 1",
            "a: 1\r\nb: 2\r\n",
            "model: gpt-5",
            "a: 1\r\nmodel: x",
            "# only a comment",
            "\n\n",
            "read:\n- a.md\n- b.md\n",
            "a: |\n  x\n",
        ] {
            let applied = wire(original).unwrap();
            if original.contains("\r\n") {
                assert_eq!(
                    applied.matches('\n').count(),
                    applied.matches("\r\n").count()
                );
            }
            assert_eq!(restore(original, &applied, &applied).unwrap(), original);
            // an unrelated change made since stays
            let nl = if original.contains("\r\n") {
                "\r\n"
            } else {
                "\n"
            };
            let current = format!("{applied}extra: 1{nl}");
            let restored = restore(original, &applied, &current).unwrap();
            assert!(
                restored.ends_with(&format!("extra: 1{nl}")),
                "{original:?}: {restored:?}"
            );
            assert!(!restored.contains("magpie-rust-aider"));
        }
    }

    #[test]
    fn unrelated_changes_since_connect_survive_restore() {
        let applied = wire(MINE).unwrap();
        let current = applied
            .replace("dark-mode: true", "dark-mode: false")
            .replace("  - CONVENTIONS.md\n", "  - CONVENTIONS.md\n  - NOTES.md\n")
            + "editor: vim\n";
        let expected = MINE
            .replace("dark-mode: true", "dark-mode: false")
            .replace("  - CONVENTIONS.md\n", "  - CONVENTIONS.md\n  - NOTES.md\n")
            + "editor: vim\n";
        assert_eq!(restore(MINE, &applied, &current).unwrap(), expected);
        // keys appended by edit are removed again, wherever they now are
        let original = "dark-mode: true\n";
        let applied = wire(original).unwrap();
        let current = format!("# added\n{applied}");
        assert_eq!(
            restore(original, &applied, &current).unwrap(),
            "# added\ndark-mode: true\n"
        );
    }

    #[test]
    fn reconnecting_keeps_the_first_original_restorable() {
        let first = wire(MINE).unwrap();
        let second = edit(&first, "openai/other/flash", "http://[::1]:9/v1", "k2").unwrap();
        assert!(second.contains("model: \"openai/other/flash\" # main"));
        assert_eq!(restore(MINE, &second, &second).unwrap(), MINE);
    }

    #[test]
    fn any_drift_in_a_managed_key_refuses_the_whole_restore() {
        let applied = wire(MINE).unwrap();
        let lines: Vec<&str> = applied
            .lines()
            .filter(|l| KEYS.iter().any(|k| l.starts_with(&format!("{k}:"))))
            .collect();
        assert_eq!(lines.len(), 4);
        for line in lines {
            let key = line.split(':').next().unwrap();
            for changed in [
                applied.replace(line, &format!("{key}: sk-mine")),
                applied.replace(&format!("{line}\n"), ""),
                applied.replace(line, &format!("{line} # edited")),
                applied.replace(line, &format!("{line}\n{line}")),
                applied.replace(line, &format!("{}: gpt-5", key.replace('-', "_"))),
            ] {
                let err = restore(MINE, &applied, &changed).unwrap_err();
                assert!(SECRETS.iter().all(|s| !err.contains(s)), "{err}");
            }
        }
        assert_eq!(
            restore(
                MINE,
                &applied,
                &applied.replace("magpie-rust-aider", "sk-new")
            ),
            Err(DRIFT)
        );
    }

    #[test]
    fn inconsistent_saved_state_is_refused() {
        let applied = wire(MINE).unwrap();
        assert_eq!(restore("other: 1\n", &applied, &applied), Err(STATE));
        assert_eq!(restore(MINE, "model: x\n", "model: x\n"), Err(STATE));
        assert_eq!(restore(MINE, "- a\n", "- a\n"), Err(STATE));
        let tampered = applied.replace("dark-mode: true", "dark-mode: no");
        assert_eq!(restore(MINE, &tampered, &tampered), Err(STATE));
    }

    #[test]
    fn unsupported_structures_are_refused() {
        for input in [
            "---\nmodel: x\n",
            "a: 1\n---\nb: 2\n",
            "a: 1\n...\n",
            "%YAML 1.2\n---\na: 1\n",
            "- a\n",
            "a: 1\n- x\n",
            "{model: x}\n",
            "[a]\n",
            "\"model\": x\n",
            "'model': x\n",
            "? model\n: x\n",
            "<<: *base\n",
            "  a: 1\n",
            "a b: 1\n",
            "a:b\n",
            "a: 1\na: 2\n",
            "model: x\nmodel: y\n",
            "openai_api_key: sk-mine\n",
            "show_model_warnings: true\n",
            "a: [1,\n  2]\n",
            "a: [1,\nmodel: x]\n",
            "a: {b: c # x\n  }\n",
            "a: \"open\n  close\"\n",
            "a: 'it''s\n",
            "read:\n- [a,\nmodel: x]\n",
            "read:\n- - a\n",
            "a: |\n  x",
            "a: &anchor x\n",
            "b: *anchor\n",
            "c: !!str 1\n",
            "<<: *base\n",
            "a: x\n  continued\n",
            "a: x: y\n",
            "a: |2-x\n",
            "a: [1, 2}\n",
            "a: {b: [a, b}}\n",
            "a: |+-\n  x\n",
            "a: |22\n  x\n",
            "a:\n  b: \"open\nmodel: x\"\n",
            "a:\n  b: [1,\nmodel: x]\n",
            "read:\n  - 'o\nopenai-api-key: k'\n",
            "a:\n  ? b\n",
            "a: >-\n  f\n note: {a: b}\n",
            "a: |\n  blk\n map-tokens: true\n",
            "dark-mode:\n  - a\n note: x\n",
            "note:\n  - a\n- a\n",
            "b: <<\n",
            "a: 1\n openai-api-key: k\n",
            "a: {b: c}\n model: x\n",
        ] {
            let err = wire(input).unwrap_err();
            assert!(
                matches!(err, UNSUPPORTED | DUPLICATE | VALUE),
                "{input:?}: {err}"
            );
        }
        for input in [
            "\u{feff}a: 1\n",
            "a: 1\u{2028}model: x\n",
            "a: 1\u{85}\n",
            "a: 1\rmodel: x\n",
            "a: 1\r\nb: 2\n",
            "a: \u{0}\n",
            "a: 1\r",
            "a:\tx\n",
            "a:\n\t- x\n",
            "a: b\t# c\n",
            "model: gpt-5\t# tab comment\n",
        ] {
            assert_eq!(wire(input), Err(CHARS), "{input:?}");
        }
    }

    #[test]
    fn managed_values_must_be_single_line_scalars() {
        for input in [
            "model:\n",
            "model: # pick later\n",
            "model: 'it''s' # c\n",
            "model: \"a\\\"b\" # c\n",
            "model: a#b\n",
            "model: x\n  # indented comment\n",
        ] {
            let applied = wire(input).unwrap();
            assert!(
                applied.starts_with("model: \"openai/deepseek/pro\""),
                "{input:?}: {applied:?}"
            );
            assert_eq!(restore(input, &applied, &applied).unwrap(), input);
        }
        assert_eq!(
            wire("model: # pick later\n").unwrap().lines().next(),
            Some("model: \"openai/deepseek/pro\" # pick later")
        );
        for input in [
            "model: |\n  x\n",
            "model: >-\n  x\n",
            "model: &m x\nother: *m\n",
            "model: *m\n",
            "model: !!str x\n",
            "model: [a]\n",
            "model: {a: b}\n",
            "model: a: b\n",
            "model: a:\n",
            "model: x\n  y\n",
            "model:\n  - a\n",
            "model:\n- a\n",
            "model:\n  sub: 1\n",
            "model: \"open\n",
            "model: 'x' y\n",
            "model: \"x\"# c\n",
        ] {
            assert_eq!(wire(input), Err(VALUE), "{input:?}");
        }
    }

    #[test]
    fn unrelated_values_are_left_untouched() {
        let original = "c: 1\nd: [1, \"]\", {e: f}] # ok\n\
read:\n- a.md\n- key: v\n  more: 1\n# done\ng: >\n  folded\n\n  text\nh: 'x # not a comment'\n";
        let applied = wire(original).unwrap();
        assert_eq!(applied, format!("{original}{APPENDED}"));
        assert_eq!(restore(original, &applied, &applied).unwrap(), original);
    }

    #[test]
    fn many_distinct_keys_round_trip_and_detect_a_final_duplicate() {
        let mut original = String::new();
        for i in 0..47_000 {
            original.push_str(&format!("k{i:06}: v\n"));
        }
        assert!((500 * 1024..512 * 1024).contains(&original.len()));
        let applied = wire(&original).unwrap();
        assert_eq!(restore(&original, &applied, &applied).unwrap(), original);
        original.push_str("k000000: again\n");
        assert_eq!(wire(&original), Err(DUPLICATE));
    }

    #[test]
    fn inputs_are_validated_and_quoted() {
        let applied = edit("", "openai/a\"b\\c", "http://h/v1", "k").unwrap();
        assert!(applied.starts_with("model: \"openai/a\\\"b\\\\c\"\n"));
        for bad in [
            "",
            " x",
            "x ",
            "a\nb",
            "a\rb",
            "a\tb",
            "a\u{2028}b",
            "a\u{7f}b",
        ] {
            assert_eq!(edit("", bad, "http://h/v1", "k"), Err(INPUT), "{bad:?}");
            assert_eq!(edit("", "openai/m", bad, "k"), Err(INPUT), "{bad:?}");
            assert_eq!(
                edit("", "openai/m", "http://h/v1", bad),
                Err(INPUT),
                "{bad:?}"
            );
        }
    }
}
