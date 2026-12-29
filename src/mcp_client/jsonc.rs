//! Lossless JSON / JSONC span-aware parser and surgical editor.
//!
//! Preserves comments (`//`, `/* ... */`), unknown fields, key order,
//! trailing commas, indentation, UTF-8 BOM, and CRLF line endings.

use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Span {
    pub(crate) start: usize,
    pub(crate) end: usize,
}

#[derive(Clone, Debug)]
pub(crate) struct ObjectMember {
    pub(crate) key: String,
    pub(crate) key_span: Span,
    pub(crate) value: JsonNode,
    pub(crate) comma_span: Option<Span>,
}

#[derive(Clone, Debug)]
pub(crate) struct JsonNode {
    pub(crate) span: Span,
    pub(crate) kind: JsonKind,
}

#[derive(Clone, Debug)]
pub(crate) enum JsonKind {
    Object(Vec<ObjectMember>),
    Array(Vec<JsonNode>),
    String(String),
    Number(String),
    Bool(bool),
    Null,
}

impl JsonNode {
    pub(crate) fn to_value(&self) -> Result<Value, String> {
        match &self.kind {
            JsonKind::Object(members) => {
                let mut map = serde_json::Map::with_capacity(members.len());
                for m in members {
                    map.insert(m.key.clone(), m.value.to_value()?);
                }
                Ok(Value::Object(map))
            }
            JsonKind::Array(items) => {
                let mut out = Vec::with_capacity(items.len());
                for item in items {
                    out.push(item.to_value()?);
                }
                Ok(Value::Array(out))
            }
            JsonKind::String(s) => Ok(Value::String(s.clone())),
            JsonKind::Number(raw) => serde_json::from_str::<Value>(raw)
                .map_err(|e| format!("invalid JSON number '{raw}': {e}")),
            JsonKind::Bool(b) => Ok(Value::Bool(*b)),
            JsonKind::Null => Ok(Value::Null),
        }
    }

    pub(crate) fn get_path<'a>(&'a self, path: &[&str]) -> Option<&'a JsonNode> {
        let mut cur = self;
        for segment in path {
            let JsonKind::Object(members) = &cur.kind else {
                return None;
            };
            // Last key wins if duplicate keys ever exist in hand-edited JSON.
            cur = &members.iter().rfind(|m| m.key == *segment)?.value;
        }
        Some(cur)
    }
}

/// Parse JSON or JSONC into a `serde_json::Value`.
pub(crate) fn parse_value(raw: &str) -> Result<Value, String> {
    let (_, normalized) = normalize_input(raw);
    if normalized.trim().is_empty() {
        return Ok(Value::Object(serde_json::Map::new()));
    }
    let node = parse_document(&normalized)?;
    node.to_value()
}

/// Parse a non-empty JSON / JSONC document into a span-annotated AST.
pub(crate) fn parse_document(src: &str) -> Result<JsonNode, String> {
    let mut parser = Parser::new(src);
    parser.skip_ws_and_comments()?;
    if parser.eof() {
        return Err("empty JSON/JSONC document".to_owned());
    }
    let node = parser.parse_value()?;
    parser.skip_ws_and_comments()?;
    if !parser.eof() {
        return Err(format!(
            "unexpected trailing content at byte {}",
            parser.pos
        ));
    }
    Ok(node)
}

struct InputMeta {
    has_bom: bool,
    crlf: bool,
    trailing_newline: bool,
    indent_unit: String,
}

fn normalize_input(raw: &str) -> (InputMeta, String) {
    let (has_bom, body) = match raw.strip_prefix('\u{feff}') {
        Some(rest) => (true, rest),
        None => (false, raw),
    };
    let crlf = body.contains("\r\n");
    let normalized = if crlf {
        body.replace("\r\n", "\n")
    } else {
        body.to_owned()
    };
    let trailing_newline = normalized.ends_with('\n') || normalized.trim().is_empty();
    let indent_unit = detect_indent(&normalized);
    (
        InputMeta {
            has_bom,
            crlf,
            trailing_newline,
            indent_unit,
        },
        normalized,
    )
}

fn restore_input(mut text: String, meta: &InputMeta) -> String {
    if meta.trailing_newline && !text.ends_with('\n') {
        text.push('\n');
    }
    if meta.crlf {
        text = text.replace("\r\n", "\n").replace('\n', "\r\n");
    }
    if meta.has_bom {
        text.insert(0, '\u{feff}');
    }
    text
}

fn detect_indent(src: &str) -> String {
    for line in src.lines() {
        if line.starts_with('\t') {
            return "\t".to_owned();
        }
        let spaces = line.bytes().take_while(|b| *b == b' ').count();
        if (2..=8).contains(&spaces) && line[spaces..].starts_with('"') {
            return " ".repeat(spaces);
        }
    }
    "  ".to_owned()
}

/// Surgically set `path` (e.g. `["mcpServers", "magpie-rust"]` or `["mcp", "servers", "magpie-rust"]`)
/// to `value` while preserving all comments, unknown keys, ordering, indentation, BOM, and CRLF.
pub(crate) fn set_path(raw: &str, path: &[&str], value: &Value) -> Result<String, String> {
    if path.is_empty() {
        return Err("empty JSON path".to_owned());
    }
    let (meta, normalized) = normalize_input(raw);
    if normalized.trim().is_empty() {
        let mut root = value.clone();
        for key in path.iter().rev() {
            let mut map = serde_json::Map::new();
            map.insert((*key).to_owned(), root);
            root = Value::Object(map);
        }
        let formatted = format_json_value(&root, "", &meta.indent_unit)?;
        // Validate round-trip.
        parse_document(&formatted)?;
        return Ok(restore_input(formatted, &meta));
    }

    let doc = parse_document(&normalized)?;
    if !matches!(doc.kind, JsonKind::Object(_)) {
        return Err("expected top-level JSON object".to_owned());
    }

    // Walk down existing objects as far as possible.
    let mut cur = &doc;
    let mut depth = 0usize;
    while depth + 1 < path.len() {
        let segment = path[depth];
        let JsonKind::Object(members) = &cur.kind else {
            return Err(format!("expected JSON object at '{}'", path[depth - 1]));
        };
        if let Some(member) = members.iter().rfind(|m| m.key == segment) {
            if !matches!(member.value.kind, JsonKind::Object(_)) {
                return Err(format!("expected JSON object at '{segment}'"));
            }
            cur = &member.value;
            depth += 1;
        } else {
            break;
        }
    }

    let edited = if depth + 1 == path.len() {
        let key = path[depth];
        let JsonKind::Object(members) = &cur.kind else {
            return Err(format!("expected JSON object at '{}'", path[depth - 1]));
        };
        if let Some(existing) = members.iter().rfind(|m| m.key == key) {
            // Replace only the existing value span, preserving any JSONC comments the user
            // added inside the managed object (e.g. across `--home` updates) and keeping
            // single-line entries inline when possible.
            let existing_multiline =
                normalized[existing.value.span.start..existing.value.span.end].contains('\n');
            let member_indent = line_indent_at(&normalized, existing.key_span.start);
            let inner_comments = extract_comments(&normalized, existing.value.span);
            let formatted =
                if !existing_multiline && inner_comments.iter().all(|c| c.starts_with("/*")) {
                    let compact = serde_json::to_string(value).map_err(|e| e.to_string())?;
                    if !inner_comments.is_empty()
                        && let Some(rest) = compact.strip_prefix('{')
                    {
                        let mut rebuilt = String::with_capacity(compact.len() + 64);
                        rebuilt.push('{');
                        for comment in &inner_comments {
                            rebuilt.push(' ');
                            rebuilt.push_str(comment);
                        }
                        rebuilt.push(' ');
                        rebuilt.push_str(rest);
                        rebuilt
                    } else {
                        compact
                    }
                } else {
                    let mut pretty = format_json_value(value, &member_indent, &meta.indent_unit)?;
                    if !inner_comments.is_empty()
                        && let Some(rest) = pretty.strip_prefix("{\n")
                    {
                        let child_indent = format!("{member_indent}{}", meta.indent_unit);
                        let mut rebuilt = String::with_capacity(pretty.len() + 64);
                        rebuilt.push_str("{\n");
                        for comment in &inner_comments {
                            rebuilt.push_str(&child_indent);
                            rebuilt.push_str(comment);
                            rebuilt.push('\n');
                        }
                        rebuilt.push_str(rest);
                        pretty = rebuilt;
                    }
                    pretty
                };
            let mut out = String::with_capacity(normalized.len() + formatted.len());
            out.push_str(&normalized[..existing.value.span.start]);
            out.push_str(&formatted);
            out.push_str(&normalized[existing.value.span.end..]);
            out
        } else {
            insert_object_member(&normalized, cur, key, value, &meta.indent_unit)?
        }
    } else {
        // Wrap remaining nested keys into a new object and insert at `path[depth]`.
        let mut nested = value.clone();
        for key in path[depth + 1..].iter().rev() {
            let mut map = serde_json::Map::new();
            map.insert((*key).to_owned(), nested);
            nested = Value::Object(map);
        }
        insert_object_member(&normalized, cur, path[depth], &nested, &meta.indent_unit)?
    };

    // Post-edit integrity check.
    parse_document(&edited).map_err(|e| format!("internal JSONC verification failed: {e}"))?;
    Ok(restore_input(edited, &meta))
}

/// Surgically remove `path` from a JSON / JSONC document without disturbing any
/// other entries, comments, or subsequent user edits.
///
/// When `prune_empty_ancestors` is `true`, now-empty parent containers (without
/// comments inside them) are also pruned; when `false`, the parent container
/// (such as `"mcpServers": {}` in Claude `.mcp.json` or Cursor `mcp.json`) is kept.
///
/// Returns `Ok(None)` if `path` does not exist.
#[cfg(test)]
pub(crate) fn remove_path(
    raw: &str,
    path: &[&str],
    prune_empty_ancestors: bool,
) -> Result<Option<String>, String> {
    let min_kept_depth = if prune_empty_ancestors {
        0
    } else {
        path.len().saturating_sub(1)
    };
    remove_path_keeping_depth(raw, path, min_kept_depth)
}

/// Surgically remove `path` from a JSON / JSONC document without disturbing any
/// other entries, comments, or subsequent user edits.
///
/// Empty ancestor containers (without comments inside them) at depth strictly greater
/// than `min_kept_depth` are pruned; containers at depth `<= min_kept_depth` are kept
/// in their original formatting (e.g. `{}`, `{  }`, `{\n  }`).
///
/// Returns `Ok(None)` if `path` does not exist.
pub(crate) fn remove_path_keeping_depth(
    raw: &str,
    path: &[&str],
    min_kept_depth: usize,
) -> Result<Option<String>, String> {
    if path.is_empty() {
        return Err("empty JSON path".to_owned());
    }
    let (meta, normalized) = normalize_input(raw);
    if normalized.trim().is_empty() {
        return Ok(None);
    }
    let doc = parse_document(&normalized)?;
    if doc.get_path(path).is_none() {
        return Ok(None);
    }

    let mut current = normalized;
    let mut active_len = path.len();
    loop {
        let parsed = parse_document(&current)?;
        let parent = parsed
            .get_path(&path[..active_len - 1])
            .ok_or_else(|| "path disappeared during removal".to_owned())?;
        let key = path[active_len - 1];
        current = remove_object_member(&current, parent, key)?;
        parse_document(&current).map_err(|e| format!("internal JSONC verification failed: {e}"))?;

        let parent_depth = active_len - 1;
        if parent_depth == 0 || parent_depth <= min_kept_depth {
            break;
        }
        // Prune parent container only if it is now empty AND contains no comments.
        let reparsed = parse_document(&current)?;
        let Some(container) = reparsed.get_path(&path[..parent_depth]) else {
            break;
        };
        if let JsonKind::Object(members) = &container.kind
            && members.is_empty()
            && !has_comments_inside(&current, container.span)
        {
            active_len -= 1;
            continue;
        }
        break;
    }

    Ok(Some(restore_input(current, &meta)))
}

/// Returns `true` when `raw` parses as an empty JSON object (or an object whose only key
/// is an empty `mcpServers` / `mcp` / `mcp.servers` container) AND contains zero comments.
pub(crate) fn has_no_user_content(raw: &str) -> bool {
    let (_, normalized) = normalize_input(raw);
    if normalized.trim().is_empty() {
        return true;
    }
    if !extract_comments(
        &normalized,
        Span {
            start: 0,
            end: normalized.len(),
        },
    )
    .is_empty()
    {
        return false;
    }
    let Ok(val) = parse_value(&normalized) else {
        return false;
    };
    let Some(obj) = val.as_object() else {
        return false;
    };
    if obj.is_empty() {
        return true;
    }
    if obj.len() == 1 {
        if let Some(servers) = obj.get("mcpServers").and_then(Value::as_object) {
            return servers.is_empty();
        }
        if let Some(mcp) = obj.get("mcp").and_then(Value::as_object) {
            if mcp.is_empty() {
                return true;
            }
            if mcp.len() == 1
                && let Some(servers) = mcp.get("servers").and_then(Value::as_object)
            {
                return servers.is_empty();
            }
        }
    }
    false
}

pub(crate) fn has_comments(src: &str) -> bool {
    !extract_comments(
        src,
        Span {
            start: 0,
            end: src.len(),
        },
    )
    .is_empty()
}

/// Returns the byte offset of a trailing comma outside string literals and comments.
pub(crate) fn trailing_comma_offset(src: &str) -> Option<usize> {
    let bytes = src.as_bytes();
    let mut i = 0;
    let mut in_string = false;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_string {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_string = true;
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        if b == b',' {
            let comma = i;
            i += 1;
            loop {
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
                    i += 2;
                    while i < bytes.len() && bytes[i] != b'\n' {
                        i += 1;
                    }
                    continue;
                }
                if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                    i += 2;
                    while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                        i += 1;
                    }
                    i = (i + 2).min(bytes.len());
                    continue;
                }
                break;
            }
            if i < bytes.len() && matches!(bytes[i], b']' | b'}') {
                return Some(comma);
            }
            continue;
        }
        i += 1;
    }
    None
}

fn has_comments_inside(src: &str, span: Span) -> bool {
    if span.end <= span.start + 2 {
        return false;
    }
    !extract_comments(
        src,
        Span {
            start: span.start + 1,
            end: span.end - 1,
        },
    )
    .is_empty()
}

/// Collects all `// ...` and `/* ... */` comments within `span`, skipping string literals.
fn extract_comments(src: &str, span: Span) -> Vec<String> {
    let bytes = src.as_bytes();
    let mut pos = span.start;
    let end = span.end.min(bytes.len());
    let mut comments = Vec::new();
    while pos < end {
        match bytes[pos] {
            b'"' => {
                pos += 1;
                while pos < end {
                    if bytes[pos] == b'\\' {
                        pos = (pos + 2).min(end);
                    } else if bytes[pos] == b'"' {
                        pos += 1;
                        break;
                    } else {
                        pos += 1;
                    }
                }
            }
            b'/' if pos + 1 < end && bytes[pos + 1] == b'/' => {
                let start = pos;
                pos += 2;
                while pos < end && bytes[pos] != b'\n' {
                    pos += 1;
                }
                comments.push(src[start..pos].trim_end().to_owned());
            }
            b'/' if pos + 1 < end && bytes[pos + 1] == b'*' => {
                let start = pos;
                pos += 2;
                while pos + 1 < end {
                    if bytes[pos] == b'*' && bytes[pos + 1] == b'/' {
                        pos += 2;
                        break;
                    }
                    pos += 1;
                }
                comments.push(src[start..pos].to_owned());
            }
            _ => pos += 1,
        }
    }
    comments
}

fn insert_object_member(
    src: &str,
    obj: &JsonNode,
    key: &str,
    value: &Value,
    indent_unit: &str,
) -> Result<String, String> {
    let JsonKind::Object(members) = &obj.kind else {
        return Err("expected JSON object".to_owned());
    };
    let close_brace = obj.span.end - 1;
    let obj_indent = line_indent_at(src, obj.span.start);
    let key_json = serde_json::to_string(key).map_err(|e| e.to_string())?;

    if members.is_empty() {
        let child_indent = format!("{obj_indent}{indent_unit}");
        let (insert_pos, inline_close) = insertion_point_before_close(src, close_brace);
        if inline_close {
            // Empty object whose closing `}` is on the same line as `{` (or a block comment):
            // insert inline without rewriting its whitespace/braces so disconnect restores
            // `{}`, `{  }`, or `{ /* keep */ }` byte-for-byte.
            let compact_val = serde_json::to_string(value).map_err(|e| e.to_string())?;
            let at = if has_comments_inside(src, obj.span) {
                insert_pos
            } else {
                obj.span.start + 1
            };
            let mut out = String::with_capacity(src.len() + compact_val.len() + 32);
            out.push_str(&src[..at]);
            out.push_str(&key_json);
            out.push_str(": ");
            out.push_str(&compact_val);
            out.push_str(&src[at..]);
            return Ok(out);
        }
        // Multiline empty object (e.g. `{\n}`, `{\n  }`, or with comments inside):
        // insert clean indented line(s) right before the closing `}` line so disconnect
        // restores the exact original closing line and whitespace.
        let formatted_val = format_json_value(value, &child_indent, indent_unit)?;
        let mut out = String::with_capacity(src.len() + formatted_val.len() + 32);
        out.push_str(&src[..insert_pos]);
        out.push_str(&child_indent);
        out.push_str(&key_json);
        out.push_str(": ");
        out.push_str(&formatted_val);
        out.push('\n');
        out.push_str(&src[insert_pos..]);
        return Ok(out);
    }

    let last = members.last().expect("members non-empty");
    let keep_trailing_comma = last.comma_span.is_some();
    let (insert_pos, inline_close) = insertion_point_before_close(src, close_brace);

    if inline_close {
        // Closing `}` shares a line with prior content (e.g. single-line `"mcp": {"a": {...}}`
        // or multiline `"mcp": {\n  "a": {...}}`). Insert inline immediately after the last
        // member (or its trailing comma) without injecting newlines/indentation before `}`,
        // preserving trailing whitespace/comments before `}` and allowing byte-exact removal.
        let compact_val = serde_json::to_string(value).map_err(|e| e.to_string())?;
        let mut out = String::with_capacity(src.len() + compact_val.len() + 32);
        if let Some(comma) = last.comma_span {
            out.push_str(&src[..comma.end]);
            out.push_str(&key_json);
            out.push_str(": ");
            out.push_str(&compact_val);
            out.push(',');
            out.push_str(&src[comma.end..]);
        } else {
            let comma_pos = last.value.span.end;
            out.push_str(&src[..comma_pos]);
            out.push_str(", ");
            out.push_str(&key_json);
            out.push_str(": ");
            out.push_str(&compact_val);
            out.push_str(&src[comma_pos..]);
        }
        return Ok(out);
    }

    let multiline = src[obj.span.start..obj.span.end].contains('\n');
    let child_indent = if multiline {
        line_indent_at(src, last.key_span.start)
    } else {
        format!("{obj_indent}{indent_unit}")
    };
    let formatted_val = format_json_value(value, &child_indent, indent_unit)?;

    // Build output in two steps: optionally append `,` right after `last.value.span.end`,
    // then insert the new property before `close_brace`. If the existing last member already
    // uses a JSONC trailing comma, keep trailing-comma style on the inserted member so
    // disconnect can restore the pre-existing trailing comma byte-for-byte.
    let needs_comma = !keep_trailing_comma;
    let comma_pos = last.value.span.end;

    let mut out = String::with_capacity(src.len() + formatted_val.len() + 32);
    if needs_comma {
        out.push_str(&src[..comma_pos]);
        out.push(',');
        out.push_str(&src[comma_pos..insert_pos]);
    } else {
        out.push_str(&src[..insert_pos]);
    }
    out.push_str(&child_indent);
    out.push_str(&key_json);
    out.push_str(": ");
    out.push_str(&formatted_val);
    if keep_trailing_comma {
        out.push(',');
    }
    out.push('\n');
    out.push_str(&src[insert_pos..]);
    Ok(out)
}

/// Returns `(insert_pos, inline_close)`.
/// If `close_brace` sits on a line with only leading horizontal whitespace before it,
/// inserts at the start of that line so `close_brace` keeps its exact indentation (`inline_close = false`).
/// Otherwise `close_brace` shares a line with prior content (`inline_close = true`).
fn insertion_point_before_close(src: &str, close_brace: usize) -> (usize, bool) {
    let line_start = src[..close_brace].rfind('\n').map_or(0, |i| i + 1);
    let prefix = &src[line_start..close_brace];
    if line_start > 0 && prefix.bytes().all(|b| b == b' ' || b == b'\t') {
        (line_start, false)
    } else {
        (close_brace, true)
    }
}

fn remove_object_member(src: &str, obj: &JsonNode, key: &str) -> Result<String, String> {
    let JsonKind::Object(members) = &obj.kind else {
        return Err("expected JSON object".to_owned());
    };
    let idx = members
        .iter()
        .rposition(|m| m.key == key)
        .ok_or_else(|| format!("key '{key}' not found"))?;
    let member = &members[idx];
    let member_start = member.key_span.start;
    let member_end = member.comma_span.map_or(member.value.span.end, |c| c.end);
    // Extract any user comments anywhere within the removed member span: between key/colon
    // and value (`"magpie-rust": /* note */ {...}`), inside the value object, or before its comma.
    let inner_comments = extract_comments(
        src,
        Span {
            start: member.key_span.end,
            end: member_end,
        },
    );
    let member_indent = line_indent_at(src, member_start);
    let obj_indent = line_indent_at(src, obj.span.start);

    // Expand removal to the whole line(s) ONLY when there is no other content (e.g. comments
    // or another member) sharing the start or end line.
    let (del_start, mut del_end) = expand_clean_line_span(src, member_start, member_end);
    let inline_removal = del_start == member_start && del_end == member_end;

    // For inline removal of a non-last member (`{"magpie-rust": ..., "later": ...}`),
    // consume horizontal spacing after the removed comma if another token follows on the same line.
    if inline_removal && idx + 1 < members.len() {
        let bytes = src.as_bytes();
        let mut scan = del_end;
        while scan < bytes.len() && matches!(bytes[scan], b' ' | b'\t') {
            scan += 1;
        }
        if scan < bytes.len() && !matches!(bytes[scan], b'\n' | b'}') {
            del_end = scan;
        }
    }

    // Preserve a pre-existing trailing comma when the removed last member itself had a
    // trailing comma (JSONC trailing-comma style). Otherwise remove the separator comma
    // after the previous member so strict JSON stays valid.
    let prev_comma = if idx > 0 && idx + 1 == members.len() && member.comma_span.is_none() {
        members[idx - 1].comma_span
    } else {
        None
    };

    let mut preserved = String::new();
    if !inner_comments.is_empty() {
        if inline_removal && inner_comments.iter().all(|c| c.starts_with("/*")) {
            for comment in &inner_comments {
                preserved.push(' ');
                preserved.push_str(comment);
            }
        } else if inline_removal {
            preserved.push('\n');
            for comment in &inner_comments {
                preserved.push_str(&member_indent);
                preserved.push_str(comment);
                preserved.push('\n');
            }
            preserved.push_str(&obj_indent);
        } else {
            for comment in &inner_comments {
                preserved.push_str(&member_indent);
                preserved.push_str(comment);
                preserved.push('\n');
            }
        }
    }

    let mut out = String::with_capacity(src.len() + preserved.len());
    if let Some(comma) = prev_comma {
        out.push_str(&src[..comma.start]);
        let between = &src[comma.end..del_start];
        let drop_inline_sep_ws = inline_removal && between.bytes().all(|b| b == b' ' || b == b'\t');
        if !drop_inline_sep_ws {
            out.push_str(between);
        }
        out.push_str(&preserved);
        out.push_str(&src[del_end..]);
    } else {
        out.push_str(&src[..del_start]);
        out.push_str(&preserved);
        out.push_str(&src[del_end..]);
    }
    Ok(out)
}

fn expand_clean_line_span(src: &str, start: usize, end: usize) -> (usize, usize) {
    let line_start = src[..start].rfind('\n').map_or(0, |i| i + 1);
    let leading_only_ws = src[line_start..start]
        .bytes()
        .all(|b| b == b' ' || b == b'\t');
    let line_end = src[end..].find('\n').map(|rel| end + rel);
    let trailing_only_ws = match line_end {
        Some(nl) => src[end..nl].bytes().all(|b| b == b' ' || b == b'\t'),
        None => src[end..].bytes().all(|b| b == b' ' || b == b'\t'),
    };
    if leading_only_ws && trailing_only_ws {
        match line_end {
            Some(nl) => (line_start, nl + 1),
            None => (line_start, src.len()),
        }
    } else {
        (start, end)
    }
}

fn line_indent_at(src: &str, pos: usize) -> String {
    let line_start = src[..pos].rfind('\n').map_or(0, |i| i + 1);
    src[line_start..pos]
        .chars()
        .take_while(|c| *c == ' ' || *c == '\t')
        .collect()
}

fn format_json_value(
    value: &Value,
    base_indent: &str,
    indent_unit: &str,
) -> Result<String, String> {
    let pretty = serde_json::to_string_pretty(value).map_err(|e| e.to_string())?;
    let mut lines = pretty.lines();
    let Some(first) = lines.next() else {
        return Ok(String::new());
    };
    let mut out = String::with_capacity(pretty.len() + 32);
    out.push_str(first);
    for line in lines {
        out.push('\n');
        out.push_str(base_indent);
        if indent_unit == "  " {
            out.push_str(line);
        } else {
            let spaces = line.bytes().take_while(|b| *b == b' ').count();
            let levels = spaces / 2;
            let rem = spaces % 2;
            for _ in 0..levels {
                out.push_str(indent_unit);
            }
            for _ in 0..rem {
                out.push(' ');
            }
            out.push_str(&line[spaces..]);
        }
    }
    Ok(out)
}

struct Parser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    fn eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws_and_comments(&mut self) -> Result<(), String> {
        loop {
            while let Some(b) = self.peek() {
                if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            if self.pos + 1 < self.bytes.len() && self.bytes[self.pos] == b'/' {
                match self.bytes[self.pos + 1] {
                    b'/' => {
                        self.pos += 2;
                        while self.pos < self.bytes.len() && self.bytes[self.pos] != b'\n' {
                            self.pos += 1;
                        }
                        continue;
                    }
                    b'*' => {
                        let comment_start = self.pos;
                        self.pos += 2;
                        let mut closed = false;
                        while self.pos + 1 < self.bytes.len() {
                            if self.bytes[self.pos] == b'*' && self.bytes[self.pos + 1] == b'/' {
                                self.pos += 2;
                                closed = true;
                                break;
                            }
                            self.pos += 1;
                        }
                        if !closed {
                            return Err(format!(
                                "unterminated block comment starting at byte {comment_start}"
                            ));
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            break;
        }
        Ok(())
    }

    fn parse_value(&mut self) -> Result<JsonNode, String> {
        self.skip_ws_and_comments()?;
        let Some(b) = self.peek() else {
            return Err("unexpected end of JSON/JSONC input".to_owned());
        };
        match b {
            b'{' => self.parse_object(),
            b'[' => self.parse_array(),
            b'"' => {
                let (span, s) = self.parse_string()?;
                Ok(JsonNode {
                    span,
                    kind: JsonKind::String(s),
                })
            }
            b't' => self.parse_literal("true", JsonKind::Bool(true)),
            b'f' => self.parse_literal("false", JsonKind::Bool(false)),
            b'n' => self.parse_literal("null", JsonKind::Null),
            b'-' | b'0'..=b'9' => self.parse_number(),
            _ => Err(format!(
                "unexpected character '{}' at byte {}",
                b as char, self.pos
            )),
        }
    }

    fn parse_literal(&mut self, lit: &str, kind: JsonKind) -> Result<JsonNode, String> {
        let start = self.pos;
        if self.src[start..].starts_with(lit) {
            self.pos += lit.len();
            Ok(JsonNode {
                span: Span {
                    start,
                    end: self.pos,
                },
                kind,
            })
        } else {
            Err(format!("expected '{lit}' at byte {start}"))
        }
    }

    fn parse_string(&mut self) -> Result<(Span, String), String> {
        let start = self.pos;
        if self.peek() != Some(b'"') {
            return Err(format!("expected string at byte {start}"));
        }
        self.pos += 1;
        while let Some(b) = self.peek() {
            match b {
                b'"' => {
                    self.pos += 1;
                    let raw = &self.src[start..self.pos];
                    let decoded: String = serde_json::from_str(raw)
                        .map_err(|e| format!("invalid JSON string at byte {start}: {e}"))?;
                    return Ok((
                        Span {
                            start,
                            end: self.pos,
                        },
                        decoded,
                    ));
                }
                b'\\' => {
                    self.pos += 1;
                    if self.eof() {
                        return Err(format!("unterminated escape sequence at byte {start}"));
                    }
                    self.pos += 1;
                }
                0x00..=0x1f => {
                    return Err(format!(
                        "unescaped control character in string at byte {}",
                        self.pos
                    ));
                }
                _ => {
                    self.pos += 1;
                }
            }
        }
        Err(format!("unterminated string starting at byte {start}"))
    }

    fn parse_number(&mut self) -> Result<JsonNode, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => self.pos += 1,
            Some(b'1'..=b'9') => {
                while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                    self.pos += 1;
                }
            }
            _ => return Err(format!("invalid JSON number at byte {start}")),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !self.peek().is_some_and(|b| b.is_ascii_digit()) {
                return Err(format!("invalid JSON number fraction at byte {start}"));
            }
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !self.peek().is_some_and(|b| b.is_ascii_digit()) {
                return Err(format!("invalid JSON number exponent at byte {start}"));
            }
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.pos += 1;
            }
        }
        let raw = self.src[start..self.pos].to_owned();
        Ok(JsonNode {
            span: Span {
                start,
                end: self.pos,
            },
            kind: JsonKind::Number(raw),
        })
    }

    fn parse_array(&mut self) -> Result<JsonNode, String> {
        let start = self.pos;
        self.pos += 1; // '['
        let mut items = Vec::new();
        loop {
            self.skip_ws_and_comments()?;
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(JsonNode {
                    span: Span {
                        start,
                        end: self.pos,
                    },
                    kind: JsonKind::Array(items),
                });
            }
            let item = self.parse_value()?;
            items.push(item);
            self.skip_ws_and_comments()?;
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_ws_and_comments()?;
                    if self.peek() == Some(b']') {
                        self.pos += 1;
                        return Ok(JsonNode {
                            span: Span {
                                start,
                                end: self.pos,
                            },
                            kind: JsonKind::Array(items),
                        });
                    }
                }
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonNode {
                        span: Span {
                            start,
                            end: self.pos,
                        },
                        kind: JsonKind::Array(items),
                    });
                }
                _ => {
                    return Err(format!("expected ',' or ']' in array at byte {}", self.pos));
                }
            }
        }
    }

    fn parse_object(&mut self) -> Result<JsonNode, String> {
        let start = self.pos;
        self.pos += 1; // '{'
        let mut members = Vec::new();
        loop {
            self.skip_ws_and_comments()?;
            if self.peek() == Some(b'}') {
                self.pos += 1;
                return Ok(JsonNode {
                    span: Span {
                        start,
                        end: self.pos,
                    },
                    kind: JsonKind::Object(members),
                });
            }
            let (key_span, key) = self.parse_string()?;
            self.skip_ws_and_comments()?;
            if self.peek() != Some(b':') {
                return Err(format!(
                    "expected ':' after key '{key}' at byte {}",
                    self.pos
                ));
            }
            self.pos += 1;
            let value = self.parse_value()?;
            self.skip_ws_and_comments()?;
            let comma_span = match self.peek() {
                Some(b',') => {
                    let c_start = self.pos;
                    self.pos += 1;
                    Some(Span {
                        start: c_start,
                        end: self.pos,
                    })
                }
                Some(b'}') => None,
                _ => {
                    return Err(format!(
                        "expected ',' or '}}' in object at byte {}",
                        self.pos
                    ));
                }
            };
            members.push(ObjectMember {
                key,
                key_span,
                value,
                comma_span,
            });
            if comma_span.is_none() {
                self.pos += 1; // '}'
                return Ok(JsonNode {
                    span: Span {
                        start,
                        end: self.pos,
                    },
                    kind: JsonKind::Object(members),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn preserves_jsonc_comments_unknown_fields_and_crlf() {
        let raw = "\u{feff}{\r\n  // top comment\r\n  \"$schema\": \"https://opencode.ai/config.json\",\r\n  \"customField\": 42,\r\n  \"mcp\": {\r\n    /* keep this block comment */\r\n    \"own-mcp\": {\r\n      \"type\": \"local\",\r\n      \"command\": [\"my-tool\"]\r\n    } // inline note\r\n  }\r\n}\r\n";
        let added = set_path(
            raw,
            &["mcp", "magpie-rust"],
            &json!({"type": "local", "command": ["magpie-rust", "mcp", "serve", "--client", "openwork"]}),
        )
        .unwrap();
        assert!(added.starts_with('\u{feff}'));
        assert!(added.contains("\r\n"));
        assert!(!added.replace("\r\n", "").contains('\n'));
        assert!(added.contains("// top comment"));
        assert!(added.contains("/* keep this block comment */"));
        assert!(added.contains("// inline note"));
        assert!(added.contains("\"customField\": 42"));
        assert!(added.contains("\"own-mcp\""));

        // Simulate subsequent user edit after connect.
        let edited_by_user = added.replace("\"customField\": 42", "\"customField\": 99");
        let removed = remove_path(&edited_by_user, &["mcp", "magpie-rust"], true)
            .unwrap()
            .unwrap();
        assert!(removed.starts_with('\u{feff}'));
        assert!(removed.contains("\r\n"));
        assert!(removed.contains("// top comment"));
        assert!(removed.contains("/* keep this block comment */"));
        assert!(removed.contains("// inline note"));
        assert!(removed.contains("\"customField\": 99"));
        assert!(removed.contains("\"own-mcp\""));
        assert!(!removed.contains("magpie-rust"));
        let parsed = parse_value(&removed).unwrap();
        assert_eq!(parsed["customField"], 99);
        assert!(parsed["mcp"]["own-mcp"].is_object());
    }

    #[test]
    fn prunes_empty_containers_only_without_comments() {
        let raw = "{\n  \"other\": true\n}\n";
        let added = set_path(
            raw,
            &["mcp", "servers", "magpie-rust"],
            &json!({"type": "local", "command": ["magpie-rust", "mcp", "serve", "--client", "opencode"]}),
        )
        .unwrap();
        let removed = remove_path(&added, &["mcp", "servers", "magpie-rust"], true)
            .unwrap()
            .unwrap();
        let val = parse_value(&removed).unwrap();
        assert_eq!(val, json!({"other": true}));
    }

    #[test]
    fn preserves_comments_when_last_entry_removed() {
        let raw = "{\n  \"mcp\": {\n    // user note inside mcp\n    \"magpie-rust\": {\n      \"type\": \"local\",\n      \"command\": [\"magpie-rust\"]\n    }\n  }\n}\n";
        let removed = remove_path(raw, &["mcp", "magpie-rust"], true)
            .unwrap()
            .unwrap();
        assert!(removed.contains("// user note inside mcp"));
        let val = parse_value(&removed).unwrap();
        assert_eq!(val["mcp"], json!({}));
    }

    #[test]
    fn rejects_non_object_container() {
        let raw = "{\"mcpServers\": []}\n";
        let err = set_path(raw, &["mcpServers", "magpie-rust"], &json!({})).unwrap_err();
        assert!(err.contains("expected JSON object"));
    }

    #[test]
    fn preserves_existing_trailing_comma_and_exact_bytes_on_roundtrip() {
        let raw = "{\n  \"mcp\": {\n    // keep me\n    \"own\": {\n      \"type\": \"local\",\n      \"command\": [\"my-mcp\"],\n    },\n  },\n}\n";
        let added = set_path(
            raw,
            &["mcp", "magpie-rust"],
            &json!({"type": "local", "command": ["magpie-rust", "mcp", "serve", "--client", "openwork"]}),
        )
        .unwrap();
        let removed = remove_path(&added, &["mcp", "magpie-rust"], true)
            .unwrap()
            .unwrap();
        assert_eq!(removed, raw);
    }

    #[test]
    fn preserves_comments_added_inside_managed_entry_on_remove() {
        let raw = "{\n  \"mcp\": {\n    \"own\": {\n      \"type\": \"local\",\n      \"command\": [\"my-mcp\"]\n    },\n    \"magpie-rust\": {\n      // user note inside entry\n      \"type\": \"local\",\n      \"command\": [\"magpie-rust\"]\n    }\n  }\n}\n";
        let removed = remove_path(raw, &["mcp", "magpie-rust"], true)
            .unwrap()
            .unwrap();
        assert!(removed.contains("// user note inside entry"));
        assert!(!removed.contains("magpie-rust"));
        let val = parse_value(&removed).unwrap();
        assert!(val["mcp"]["own"].is_object());
    }

    #[test]
    fn preserves_inner_comments_when_updating_existing_entry() {
        let raw = "{\n  \"mcp\": {\n    \"magpie-rust\": {\n      // keep across --home update\n      \"type\": \"local\",\n      \"command\": [\"magpie-rust\", \"--home\", \"/old\", \"mcp\", \"serve\", \"--client\", \"openwork\"]\n    }\n  }\n}\n";
        let updated = set_path(
            raw,
            &["mcp", "magpie-rust"],
            &json!({"type": "local", "command": ["magpie-rust", "--home", "/new", "mcp", "serve", "--client", "openwork"]}),
        )
        .unwrap();
        assert!(
            updated.contains("// keep across --home update"),
            "{updated}"
        );
        let val = parse_value(&updated).unwrap();
        assert_eq!(val["mcp"]["magpie-rust"]["command"][2], "/new");
    }

    #[test]
    fn collapses_empty_container_back_to_original_braces() {
        let raw = "{\n  \"mcpServers\": {}\n}\n";
        let added = set_path(
            raw,
            &["mcpServers", "magpie-rust"],
            &json!({"command": "magpie-rust", "args": ["mcp", "serve", "--client", "claude"]}),
        )
        .unwrap();
        let removed = remove_path(&added, &["mcpServers", "magpie-rust"], false)
            .unwrap()
            .unwrap();
        assert_eq!(removed, raw);
    }

    #[test]
    fn inline_non_empty_object_roundtrips_byte_exact_across_crlf_lf_comments_and_trailing_commas() {
        let val_v1 = json!({"type": "local", "command": ["magpie-rust", "mcp", "serve", "--client", "openwork"]});
        let val_v2 = json!({"type": "local", "command": ["magpie-rust", "--home", "/tmp/h2", "mcp", "serve", "--client", "openwork"]});

        let cases: &[(&str, &[&str], bool)] = &[
            // Exact project-inline.py regression (CRLF, header comment, inline non-empty mcp)
            (
                "{\r\n  // workspace header\r\n  \"mcp\": {\"pinned\": {\"type\":\"local\",\"command\":[\"test\"]}},\r\n  \"custom\": {\"keep\":true}\r\n}\r\n",
                &["mcp", "magpie-rust"],
                true,
            ),
            // Same with LF and no trailing newline
            (
                "{\n  // workspace header\n  \"mcp\": {\"pinned\": {\"type\":\"local\",\"command\":[\"test\"]}},\n  \"custom\": {\"keep\":true}\n}",
                &["mcp", "magpie-rust"],
                true,
            ),
            // Inline with inner padding spaces and block comment before `}`
            (
                "{\r\n  \"mcp\": { \"pinned\": {\"type\":\"local\"} /* keep */ },\r\n}\r\n",
                &["mcp", "magpie-rust"],
                true,
            ),
            // Inline with pre-existing trailing comma (with and without space/comment)
            (
                "{\n  \"mcp\": {\"pinned\": {\"type\":\"local\"},},\n}\n",
                &["mcp", "magpie-rust"],
                true,
            ),
            (
                "{\r\n  \"mcp\": { \"pinned\": {\"type\":\"local\"}, /* note */ },\r\n}\r\n",
                &["mcp", "magpie-rust"],
                true,
            ),
            // Inline empty object containing a block comment
            (
                "{\r\n  \"mcp\": { /* keep me */ },\r\n  \"custom\": true\r\n}\r\n",
                &["mcp", "magpie-rust"],
                true,
            ),
            // Multiline object whose closing `}` shares the line with the last member
            (
                "{\r\n  \"mcp\": {\r\n    \"pinned\": {\"type\": \"local\"}},\r\n  \"custom\": true\r\n}\r\n",
                &["mcp", "magpie-rust"],
                true,
            ),
            // OpenCode v2 nested inline `mcp.servers`
            (
                "{\n  \"mcp\": {\"servers\": {\"own\": {\"type\":\"local\",\"command\":[\"x\"]}}}\n}\n",
                &["mcp", "servers", "magpie-rust"],
                true,
            ),
            // Claude/Cursor/Gemini inline `mcpServers` (both prune=false and prune=true)
            (
                "{\"mcpServers\": {\"own\": {\"command\": \"x\", \"args\": []}}}\r\n",
                &["mcpServers", "magpie-rust"],
                false,
            ),
            (
                "{\"theme\":\"dark\",\"mcpServers\":{\"own\":{\"command\":\"x\",\"args\":[]}}}",
                &["mcpServers", "magpie-rust"],
                true,
            ),
            // Single-line root without `mcp` or `mcpServers` yet (nested container creation + prune)
            (
                "{\"custom\": {\"keep\": true}}\r\n",
                &["mcp", "servers", "magpie-rust"],
                true,
            ),
            (
                "{\"theme\": \"dark\"}",
                &["mcpServers", "magpie-rust"],
                true,
            ),
        ];

        for (raw, path, prune) in cases {
            let added = set_path(raw, path, &val_v1).unwrap();
            let parsed = parse_value(&added).unwrap();
            let mut cur = &parsed;
            for seg in *path {
                cur = &cur[*seg];
            }
            assert_eq!(cur, &val_v1, "case={raw:?}\nadded={added:?}");

            // Immediate disconnect must restore EXACT original bytes.
            let removed = remove_path(&added, path, *prune).unwrap().unwrap();
            assert_eq!(&removed, raw, "immediate roundtrip failed for {raw:?}");

            // Connect -> Update in place -> Disconnect must ALSO restore EXACT original bytes.
            let updated = set_path(&added, path, &val_v2).unwrap();
            let removed_after_update = remove_path(&updated, path, *prune).unwrap().unwrap();
            assert_eq!(
                &removed_after_update, raw,
                "update+disconnect roundtrip failed for {raw:?}"
            );
        }
    }

    #[test]
    fn inline_removal_preserves_user_edits_at_first_middle_and_last_positions() {
        // 1. User edits a sibling field after connect -> edit survives inline disconnect.
        let raw = "{\r\n  // header\r\n  \"mcp\": {\"pinned\": {\"type\":\"local\",\"command\":[\"test\"]}},\r\n  \"custom\": {\"keep\":1}\r\n}\r\n";
        let added = set_path(
            raw,
            &["mcp", "magpie-rust"],
            &json!({"type": "local", "command": ["magpie-rust"]}),
        )
        .unwrap();
        let user_edited = added.replace("\"keep\":1", "\"keep\":2");
        let removed = remove_path(&user_edited, &["mcp", "magpie-rust"], true)
            .unwrap()
            .unwrap();
        assert_eq!(
            removed,
            "{\r\n  // header\r\n  \"mcp\": {\"pinned\": {\"type\":\"local\",\"command\":[\"test\"]}},\r\n  \"custom\": {\"keep\":2}\r\n}\r\n"
        );

        // 2. First position in inline object (`magpie-rust` followed by user-added entry).
        let first_pos = "{\"mcpServers\": {\"magpie-rust\": {\"command\": \"m\", \"args\": []}, \"later\": {\"command\": \"l\", \"args\": []}}}\n";
        let rem_first = remove_path(first_pos, &["mcpServers", "magpie-rust"], false)
            .unwrap()
            .unwrap();
        assert_eq!(
            rem_first,
            "{\"mcpServers\": {\"later\": {\"command\": \"l\", \"args\": []}}}\n"
        );

        // 3. Middle position in inline object (`pinned`, `magpie-rust`, `later`).
        let mid_pos = "{\"mcp\": {\"pinned\": {\"type\":\"local\"}, \"magpie-rust\": {\"type\":\"local\"}, \"later\": {\"type\":\"local\"}}}\n";
        let rem_mid = remove_path(mid_pos, &["mcp", "magpie-rust"], true)
            .unwrap()
            .unwrap();
        assert_eq!(
            rem_mid,
            "{\"mcp\": {\"pinned\": {\"type\":\"local\"}, \"later\": {\"type\":\"local\"}}}\n"
        );

        // 4. Inline entry with user block comments between comma/key, between colon/object,
        //    inside the object, and before a trailing comma.
        let with_comments = "{\"mcp\": {\"pinned\": {\"type\":\"local\"}, /* between */ \"magpie-rust\": /* after-colon */ {/* inner */ \"type\":\"local\"}}}\n";
        let rem_comments = remove_path(with_comments, &["mcp", "magpie-rust"], true)
            .unwrap()
            .unwrap();
        assert!(rem_comments.contains("/* between */"), "{rem_comments}");
        assert!(rem_comments.contains("/* after-colon */"), "{rem_comments}");
        assert!(rem_comments.contains("/* inner */"), "{rem_comments}");
        assert!(!rem_comments.contains("magpie-rust"), "{rem_comments}");
        assert!(parse_value(&rem_comments).unwrap()["mcp"]["pinned"].is_object());

        // 5. Multiline entry with user block comment between `:` and `{`.
        let multi_colon = "{\n  \"mcp\": {\n    \"pinned\": {\"type\": \"local\"}, // keep\n    \"magpie-rust\": /* 用户新增 */ {\n      \"type\": \"local\",\n      \"command\": [\"magpie-rust\"]\n    }\n  }\n}\n";
        let rem_multi = remove_path(multi_colon, &["mcp", "magpie-rust"], true)
            .unwrap()
            .unwrap();
        assert!(rem_multi.contains("/* 用户新增 */"), "{rem_multi}");
        assert!(rem_multi.contains("// keep"), "{rem_multi}");
        assert!(!rem_multi.contains("magpie-rust"), "{rem_multi}");
        assert!(parse_value(&rem_multi).unwrap()["mcp"]["pinned"].is_object());

        // 6. Pre-existing empty objects retain exact formatting (`{}`, `{  }`, `{\n  }`).
        for (raw, path, min_kept) in [
            ("{\"mcp\":{}}\n", &["mcp", "magpie-rust"][..], 1),
            ("{\"mcp\":{  }}\n", &["mcp", "magpie-rust"][..], 1),
            ("{\"mcp\":{\n  }}\n", &["mcp", "magpie-rust"][..], 1),
            ("{}", &["mcp", "magpie-rust"][..], 0),
            ("{  }", &["mcp", "magpie-rust"][..], 0),
            ("{\n}\n", &["mcp", "magpie-rust"][..], 0),
            ("{\"mcp\":{}}\n", &["mcp", "servers", "magpie-rust"][..], 1),
            (
                "{\"mcp\":{\"servers\":{  }}}\n",
                &["mcp", "servers", "magpie-rust"][..],
                2,
            ),
        ] {
            let added = set_path(raw, path, &json!({"type": "local", "command": ["m"]})).unwrap();
            let removed = remove_path_keeping_depth(&added, path, min_kept)
                .unwrap()
                .unwrap();
            assert_eq!(removed, raw, "empty object roundtrip failed for {raw:?}");
        }
    }
}
