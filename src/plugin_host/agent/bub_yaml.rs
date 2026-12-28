//! Reversible edits to Bub's `config.yml`: the top-level `model` and one
//! named provider, `providers.magpie`. Other providers, comments and
//! settings stay as written. The conservative YAML subset is the one the
//! Aider editor checks. Errors never contain configuration values.
use super::aider_yaml::{Doc, quote, scalar_end, scan, split_key};

const MODEL: &str = "model";
const PROVIDERS: &str = "providers";
const ENTRY: &str = "magpie";

const YAML: &str = "unsupported or ambiguous YAML in Bub config.yml";
const LAYOUT: &str = "unsupported providers layout in Bub config.yml";
const TAKEN: &str =
    "Bub config.yml already has a provider named magpie; rename or remove it before connecting";
const INPUT: &str = "invalid model, gateway address or key for Bub config.yml";
const DRIFT: &str =
    "settings magpie-rust wrote to Bub config.yml changed since connect; restore them by hand";
const STATE: &str = "saved Bub config.yml state is inconsistent";

/// Where the managed parts of a scanned file are.
struct Layout {
    model: Option<usize>,
    providers: Option<usize>,
    // `providers: {}`, replaced while connected
    empty_flow: bool,
    // indentation of the providers' children, if they have any
    child: Option<usize>,
    // first and last line of providers.magpie
    entry: Option<(usize, usize)>,
    // last line of the providers block
    block_end: usize,
    // other children of providers
    others: bool,
}

fn indent(text: &str) -> usize {
    text.len() - text.trim_start_matches(' ').len()
}

fn layout(doc: &Doc) -> Result<Layout, &'static str> {
    let lines = &doc.lines;
    let mut out = Layout {
        model: doc.entries[0],
        providers: None,
        empty_flow: false,
        child: None,
        entry: None,
        block_end: 0,
        others: false,
    };
    let Some(p) = lines
        .iter()
        .position(|l| split_key(l.text).is_some_and(|(k, _)| k == PROVIDERS))
    else {
        return Ok(out);
    };
    out.providers = Some(p);
    out.block_end = p;
    let (_, value) = split_key(lines[p].text).ok_or(LAYOUT)?;
    if let Some(rest) = value.strip_prefix("{}") {
        if !(rest.is_empty() || rest.starts_with(" #")) {
            return Err(LAYOUT);
        }
        out.empty_flow = true;
    } else if !(value.is_empty() || value.starts_with('#')) {
        return Err(LAYOUT);
    }
    let mut names = std::collections::HashSet::new();
    let mut i = p + 1;
    while i < lines.len() {
        let text = lines[i].text;
        let body = text.trim_start_matches(' ');
        if body.is_empty() || (indent(text) == 0 && body.starts_with('#')) {
            i += 1;
            continue;
        }
        if indent(text) == 0 {
            break;
        }
        out.block_end = i;
        if !body.starts_with('#') {
            if out.empty_flow {
                return Err(LAYOUT);
            }
            let c = *out.child.get_or_insert(indent(text));
            if indent(text) == c {
                if body.starts_with('-') {
                    return Err(LAYOUT);
                }
                let (name, _) = split_key(body).ok_or(LAYOUT)?;
                if !names.insert(name) {
                    return Err(LAYOUT);
                }
                if name == ENTRY {
                    let mut end = i;
                    // A blank or a comment doesn't end a YAML mapping.
                    // Include later indented values, even across gaps, so an
                    // added header cannot be reassigned to a sibling on undo.
                    for (j, line) in lines.iter().enumerate().skip(i + 1) {
                        let body = line.text.trim_start();
                        if body.is_empty() || body.starts_with('#') {
                            continue;
                        }
                        if indent(line.text) <= c {
                            break;
                        }
                        end = j;
                    }
                    out.entry = Some((i, end));
                } else {
                    out.others = true;
                }
            } else if indent(text) < c {
                return Err(LAYOUT);
            }
        }
        i += 1;
    }
    Ok(out)
}

/// Splits off a missing final line break, which edits always add.
fn terminate(input: &str) -> (String, bool) {
    if input.is_empty() || input.ends_with('\n') {
        return (input.to_owned(), false);
    }
    let nl = if input.contains("\r\n") { "\r\n" } else { "\n" };
    (format!("{input}{nl}"), true)
}

/// Points Bub's `model` at `model` (already `magpie:<provider/model>`) and
/// adds `providers.magpie` with type openai, `base` and `key`.
pub(super) fn edit(
    input: &str,
    model: &str,
    base: &str,
    key: &str,
) -> Result<String, &'static str> {
    for value in [model, base, key] {
        if value.is_empty()
            || value.trim() != value
            || value
                .chars()
                .any(|c| c.is_control() || super::aider_yaml::bad_char(c))
        {
            return Err(INPUT);
        }
    }
    if !model.starts_with("magpie:") || !base.ends_with("/agent/bub/v1") {
        return Err(INPUT);
    }
    let (text, _) = terminate(input);
    let doc = scan(&text, &[MODEL], &[]).map_err(|_| YAML)?;
    let at = layout(&doc)?;
    let nl = doc.nl;
    let c = at.child.unwrap_or(2);
    if let Some((s, e)) = at.entry {
        // Already exactly what this edit writes: the caller treats it as
        // its own binding only with a matching recovery record.
        let want = [
            format!("{}{ENTRY}:", " ".repeat(c)),
            format!("{}type: openai", " ".repeat(c * 2)),
            format!("{}api_base: {}", " ".repeat(c * 2), quote(base)),
            format!("{}api_key: {}", " ".repeat(c * 2), quote(key)),
        ];
        let have: Vec<_> = doc.lines[s..=e].iter().map(|l| l.text).collect();
        let model_ok = at.model.is_some_and(|m| {
            doc.lines[m]
                .text
                .starts_with(&format!("{MODEL}: {}", quote(model)))
        });
        if have == want && model_ok && text == input {
            return Ok(input.to_owned());
        }
        return Err(TAKEN);
    }
    let block = format!(
        "{0}{ENTRY}:{nl}{1}type: openai{nl}{1}api_base: {2}{nl}{1}api_key: {3}{nl}",
        " ".repeat(c),
        " ".repeat(c * 2),
        quote(base),
        quote(key)
    );
    let model_line = |old: &str| {
        let rest = old[MODEL.len() + 1..].trim_start_matches(' ');
        let end = scalar_end(rest).unwrap_or(rest.len());
        let suffix = &rest[end..];
        let gap = if end == 0 && !suffix.is_empty() {
            " "
        } else {
            ""
        };
        format!("{MODEL}: {}{gap}{suffix}", quote(model))
    };
    let mut out = String::with_capacity(text.len() + block.len() + 64);
    for (i, line) in doc.lines.iter().enumerate() {
        if Some(i) == at.model {
            out.push_str(&model_line(line.text));
        } else if Some(i) == at.providers && at.empty_flow {
            out.push_str("providers:");
            if let Some((_, comment)) = line.text.split_once('#') {
                out.push_str(" #");
                out.push_str(comment);
            }
        } else {
            out.push_str(line.text);
        }
        out.push_str(line.end);
        if at.providers.is_some() && i == at.block_end {
            out.push_str(&block);
        }
    }
    if at.model.is_none() {
        out.push_str(&format!("{MODEL}: {}{nl}", quote(model)));
    }
    if at.providers.is_none() {
        out.push_str(&format!("{PROVIDERS}:{nl}{block}"));
    }
    scan(&out, &[MODEL], &[]).map_err(|_| LAYOUT)?;
    if restore(input, &out, &out).ok().as_deref() != Some(input) {
        return Err(LAYOUT);
    }
    Ok(out)
}

/// Puts `model` and `providers.magpie` in `current` back as they were in
/// `original`, where `applied` is what [`edit`] wrote. An unchanged file
/// comes back byte for byte; other edits since are kept. Any change to a
/// managed line refuses the whole restore.
pub(super) fn restore(
    original: &str,
    applied: &str,
    current: &str,
) -> Result<String, &'static str> {
    // An edit that changed nothing has nothing to undo.
    if original == applied {
        return if current == applied {
            Ok(original.to_owned())
        } else {
            Err(DRIFT)
        };
    }
    let (orig_text, orig_open) = terminate(original);
    let orig = scan(&orig_text, &[MODEL], &[]).map_err(|_| STATE)?;
    let o = layout(&orig).map_err(|_| STATE)?;
    let app = scan(applied, &[MODEL], &[]).map_err(|_| STATE)?;
    let a = layout(&app).map_err(|_| STATE)?;
    let (Some(am), Some(ap), Some((as_, ae))) = (a.model, a.providers, a.entry) else {
        return Err(STATE);
    };
    if o.entry.is_some() {
        return Err(STATE);
    }
    let (cur_text, cur_open) = terminate(current);
    let cur = scan(&cur_text, &[MODEL], &[]).map_err(|_| YAML)?;
    let k = layout(&cur).map_err(|_| DRIFT)?;
    let (Some(km), Some(kp), Some((ks, ke))) = (k.model, k.providers, k.entry) else {
        return Err(DRIFT);
    };
    let wrote: Vec<_> = app.lines[as_..=ae].iter().map(|l| l.text).collect();
    let now: Vec<_> = cur.lines[ks..=ke].iter().map(|l| l.text).collect();
    if cur.lines[km].text != app.lines[am].text || wrote != now {
        return Err(DRIFT);
    }
    // A providers line edit created or replaced must still read as written.
    let created = o.providers.is_none() || o.empty_flow;
    if created && cur.lines[kp].text != app.lines[ap].text {
        return Err(DRIFT);
    }

    let mut out = String::with_capacity(cur_text.len());
    for (i, line) in cur.lines.iter().enumerate() {
        if (ks..=ke).contains(&i) {
            continue;
        }
        if i == km {
            if let Some(j) = o.model {
                out.push_str(orig.lines[j].text);
                out.push_str(line.end);
            }
            continue;
        }
        if i == kp && created && !k.others {
            match o.providers {
                Some(j) => {
                    out.push_str(orig.lines[j].text);
                    out.push_str(line.end);
                }
                None => {}
            }
            continue;
        }
        out.push_str(line.text);
        out.push_str(line.end);
    }
    if (orig_open || cur_open) && out.ends_with('\n') {
        let tail = orig_text.trim_end_matches(['\r', '\n']).rsplit('\n').next();
        let strip = if out.ends_with("\r\n") { 2 } else { 1 };
        if cur_open || tail.is_some_and(|t| out[..out.len() - strip].ends_with(t)) {
            out.truncate(out.len() - strip);
        }
    }
    scan(&out, &[MODEL], &[]).map_err(|_| DRIFT)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MODEL_REF: &str = "magpie:demo/alpha";
    const BASE: &str = "http://127.0.0.1:8787/agent/bub/v1";
    const KEY: &str = "magpie-rust-local";

    fn wire(input: &str) -> Result<String, &'static str> {
        edit(input, MODEL_REF, BASE, KEY)
    }

    const MINE: &str = concat!(
        "# my bub\n",
        "model: openai:gpt-5 # main\n",
        "fallback_models:\n  - openai:gpt-4o\n",
        "providers:\n",
        "  # work account\n",
        "  corp:\n",
        "    type: openai\n",
        "    api_base: https://corp.example/v1\n",
        "    api_key: FAKE_CORP\n",
        "    headers:\n",
        "      x-team: core\n",
        "\n",
        "# trailing note\n",
        "max_steps: 40\n",
    );

    #[test]
    fn user_providers_and_comments_survive_and_restore_exactly() {
        let applied = wire(MINE).unwrap();
        let expected = MINE
            .replace("model: openai:gpt-5 # main", "model: \"magpie:demo/alpha\" # main")
            .replace(
                "      x-team: core\n",
                "      x-team: core\n  magpie:\n    type: openai\n    api_base: \"http://127.0.0.1:8787/agent/bub/v1\"\n    api_key: \"magpie-rust-local\"\n",
            );
        assert_eq!(applied, expected);
        assert_eq!(restore(MINE, &applied, &applied).unwrap(), MINE);
    }

    #[test]
    fn layouts_round_trip() {
        for original in [
            "",
            "max_steps: 10",
            "model: openai:gpt-5",
            "providers:\n",
            "providers: # none yet\n",
            "providers: {}\n",
            "providers: {} # upstream left this\nmodel: x\n",
            "providers:\n    corp:\n        type: openai\n",
            "model: a\r\nproviders:\r\n  corp:\r\n    type: openai\r\n",
            "providers:\n  corp:\n    type: openai\n# after\nverbose: 1",
            "a: |\n  text\nmodel: m\n",
        ] {
            let applied = wire(original).unwrap_or_else(|e| panic!("{original:?}: {e}"));
            if original.contains("\r\n") {
                assert_eq!(
                    applied.matches('\n').count(),
                    applied.matches("\r\n").count()
                );
            }
            assert!(applied.contains("api_base: \"http://127.0.0.1:8787/agent/bub/v1\""));
            assert_eq!(
                restore(original, &applied, &applied).unwrap(),
                original,
                "{original:?}"
            );
        }
    }

    #[test]
    fn editing_its_own_output_changes_nothing() {
        let applied = wire(MINE).unwrap();
        assert_eq!(wire(&applied).unwrap(), applied);
        assert_eq!(edit(&applied, "magpie:demo/beta", BASE, KEY), Err(TAKEN));
    }

    #[test]
    fn later_unrelated_edits_survive() {
        let applied = wire(MINE).unwrap();
        let current = applied.replace("max_steps: 40", "max_steps: 41") + "verbose: 2\n";
        let restored = restore(MINE, &applied, &current).unwrap();
        assert_eq!(
            restored,
            MINE.replace("max_steps: 40", "max_steps: 41") + "verbose: 2\n"
        );
        // a provider added beside magpie under a providers key edit created stays
        let applied = wire("").unwrap();
        let current = applied.replace("providers:\n", "providers:\n  own:\n    type: openai\n");
        assert_eq!(
            restore("", &applied, &current).unwrap(),
            "providers:\n  own:\n    type: openai\n"
        );
    }

    #[test]
    fn managed_drift_refuses() {
        let applied = wire(MINE).unwrap();
        for changed in [
            applied.replace("\"magpie:demo/alpha\"", "\"magpie:demo/beta\""),
            applied.replace(
                "type: openai\n    api_base: \"http://127",
                "type: magpie\n    api_base: \"http://127",
            ),
            applied.replace("\"magpie-rust-local\"", "\"FAKE_HAND\""),
            applied.replace(
                "    api_key: \"magpie-rust-local\"\n",
                "    api_key: \"magpie-rust-local\"\n    headers:\n      x: y\n",
            ),
            applied.replace("  magpie:\n", "  renamed:\n"),
            applied.replace("model: \"magpie:demo/alpha\" # main\n", ""),
        ] {
            let err = restore(MINE, &applied, &changed).unwrap_err();
            assert!(!err.contains("FAKE"), "{err}");
        }
    }

    #[test]
    fn reject_new_nested_fields_after_blank_or_comment() {
        for original in ["", "model: old\nproviders:\n  corp:\n    type: openai\n"] {
            let wired = wire(original).unwrap();
            for gap in ["\n", "# note\n", "  # note\n"] {
                let changed = format!("{wired}{gap}    headers:\n      client: user\n");
                assert_eq!(restore(original, &wired, &changed), Err(DRIFT));
            }
        }
    }

    #[test]
    fn retain_new_siblings_under_original_empty_mapping() {
        let original = "providers: {} # my note\n";
        let wired = wire(original).unwrap();
        assert!(wired.starts_with("providers: # my note\n"));
        let current = wired.replace("  magpie:\n", "  own:\n    type: openai\n  magpie:\n");
        assert_eq!(
            restore(original, &wired, &current).unwrap(),
            "providers: # my note\n  own:\n    type: openai\n"
        );
        assert_eq!(restore(original, &wired, &wired).unwrap(), original);
    }

    #[test]
    fn unsupported_or_taken_layouts_are_refused() {
        assert_eq!(wire("model:\tx\n").unwrap_err(), YAML);
        assert_eq!(
            wire("providers:\n  demo: {}\n  demo: {}\n").unwrap_err(),
            LAYOUT
        );
        for (input, want) in [
            ("providers:\n  magpie:\n    type: openai\n", TAKEN),
            ("providers: {corp: {type: openai}}\n", LAYOUT),
            ("providers: x\n", LAYOUT),
            ("providers:\n  - corp\n", LAYOUT),
        ] {
            assert_eq!(wire(input), Err(want), "{input:?}");
        }
        assert!(wire("providers:\n    a:\n      type: openai\n  b:\n    type: openai\n").is_err());
        for input in [
            "model:\n  nested: 1\n",
            "model: a\nmodel: b\n",
            "a: 1\r\nb: 2\n",
            "a:\tb\n",
            "---\na: 1\n",
        ] {
            assert!(wire(input).is_err(), "{input:?}");
        }
        for (m, b) in [
            ("demo/alpha", BASE),
            (MODEL_REF, "http://127.0.0.1:8787/v1"),
            ("magpie:a\nb", BASE),
        ] {
            assert_eq!(edit("", m, b, KEY), Err(INPUT));
        }
        assert_eq!(restore("x: 1\n", "x: 2\n", "x: 2\n"), Err(STATE));
    }
}
