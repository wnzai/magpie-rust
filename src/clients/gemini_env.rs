//! Lossless restoration of Gemini CLI's `.env` endpoint overrides.
//!
//! This adapter deliberately handles only the two keys written by the client
//! connector. Other assignments and comments are kept byte-for-byte. A later
//! change to either managed assignment is a conflict, since silently replacing
//! it could discard a user's deliberate endpoint or credential choice.

use super::json_restore::Restored;

const BASE: &str = "GOOGLE_GEMINI_BASE_URL";
const KEY: &str = "GEMINI_API_KEY";

struct Line {
    raw: String,
    key: Option<&'static str>,
}

fn parse(bytes: &[u8], what: &str) -> Result<Vec<Line>, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| format!("{what} is not valid UTF-8 .env"))?;
    if text.starts_with('\u{feff}') {
        return Err(format!("{what} has an unsupported byte order mark"));
    }
    let mut seen_base = false;
    let mut seen_key = false;
    let mut out = Vec::new();
    for raw in text.split_inclusive('\n') {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            out.push(Line {
                raw: raw.to_owned(),
                key: None,
            });
            continue;
        }
        let (name, value) = trimmed
            .split_once('=')
            .ok_or_else(|| format!("{what} has an ambiguous .env line"))?;
        // Unmanaged assignments are copied verbatim. Recognize their optional
        // export prefix and whitespace, but require the exact spelling that
        // the installer replaces for managed names.
        let plain = name.trim_end();
        let plain = plain
            .strip_prefix("export")
            .filter(|rest| rest.starts_with(char::is_whitespace))
            .map_or(plain, str::trim_start);
        if plain.is_empty()
            || !plain
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
            || (matches!(plain, BASE | KEY) && plain != name)
        {
            return Err(format!("{what} has an ambiguous assignment"));
        }
        let v = value.trim();
        if let Some(quote @ ('"' | '\'' | '`')) = v.chars().next() {
            let mut escaped = false;
            let mut closed = false;
            for (i, c) in v.char_indices().skip(1) {
                if escaped {
                    escaped = false;
                } else if c == '\\' {
                    escaped = true;
                } else if c == quote {
                    let tail = v[i + 1..].trim_start();
                    closed = tail.is_empty() || tail.starts_with('#');
                    break;
                }
            }
            if !closed {
                return Err(format!("{what} has an unsupported multi-line value"));
            }
        } else if v.ends_with('\\') {
            return Err(format!("{what} has an unsupported multi-line value"));
        }
        let managed = match name {
            BASE => Some(BASE),
            KEY => Some(KEY),
            _ => None,
        };
        if let Some(k) = managed {
            let duplicate = if k == BASE {
                &mut seen_base
            } else {
                &mut seen_key
            };
            if *duplicate {
                return Err(format!("{what} repeats managed key {k}"));
            }
            *duplicate = true;
        }
        out.push(Line {
            raw: raw.to_owned(),
            key: managed,
        });
    }
    Ok(out)
}

/// Reject ambiguous input before binding, using the restore grammar.
pub(super) fn validate(bytes: &[u8]) -> Result<(), String> {
    parse(bytes, "original .env").map(drop)
}

fn value(line: &Line) -> Option<&str> {
    let body = line.raw.trim_end_matches(['\n', '\r']);
    body.trim().split_once('=').map(|(_, v)| v.trim())
}

/// Restore Gemini's managed endpoint and key while preserving all unrelated
/// assignments and comments. The caller supplies the bytes written at connect
/// time in `installed`, and the pre-connect backup in `original`.
pub(super) fn restore(
    original: Option<&[u8]>,
    installed: &[u8],
    current: &[u8],
) -> Result<Restored, String> {
    if current == installed {
        return Ok(original.map_or(Restored::Remove, |b| Restored::Write(b.to_vec())));
    }
    let nl = if current.windows(2).any(|w| w == b"\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let installed = parse(installed, "installed .env")?;
    let current = parse(current, "current .env")?;
    let original = original.map(|b| parse(b, "original .env")).transpose()?;
    for key in [BASE, KEY] {
        let want = installed.iter().find(|l| l.key == Some(key)).map(value);
        let have = current.iter().find(|l| l.key == Some(key)).map(value);
        if want != have {
            return Err(format!("managed .env key {key} changed since connect"));
        }
    }
    let mut out = String::new();
    let mut append = |raw: &str| {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push_str(nl);
        }
        out.push_str(raw);
    };
    let mut remaining: Vec<_> = original
        .iter()
        .flatten()
        .filter(|l| l.key.is_some())
        .collect();
    for line in current {
        if line.key.is_none() {
            append(&line.raw);
        } else if let Some(idx) = remaining.iter().position(|l| l.key == line.key) {
            append(&remaining.remove(idx).raw);
        }
    }
    for line in remaining {
        append(&line.raw);
    }
    if out.is_empty() {
        Ok(Restored::Remove)
    } else {
        Ok(Restored::Write(out.into_bytes()))
    }
}

/// Keep assignments and comments exactly as the user left them, changing
/// only the managed endpoint assignment after its old value is verified.
pub(super) fn rewire(
    installed: &[u8],
    replacement: &[u8],
    current: &[u8],
) -> Result<Vec<u8>, String> {
    let old = parse(installed, "recorded .env")?;
    let new = parse(replacement, "new .env")?;
    let current = parse(current, "current .env")?;
    let old_base = old
        .iter()
        .find(|line| line.key == Some(BASE))
        .and_then(value)
        .ok_or("recorded endpoint missing")?;
    let new_base = new
        .iter()
        .find(|line| line.key == Some(BASE))
        .and_then(value)
        .ok_or("new endpoint missing")?;
    let mut out = String::new();
    for line in current {
        if line.key == Some(BASE) {
            if value(&line) != Some(old_base) {
                return Err("Gemini endpoint changed since connect".into());
            }
            out.push_str(&line.raw.replacen(old_base, new_base, 1));
        } else {
            out.push_str(&line.raw);
        }
    }
    Ok(out.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    const INSTALLED: &[u8] =
        b"# head\nGOOGLE_GEMINI_BASE_URL=http://127.0.0.1:8787\nGEMINI_API_KEY=magpie-rust-local\n";
    const ORIGINAL: &[u8] = b"# head\n# user note\nGEMINI_API_KEY=own-key\n";

    #[test]
    fn restores_managed_values_and_keeps_later_comments_and_fields() {
        let current = b"# head\n# user note\nGOOGLE_GEMINI_BASE_URL=http://127.0.0.1:8787\nGEMINI_API_KEY=magpie-rust-local\nUSER_FLAG=yes\n# later\n";
        let Restored::Write(bytes) = restore(Some(ORIGINAL), INSTALLED, current).unwrap() else {
            panic!()
        };
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains("GEMINI_API_KEY=own-key"));
        assert!(text.contains("USER_FLAG=yes\n# later\n"));
        assert!(!text.contains("8787") && !text.contains("magpie-rust-local"));
    }

    #[test]
    fn rejects_managed_changes_and_duplicate_or_ambiguous_lines_without_values() {
        for current in [
            b"GOOGLE_GEMINI_BASE_URL=http://other\nGEMINI_API_KEY=magpie-rust-local\n".as_slice(),
            b"GEMINI_API_KEY=magpie-rust-local\nGEMINI_API_KEY=again\n".as_slice(),
            b"GOOGLE_GEMINI_BASE_URL=http://127.0.0.1:8787\nnot-an-assignment\n".as_slice(),
        ] {
            let err = restore(Some(ORIGINAL), INSTALLED, current).unwrap_err();
            assert!(!err.contains("other") && !err.contains("again"));
        }
    }

    #[test]
    fn unchanged_file_returns_original_bytes_and_empty_new_file_is_removed() {
        let Restored::Write(bytes) = restore(Some(ORIGINAL), INSTALLED, INSTALLED).unwrap() else {
            panic!()
        };
        assert_eq!(bytes, ORIGINAL);
        assert_eq!(restore(None, INSTALLED, INSTALLED), Ok(Restored::Remove));
    }

    #[test]
    fn keep_later_comment_and_separate_reordered_managed_lines() {
        let installed = b"GOOGLE_GEMINI_BASE_URL=local\nGEMINI_API_KEY=demo\n";
        let orig = b"GEMINI_API_KEY=demo\nGOOGLE_GEMINI_BASE_URL=old";
        let edited = b"GOOGLE_GEMINI_BASE_URL=local\nGEMINI_API_KEY=demo\n# note\n";
        assert_eq!(
            restore(Some(orig), installed, edited),
            Ok(Restored::Write(
                b"GOOGLE_GEMINI_BASE_URL=old\nGEMINI_API_KEY=demo\n# note\n".to_vec()
            ))
        );
        assert_eq!(
            restore(None, installed, edited),
            Ok(Restored::Write(b"# note\n".to_vec()))
        );
    }

    #[test]
    fn no_newline_original_and_user_append_never_join_two_assignments() {
        let original = b"GOOGLE_GEMINI_BASE_URL=http://old";
        let installed = b"GOOGLE_GEMINI_BASE_URL=http://127.0.0.1:1\n";
        let current = b"GOOGLE_GEMINI_BASE_URL=http://127.0.0.1:1\nUSER_FLAG=yes\n";
        let Restored::Write(bytes) = restore(Some(original), installed, current).unwrap() else {
            panic!()
        };
        assert_eq!(bytes, b"GOOGLE_GEMINI_BASE_URL=http://old\nUSER_FLAG=yes\n");
    }

    #[test]
    fn unrelated_export_and_quoted_comments_survive_binding_and_restore() {
        let orig = b"export NOTE = \"a # b\" # keep\r\nA.B-C='ok' # note\r\n";
        validate(orig).unwrap();
        let installed = [orig.as_slice(), b"GOOGLE_GEMINI_BASE_URL=local\r\n"].concat();
        let edited = [installed.as_slice(), b"LATER=1\r\n"].concat();
        assert_eq!(
            restore(Some(orig), &installed, &edited),
            Ok(Restored::Write([orig.as_slice(), b"LATER=1\r\n"].concat()))
        );
        assert!(validate(b"NOTE=\"unfinished\\\"\nGEMINI_API_KEY=demo\n").is_err());
    }

    #[test]
    fn rejects_export_spacing_and_continuation_forms() {
        for current in [
            b"export GEMINI_API_KEY=magpie-rust-local\n".as_slice(),
            b"GEMINI_API_KEY = magpie-rust-local\n".as_slice(),
            b"GEMINI_API_KEY=one\\\nnext\n".as_slice(),
        ] {
            assert!(restore(None, INSTALLED, current).is_err());
        }
    }
}
