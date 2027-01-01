//! Optional in-memory privacy redaction and restoration.
//!
//! When enabled (`magpie-rust privacy on`), sensitive values (API keys, private keys,
//! tokens, emails, Luhn-validated payment cards, and checksum-validated ID numbers)
//! are replaced with stable session-scoped placeholders (`{{KIND_xxxxxxxx}}`) before
//! requests leave the gateway, and restored in JSON and SSE responses (including
//! streamed tool-call arguments and cross-protocol bridges).
//!
//! Raw sensitive values live strictly in process memory and are never written to disk,
//! logs, or `/api/status`.

use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap},
    io,
    pin::Pin,
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use axum::body::Bytes;
use futures_util::{Stream, StreamExt};
use serde::de::{self, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::usage::Chunk;

#[cfg(test)]
mod bench;
mod literals;
mod window;

use window::{DeltaWindow, may_rewrite, pending_start, rewrite_complete};

const MAX_PLACEHOLDER_LEN: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SecretKind {
    PrivateKey,
    ApiKey,
    Token,
    Email,
    Card,
    IdNumber,
}

impl SecretKind {
    const ALL: [Self; 6] = [
        Self::PrivateKey,
        Self::ApiKey,
        Self::Token,
        Self::Email,
        Self::Card,
        Self::IdNumber,
    ];

    const fn idx(self) -> usize {
        match self {
            Self::PrivateKey => 0,
            Self::ApiKey => 1,
            Self::Token => 2,
            Self::Email => 3,
            Self::Card => 4,
            Self::IdNumber => 5,
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            Self::PrivateKey => "PRIVATE_KEY",
            Self::ApiKey => "API_KEY",
            Self::Token => "TOKEN",
            Self::Email => "EMAIL",
            Self::Card => "CARD",
            Self::IdNumber => "ID_NUMBER",
        }
    }
}

#[derive(Default)]
struct VaultInner {
    forward: [HashMap<String, String>; 6],
    reverse: HashMap<String, String>,
}

/// Process-local, in-memory-only vault mapping sensitive strings to stable placeholders.
pub struct PrivacyVault {
    salt: [u8; 32],
    has_entries: AtomicBool,
    redacted_count: AtomicU64,
    restored_count: AtomicU64,
    by_kind: [AtomicU64; 6],
    inner: RwLock<VaultInner>,
    literals: literals::LiteralSet,
}

pub fn parse_literal(input: &str) -> Result<String, &'static str> {
    if input.is_empty() || input.len() > window::MAX_PENDING_BYTES {
        return Err("privacy literals must contain 1 to 16384 UTF-8 bytes");
    }
    Ok(input.to_owned())
}

impl Default for PrivacyVault {
    fn default() -> Self {
        Self::with_literals(Vec::new())
    }
}

impl PrivacyVault {
    #[cfg(test)]
    pub fn new() -> Self {
        Self::with_literals(Vec::new())
    }

    pub fn with_literals(literals: Vec<String>) -> Self {
        let mut hasher = Sha256::new();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        hasher.update(now.as_nanos().to_le_bytes());
        hasher.update(std::process::id().to_le_bytes());
        let stack_addr = (&now as *const _) as usize;
        hasher.update(stack_addr.to_le_bytes());
        let boxed = Box::new(0u64);
        let heap_addr = (&*boxed as *const u64) as usize;
        hasher.update(heap_addr.to_le_bytes());
        let salt: [u8; 32] = hasher.finalize().into();
        Self {
            salt,
            has_entries: AtomicBool::new(false),
            redacted_count: AtomicU64::new(0),
            restored_count: AtomicU64::new(0),
            by_kind: std::array::from_fn(|_| AtomicU64::new(0)),
            inner: RwLock::new(VaultInner::default()),
            literals: literals::LiteralSet::new(literals),
        }
    }

    /// Appends a stable placeholder for `(kind, raw)` within this session.
    fn append_placeholder(&self, out: &mut String, kind: SecretKind, raw: &str) {
        let kidx = kind.idx();
        {
            let inner = self.inner.read().expect("privacy vault poisoned");
            if let Some(existing) = inner.forward[kidx].get(raw) {
                self.redacted_count.fetch_add(1, Ordering::Relaxed);
                self.by_kind[kidx].fetch_add(1, Ordering::Relaxed);
                out.push_str(existing);
                return;
            }
        }
        let mut inner = self.inner.write().expect("privacy vault poisoned");
        if let Some(existing) = inner.forward[kidx].get(raw) {
            self.redacted_count.fetch_add(1, Ordering::Relaxed);
            self.by_kind[kidx].fetch_add(1, Ordering::Relaxed);
            out.push_str(existing);
            return;
        }
        let mut nonce = 0u32;
        let placeholder = loop {
            let mut hasher = Sha256::new();
            hasher.update(self.salt);
            hasher.update(kind.tag().as_bytes());
            hasher.update(b"\0");
            hasher.update(raw.as_bytes());
            if nonce > 0 {
                hasher.update(nonce.to_le_bytes());
            }
            let digest = hasher.finalize();
            let candidate = format!(
                "{{{{{}_{:02x}{:02x}{:02x}{:02x}}}}}",
                kind.tag(),
                digest[0],
                digest[1],
                digest[2],
                digest[3]
            );
            match inner.reverse.get(&candidate) {
                Some(prev) if prev != raw => nonce = nonce.wrapping_add(1),
                _ => break candidate,
            }
        };
        inner.forward[kidx].insert(raw.to_owned(), placeholder.clone());
        inner.reverse.insert(placeholder.clone(), raw.to_owned());
        self.has_entries.store(true, Ordering::Release);
        self.redacted_count.fetch_add(1, Ordering::Relaxed);
        self.by_kind[kidx].fetch_add(1, Ordering::Relaxed);
        out.push_str(&placeholder);
    }

    pub fn has_entries(&self) -> bool {
        self.has_entries.load(Ordering::Acquire)
    }

    pub fn stats_json(&self, enabled: bool) -> Value {
        let unique_values = self
            .inner
            .read()
            .expect("privacy vault poisoned")
            .reverse
            .len();
        let mut by_kind: BTreeMap<&'static str, u64> = BTreeMap::new();
        for kind in SecretKind::ALL {
            let count = self.by_kind[kind.idx()].load(Ordering::Relaxed);
            if count > 0 {
                by_kind.insert(kind.tag(), count);
            }
        }
        json!({
            "enabled": enabled,
            "redacted_count": self.redacted_count.load(Ordering::Relaxed),
            "restored_count": self.restored_count.load(Ordering::Relaxed),
            "unique_values": unique_values,
            "by_kind": by_kind,
        })
    }

    /// Redacts sensitive values in a plain text string and returns `(output, count)`.
    #[cfg(test)]
    pub fn redact_text(&self, input: &str) -> (String, u64) {
        if let Some((out, count)) = self.redact_text_if_changed(input) {
            (out, count)
        } else {
            (input.to_owned(), 0)
        }
    }

    fn placeholder_for_display(&self, out: &mut String, kind: SecretKind, raw: &str) {
        let kidx = kind.idx();
        {
            let inner = self.inner.read().expect("privacy vault poisoned");
            if let Some(existing) = inner.forward[kidx].get(raw) {
                out.push_str(existing);
                return;
            }
        }
        let mut hasher = Sha256::new();
        hasher.update(self.salt);
        hasher.update(kind.tag().as_bytes());
        hasher.update(b"\0");
        hasher.update(raw.as_bytes());
        let digest = hasher.finalize();
        use std::fmt::Write as _;
        let _ = write!(
            out,
            "{{{{{}_{:02x}{:02x}{:02x}{:02x}}}}}",
            kind.tag(),
            digest[0],
            digest[1],
            digest[2],
            digest[3]
        );
    }

    fn redact_display_if_changed(&self, input: &str) -> Option<String> {
        if input.len() < 6 && self.literals.is_empty() {
            return None;
        }
        let spans = find_sensitive_spans(input, &self.literals, 0);
        if spans.is_empty() {
            return None;
        }
        let mut out = String::with_capacity(input.len());
        let mut cursor = 0usize;
        let mut changed = false;
        for (start, end, kind) in spans {
            if start < cursor {
                continue;
            }
            out.push_str(&input[cursor..start]);
            self.placeholder_for_display(&mut out, kind, &input[start..end]);
            cursor = end;
            changed = true;
        }
        if !changed {
            return None;
        }
        out.push_str(&input[cursor..]);
        Some(out)
    }

    /// Redacts sensitive patterns and configured literals for observability surfaces
    /// (such as task IDs in `/api/status`, `/api/events`, and CSV exports).
    /// Reuses existing session placeholders without mutating request redaction counters.
    pub fn redact_display(&self, input: &str) -> String {
        self.redact_display_if_changed(input)
            .unwrap_or_else(|| input.to_owned())
    }

    fn redact_text_if_changed(&self, input: &str) -> Option<(String, u64)> {
        if input.len() < 6 && self.literals.is_empty() {
            return None;
        }
        let spans = find_sensitive_spans(input, &self.literals, 0);
        if spans.is_empty() {
            return None;
        }
        let mut out = String::with_capacity(input.len());
        let mut cursor = 0usize;
        let mut count = 0u64;
        for (start, end, kind) in spans {
            if start < cursor {
                continue;
            }
            out.push_str(&input[cursor..start]);
            self.append_placeholder(&mut out, kind, &input[start..end]);
            cursor = end;
            count += 1;
        }
        if count == 0 {
            return None;
        }
        out.push_str(&input[cursor..]);
        Some((out, count))
    }

    /// Redacts sensitive strings inside an already-parsed JSON request `Value` in-place.
    #[inline(never)]
    pub fn redact_request_value(&self, val: &mut Value) -> u64 {
        let mut total = 0u64;
        self.redact_value(val, None, &mut total);
        total
    }

    /// Redacts sensitive strings inside a JSON request body. Returns `(bytes, replacements)`.
    pub fn redact_request_json(&self, body: &Bytes) -> (Bytes, u64) {
        let Ok(mut val) = serde_json::from_slice::<Value>(body) else {
            return (body.clone(), 0);
        };
        let total = self.redact_request_value(&mut val);
        if total == 0 {
            return (body.clone(), 0);
        }
        match serde_json::to_vec(&val) {
            Ok(bytes) => (Bytes::from(bytes), total),
            Err(_) => (body.clone(), 0),
        }
    }

    fn redact_value(&self, val: &mut Value, parent_key: Option<&str>, total: &mut u64) {
        match val {
            Value::String(s) => {
                if parent_key.is_some_and(is_structural_key) {
                    return;
                }
                if matches!(parent_key, Some("arguments" | "partial_json"))
                    && let Ok(mut nested) = serde_json::from_str::<Value>(s)
                {
                    let before = *total;
                    self.redact_value(&mut nested, None, total);
                    if *total != before
                        && let Ok(encoded) = serde_json::to_string(&nested)
                    {
                        *s = encoded;
                    }
                    return;
                }
                if let Some((redacted, count)) = self.redact_text_if_changed(s) {
                    *s = redacted;
                    *total += count;
                }
            }
            Value::Array(items) => {
                for item in items {
                    self.redact_value(item, None, total);
                }
            }
            Value::Object(map) => {
                let is_base64_blob = map.get("type").and_then(Value::as_str) == Some("base64");
                for (k, v) in map.iter_mut() {
                    if is_base64_blob && k == "data" {
                        continue;
                    }
                    self.redact_value(v, Some(k.as_str()), total);
                }
            }
            _ => {}
        }
    }

    /// Restores placeholders inside plain text. When `json_escape` is true, replacement
    /// text is escaped for safe splicing inside a JSON string literal (used for streamed
    /// tool-call `arguments` / `partial_json` fragments).
    #[cfg(test)]
    pub fn restore_text(&self, input: &str, json_escape: bool) -> (String, bool) {
        self.restore_text_if_changed(input, json_escape)
            .map_or_else(|| (input.to_owned(), false), |out| (out, true))
    }

    fn restore_text_if_changed(&self, input: &str, json_escape: bool) -> Option<String> {
        if !self.has_entries() {
            return None;
        }
        // Keep ordinary text out of the iterator and the vault lock.
        let first = input.find('{')?;
        let mut output = None;
        let mut copied_through = 0;
        for (start, end) in placeholders(input, first) {
            let inner = self.inner.read().expect("privacy vault poisoned");
            if let Some(orig) = inner.reverse.get(&input[start..end]) {
                let out = output.get_or_insert_with(|| String::with_capacity(input.len()));
                out.push_str(&input[copied_through..start]);
                if json_escape {
                    push_json_escaped(out, orig);
                } else {
                    out.push_str(orig);
                }
                copied_through = end;
                self.restored_count.fetch_add(1, Ordering::Relaxed);
            }
        }
        let mut out = output?;
        out.push_str(&input[copied_through..]);
        Some(out)
    }

    /// Restores placeholders inside a JSON `Value` in-place.
    pub fn restore_value(&self, val: &mut Value, parent_key: Option<&str>) -> bool {
        if !self.has_entries() {
            return false;
        }
        match val {
            Value::String(s) => {
                if !s.contains("{{") {
                    return false;
                }
                let is_nested_json = matches!(parent_key, Some("arguments" | "partial_json"));
                if is_nested_json && let Ok(mut parsed) = serde_json::from_str::<Value>(s) {
                    if self.restore_value(&mut parsed, None)
                        && let Ok(reencoded) = serde_json::to_string(&parsed)
                    {
                        *s = reencoded;
                        return true;
                    }
                    return false;
                }
                if let Some(restored) = self.restore_text_if_changed(s, is_nested_json) {
                    *s = restored;
                    return true;
                }
                false
            }
            Value::Array(items) => {
                let mut changed = false;
                for item in items {
                    changed |= self.restore_value(item, None);
                }
                changed
            }
            Value::Object(map) => {
                let mut changed = false;
                for (k, v) in map.iter_mut() {
                    changed |= self.restore_value(v, Some(k.as_str()));
                }
                changed
            }
            _ => false,
        }
    }

    /// Restores placeholders in a complete JSON response body.
    #[inline(never)]
    pub fn restore_json_bytes(&self, bytes: &Bytes) -> Bytes {
        if !self.has_entries() || !bytes.windows(2).any(|w| w == b"{{") {
            return bytes.clone();
        }
        let Ok(mut val) = serde_json::from_slice::<Value>(bytes) else {
            return bytes.clone();
        };
        if !self.restore_value(&mut val, None) {
            return bytes.clone();
        }
        serde_json::to_vec(&val)
            .map(Bytes::from)
            .unwrap_or_else(|_| bytes.clone())
    }
}

fn is_structural_key(k: &str) -> bool {
    matches!(
        k,
        "model"
            | "type"
            | "role"
            | "id"
            | "tool_use_id"
            | "call_id"
            | "tool_call_id"
            | "object"
            | "finish_reason"
            | "stop_reason"
            | "media_type"
            | "encoding"
            | "format"
            | "status"
            | "previous_response_id"
            | "conversation"
            | "response_id"
            | "signature"
    )
}

/// Appends the contents of a JSON string literal using serde_json's escapes.
pub(crate) fn push_json_escaped(out: &mut String, text: &str) {
    let Some(first_escape) = text
        .bytes()
        .position(|b| b < 0x20 || matches!(b, b'"' | b'\\'))
    else {
        out.push_str(text);
        return;
    };
    let mut start = 0;
    for (offset, byte) in text.as_bytes()[first_escape..].iter().copied().enumerate() {
        let i = first_escape + offset;
        let escape = match byte {
            b'"' => r#"\""#,
            b'\\' => r"\\",
            b'\n' => r"\n",
            b'\r' => r"\r",
            b'\t' => r"\t",
            0x08 => r"\b",
            0x0c => r"\f",
            0..=0x1f => {
                use std::fmt::Write as _;
                out.push_str(&text[start..i]);
                let _ = write!(out, r"\u{byte:04x}");
                start = i + 1;
                continue;
            }
            _ => continue,
        };
        out.push_str(&text[start..i]);
        out.push_str(escape);
        start = i + 1;
    }
    out.push_str(&text[start..]);
}

/// Only the last two braces of a run can open a placeholder. Consume the
/// entire run once, then inspect at most MAX_PLACEHOLDER_LEN bytes. Slice
/// only at ASCII delimiters, since the window can end inside a code point.
fn placeholders(text: &str, mut pos: usize) -> impl Iterator<Item = (usize, usize)> + '_ {
    let bytes = text.as_bytes();
    std::iter::from_fn(move || {
        loop {
            let first = pos + text[pos..].find('{')?;
            pos = first + 1;
            while bytes.get(pos) == Some(&b'{') {
                pos += 1;
            }
            if pos - first < 2 {
                continue;
            }
            let start = pos - 2;
            let limit = bytes.len().min(start + MAX_PLACEHOLDER_LEN);
            if let Some(i) = bytes[pos..limit].iter().position(|&b| b == b'}') {
                let end = pos + i + 2;
                if end <= limit
                    && bytes[end - 1] == b'}'
                    && is_placeholder_syntax(&text[start..end])
                {
                    pos = end;
                    return Some((start, end));
                }
            }
        }
    })
}

fn is_placeholder_syntax(s: &str) -> bool {
    let Some(inner) = s.strip_prefix("{{").and_then(|t| t.strip_suffix("}}")) else {
        return false;
    };
    let Some((kind, hex)) = inner.rsplit_once('_') else {
        return false;
    };
    matches!(
        kind,
        "PRIVATE_KEY" | "API_KEY" | "TOKEN" | "EMAIL" | "CARD" | "ID_NUMBER"
    ) && hex.len() >= 8
        && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Checks if `tail` could be an incomplete prefix of a `{{KIND_hex}}` placeholder.
fn trailing_placeholder_prefix_len(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    let bytes = text.as_bytes();
    let search_start = bytes.len().saturating_sub(MAX_PLACEHOLDER_LEN);
    for i in search_start..bytes.len() {
        if bytes[i] != b'{' {
            continue;
        }
        let suffix = &text[i..];
        if could_be_placeholder_prefix(suffix) {
            return suffix.len();
        }
    }
    0
}

fn could_be_placeholder_prefix(s: &str) -> bool {
    if s.is_empty() || s.len() >= MAX_PLACEHOLDER_LEN {
        return false;
    }
    if s == "{" || s == "{{" {
        return true;
    }
    let Some(rest) = s.strip_prefix("{{") else {
        return false;
    };
    if rest.contains("}}") {
        return false;
    }
    const PREFIXES: &[&str] = &[
        "PRIVATE_KEY_",
        "API_KEY_",
        "TOKEN_",
        "EMAIL_",
        "CARD_",
        "ID_NUMBER_",
    ];
    for prefix in PREFIXES {
        if prefix.starts_with(rest) {
            return true;
        }
        if let Some(after) = rest.strip_prefix(prefix) {
            let trimmed = after.strip_suffix('}').unwrap_or(after);
            if trimmed.len() <= 16
                && trimmed
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            {
                return true;
            }
        }
    }
    false
}

// ---------- Sensitive pattern scanners (zero external regex dependencies) ----------

type Span = (usize, usize, SecretKind);

/// Each priority pass appends a sorted run. Keep one cursor per earlier run
/// so rejecting a candidate never requires revisiting all previous matches.
fn overlap_cursor<const N: usize>(
    mut runs: [std::ops::Range<usize>; N],
) -> impl FnMut(&[Span], usize, usize) -> bool {
    move |spans, start, end| {
        runs.iter_mut().any(|run| {
            while run.start < run.end && spans[run.start].1 <= start {
                run.start += 1;
            }
            run.start < run.end && spans[run.start].0 < end
        })
    }
}

fn find_sensitive_spans(
    text: &str,
    literals: &literals::LiteralSet,
    url_suffix_end: usize,
) -> Vec<Span> {
    let mut spans = Vec::new();
    let bytes = text.as_bytes();
    let n = bytes.len();

    // 1. PEM private keys (highest priority, may span multiple lines).
    let mut pos = 0;
    while let Some(rel) = text[pos..].find("-----BEGIN ") {
        let start = pos + rel;
        let after_begin = start + "-----BEGIN ".len();
        if let Some(header_end_rel) = text[after_begin..].find("-----") {
            let label = &text[after_begin..after_begin + header_end_rel];
            if is_private_key_label(label) {
                let body_start = after_begin + header_end_rel + 5;
                if let Some(end) = pem_block_end(text, body_start, label) {
                    spans.push((start, end, SecretKind::PrivateKey));
                    pos = end;
                    continue;
                }
                // A truncated paste still leaks key material unless the header's
                // own payload is hidden. Only that payload is covered, so the
                // conversation after it is scanned as usual.
                if let Some(end) =
                    unclosed_pem_payload_end(bytes, body_start, label == "PGP PRIVATE KEY BLOCK")
                {
                    spans.push((start, end, SecretKind::PrivateKey));
                    pos = end;
                    continue;
                }
            }
        }
        pos = after_begin;
    }

    // Each detector visits candidates in source order. Restart the cursor
    // per pass so even dense placeholder ranges are visited only once per pass.
    let placeholder_ranges: Vec<_> = placeholders(text, 0).collect();
    let placeholder_cursor = || {
        let mut ranges = placeholder_ranges.iter().copied().peekable();
        move |start: usize, end: usize| {
            while ranges.peek().is_some_and(|&(_, e)| e <= start) {
                ranges.next();
            }
            ranges.peek().is_some_and(|&(s, _)| s < end)
        }
    };

    // Match URL userinfo before tokens and emails so the entire credential is replaced.
    let mut markers = placeholder_ranges.iter().copied().peekable();
    let pem = 0..spans.len();
    let mut overlaps = overlap_cursor([pem.clone()]);
    let mut urls = Vec::new();
    for url in urls_in(text) {
        if let Some(at) = url.userinfo_end
            && !overlaps(&spans, url.authority.start, at)
        {
            // A marker protects only its own bytes. Hide every gap in the
            // credential, including plaintext between adjacent markers.
            let mut cursor = url.authority.start;
            while let Some(&(start, end)) = markers.peek() {
                if start >= at {
                    break;
                }
                markers.next();
                if cursor < start {
                    spans.push((cursor, start, SecretKind::Token));
                }
                cursor = cursor.max(end);
            }
            if cursor < at {
                spans.push((cursor, at, SecretKind::Token));
            }
        }
        urls.push(url);
    }

    // 3. API keys & tokens (JWT, Bearer), dispatched by first ASCII trigger byte
    // so ordinary text skips prefix checks in a single branch. An accepted
    // match advances to its end, so peers in this pass cannot overlap.
    let mut in_placeholder = placeholder_cursor();
    let userinfo = pem.end..spans.len();
    let mut overlaps = overlap_cursor([pem.clone(), userinfo.clone()]);
    let mut i = 0;
    while i < n {
        match bytes[i] {
            b'e' => {
                // JWT: eyJ...\.eyJ...\....
                if bytes[i..].starts_with(b"eyJ")
                    && is_token_start_boundary(bytes, i)
                    && let Some(end) = match_jwt(bytes, i)
                    && !overlaps(&spans, i, end)
                    && !in_placeholder(i, end)
                {
                    spans.push((i, end, SecretKind::Token));
                    i = end;
                    continue;
                }
            }
            b'B' => {
                // Bearer <token>
                if bytes[i..].starts_with(b"Bearer ") && is_word_boundary_before(bytes, i) {
                    let tok_start = i + 7;
                    let tok_end = scan_token_chars(bytes, tok_start, true);
                    if tok_end - tok_start >= 20
                        && !overlaps(&spans, tok_start, tok_end)
                        && !in_placeholder(tok_start, tok_end)
                    {
                        let tok_str = &text[tok_start..tok_end];
                        if !is_placeholder_syntax(tok_str) {
                            let kind = if match_api_key(bytes, tok_start).is_some() {
                                SecretKind::ApiKey
                            } else {
                                SecretKind::Token
                            };
                            spans.push((tok_start, tok_end, kind));
                            i = tok_end;
                            continue;
                        }
                    }
                }
            }
            b'r' => {
                if bytes[i..].starts_with(b"rt_") && is_token_start_boundary(bytes, i) {
                    let end = scan_token_chars(bytes, i, false);
                    if end - i >= 20 && !overlaps(&spans, i, end) && !in_placeholder(i, end) {
                        spans.push((i, end, SecretKind::Token));
                        i = end;
                        continue;
                    }
                }
                if is_token_start_boundary(bytes, i)
                    && let Some(end) = match_api_key(bytes, i)
                    && !overlaps(&spans, i, end)
                    && !in_placeholder(i, end)
                {
                    spans.push((i, end, SecretKind::ApiKey));
                    i = end;
                    continue;
                }
            }
            b's' | b'p' | b'g' | b'x' | b'h' | b'n' | b'S' | b'A' => {
                if is_token_start_boundary(bytes, i)
                    && let Some(end) = match_api_key(bytes, i)
                    && !overlaps(&spans, i, end)
                    && !in_placeholder(i, end)
                {
                    spans.push((i, end, SecretKind::ApiKey));
                    i = end;
                    continue;
                }
            }
            _ => {}
        }
        i += 1;
    }

    // 4. Email addresses.
    let mut in_placeholder = placeholder_cursor();
    let tokens = userinfo.end..spans.len();
    let mut overlaps = overlap_cursor([pem.clone(), userinfo.clone(), tokens.clone()]);
    let mut urls = urls.iter().peekable();
    let mut at_pos = 0;
    while let Some(rel) = text[at_pos..].find('@') {
        let at = at_pos + rel;
        at_pos = at + 1;
        while urls.peek().is_some_and(|url| url.end <= at) {
            urls.next();
        }
        if at >= url_suffix_end
            && urls.peek().is_none_or(|url| at < url.authority.start)
            && let Some((start, end)) = match_email_at(bytes, at)
            && (spans.len() == tokens.end || spans.last().unwrap().1 <= start)
            && !overlaps(&spans, start, end)
            && !in_placeholder(start, end)
        {
            spans.push((start, end, SecretKind::Email));
        }
    }

    // 5. Payment card numbers (Luhn + IIN prefix) and ID numbers (Chinese 18-digit GB 11643, US SSN).
    let mut in_placeholder = placeholder_cursor();
    let emails = tokens.end..spans.len();
    let mut overlaps = overlap_cursor([pem, userinfo, tokens, emails]);
    let mut j = 0;
    while j < n {
        if bytes[j].is_ascii_digit() && is_num_boundary_before(bytes, j) {
            // Try US SSN: NNN-NN-NNNN
            if let Some(end) = match_us_ssn(bytes, j)
                && !overlaps(&spans, j, end)
                && !in_placeholder(j, end)
            {
                spans.push((j, end, SecretKind::IdNumber));
                j = end;
                continue;
            }
            // Try Chinese 18-digit ID (GB 11643-1999)
            if let Some(end) = match_cn_id(bytes, j)
                && !overlaps(&spans, j, end)
                && !in_placeholder(j, end)
            {
                spans.push((j, end, SecretKind::IdNumber));
                j = end;
                continue;
            }
            // Try Luhn-validated payment card (13..=19 digits, optional single space/hyphen separators)
            if let Some(end) = match_payment_card(bytes, j)
                && !overlaps(&spans, j, end)
                && !in_placeholder(j, end)
            {
                spans.push((j, end, SecretKind::Card));
                j = end;
                continue;
            }
        }
        j += 1;
    }

    if !literals.is_empty() {
        push_literal_spans(&mut spans, &placeholder_ranges, literals, text);
    }
    spans.sort_unstable_by_key(|&(start, end, _)| (start, std::cmp::Reverse(end)));
    let mut write = 0;
    for read in 0..spans.len() {
        let span = spans[read];
        if write > 0 && span.0 < spans[write - 1].1 {
            spans[write - 1].1 = spans[write - 1].1.max(span.1);
        } else {
            spans[write] = span;
            write += 1;
        }
    }
    spans.truncate(write);
    spans
}

/// Base64 characters a PEM payload needs before a block without footer is
/// treated as a key. One full PEM line is 64 characters, and ordinary prose or
/// code after a bare header stops at its first space or punctuation.
const UNCLOSED_PEM_MIN_PAYLOAD: usize = 64;

/// Longest armor label accepted in a PEM or OpenPGP header.
const PEM_LABEL_MAX: usize = 32;

/// Whether a `-----BEGIN <label>-----` header opens private key material.
/// Covers PEM (`RSA PRIVATE KEY`, `OPENSSH PRIVATE KEY`, ...) and OpenPGP
/// armor (`PGP PRIVATE KEY BLOCK`).
fn is_private_key_label(label: &str) -> bool {
    label.len() <= PEM_LABEL_MAX
        && (label.ends_with("PRIVATE KEY") || label == "PGP PRIVATE KEY BLOCK")
}

/// A footer belongs only to the current block and JSON string. Stopping
/// at the next BEGIN also bounds the scan for repeated unclosed headers.
fn pem_block_end(text: &str, body_start: usize, label: &str) -> Option<usize> {
    let body = &text[body_start..];
    for (offset, marker) in body.match_indices(['"', '-']) {
        let rest = &body[offset..];
        if marker == "\"" || rest.starts_with("-----BEGIN ") {
            break;
        }
        if let Some(after) = rest
            .strip_prefix("-----END ")
            .and_then(|s| s.strip_prefix(label))
            .and_then(|s| s.strip_prefix("-----"))
        {
            return Some(text.len() - after.len());
        }
    }
    None
}

fn pem_base64_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=')
}

/// The first separator fixes the JSON escaping level for this block.
/// Each additional JSON string layer doubles the number of backslashes.
#[derive(Clone, Copy)]
struct PemLines {
    slashes: usize,
    escaped_cr_only: bool,
}

impl PemLines {
    fn new(first: &[u8]) -> Self {
        let slashes = first.iter().take(9).take_while(|&&b| b == b'\\').count();
        let k = match slashes {
            1 | 2 | 4 | 8 => slashes,
            _ => 0,
        };
        // Only opt into standalone escaped CR at the BEGIN line. Otherwise
        // a metadata path such as C:\report would end the line early.
        let escaped_cr_only =
            k > 0 && first.get(k) == Some(&b'r') && !Self::escaped_lf(&first[k + 1..], k);
        Self {
            slashes: k,
            escaped_cr_only,
        }
    }

    fn escaped_lf(rest: &[u8], k: usize) -> bool {
        rest.strip_prefix(&[b'\\'; 8][..k])
            .is_some_and(|s| s.starts_with(b"n"))
    }

    fn break_len(self, rest: &[u8]) -> usize {
        let k = self.slashes;
        if k == 0 {
            return match rest {
                [b'\r', b'\n', ..] => 2,
                [b'\n' | b'\r', ..] => 1,
                _ => 0,
            };
        }
        let prefix = &[b'\\'; 8][..k];
        let Some(after) = rest.strip_prefix(prefix) else {
            return 0;
        };
        if self.escaped_cr_only {
            return if after.starts_with(b"r") { k + 1 } else { 0 };
        }
        match after {
            [b'n', ..] => k + 1,
            [b'r', tail @ ..] if Self::escaped_lf(tail, k) => 2 * (k + 1),
            _ => 0,
        }
    }

    /// Scan whole backslash runs so a literal escaped path separator cannot
    /// be reinterpreted as the start of a newline on the next iteration.
    fn header_end(self, bytes: &[u8], start: usize) -> Option<usize> {
        let limit = bytes.len().min(start + PEM_HEADER_LINE_MAX);
        let k = self.slashes;
        let mut i = start;
        while i < limit {
            match bytes[i] {
                b'"' => return None,
                b'\r' | b'\n' => return (k == 0).then_some(i),
                b'\\' if k > 0 => {
                    let run = i;
                    while i < limit && bytes[i] == b'\\' {
                        i += 1;
                    }
                    let m = i - run;
                    if m < k || i == limit {
                        continue;
                    }
                    let at = i - k;
                    let len = self.break_len(&bytes[at..]);
                    // A hand-joined path may end in a bare backslash before
                    // CRLF. Its matching LF still identifies the full separator.
                    if len > 0 && ((m - k).is_multiple_of(2 * k) || len == 2 * (k + 1)) {
                        return Some(at);
                    }
                }
                _ => i += 1,
            }
        }
        None
    }
}

/// Longest armor header line (RFC 1421 `Proc-Type:`/`DEK-Info:`, RFC 4880
/// `Version:`/`Comment:`/...) accepted before the payload.
const PEM_HEADER_LINE_MAX: usize = 128;
/// Most armor header lines accepted before the payload.
const PEM_HEADER_LINES_MAX: usize = 8;

/// Length of an armor header name followed by `": "`, such as `Comment: `.
fn pem_header_name(rest: &[u8]) -> Option<usize> {
    let name = rest
        .iter()
        .take(32)
        .position(|&b| !(b.is_ascii_alphanumeric() || b == b'-'))?;
    (name > 0 && rest[0].is_ascii_uppercase() && rest[name..].starts_with(b": "))
        .then_some(name + 2)
}

/// Whether a line break, the end of the text, or a truncation boundary follows
/// `i`: a closing JSON or Markdown quote, `...`, or `…`. Horizontal whitespace
/// before any of these is allowed.
fn pem_line_end(bytes: &[u8], mut i: usize, lines: PemLines) -> bool {
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    let rest = &bytes[i..];
    rest.is_empty()
        || lines.break_len(rest) > 0
        // A different wrapping level can terminate the paste, but cannot
        // introduce another payload line within it.
        || matches!(rest, [b'\r' | b'\n', ..] | [b'\\', b'n' | b'r', ..])
        || matches!(rest[0], b'"' | b'\'' | b'`')
        || (rest[0] == b'\\' && rest.iter().find(|&&b| b != b'\\') == Some(&b'"'))
        || rest.starts_with(b"...")
        || rest.starts_with("…".as_bytes())
        || rest.starts_with(b"-----")
}

/// Whether a short final line is base64 that ends a key rather than a word
/// typed after it: it carries `=` padding, a digit, `+` or `/`, or mixed case.
fn pem_tail_line(line: &[u8]) -> bool {
    let upper = line.iter().any(u8::is_ascii_uppercase);
    let lower = line.iter().any(u8::is_ascii_lowercase);
    let other = line.iter().any(|b| !b.is_ascii_alphabetic());
    other || (upper && lower && line.len() >= 8 && !line[1..].iter().all(u8::is_ascii_lowercase))
}

/// End of the base64 payload that follows a private-key header whose footer
/// never arrives, or `None` when the body does not look like key material.
///
/// The payload is a series of base64 runs on lines of one fixed width (the
/// last line may be shorter), each optionally indented and followed by
/// trailing spaces. A short last line must look like base64 rather than a word.
/// Armor headers and one blank line may precede it. The scan never passes `-`,
/// so scans for distinct headers read disjoint bytes, and header lines are
/// capped in count and length, which keeps the whole pass linear.
fn unclosed_pem_payload_end(bytes: &[u8], body_start: usize, pgp: bool) -> Option<usize> {
    let n = bytes.len();
    let mut i = body_start;
    let mut end = body_start;
    let (mut chars, mut upper, mut lower, mut other) = (0usize, false, false, false);
    let mut headers = 0;
    let mut blank_seen = false;
    let mut width = 0;
    let mut short_seen = false;
    let skip_spaces = |mut pos: usize| {
        while pos < n && matches!(bytes[pos], b' ' | b'\t') {
            pos += 1;
        }
        pos
    };
    let lines = PemLines::new(&bytes[skip_spaces(body_start)..]);
    loop {
        // Trailing spaces may sit between a payload line and its line break.
        let k = skip_spaces(i);
        let sep = lines.break_len(&bytes[k..]);
        if sep == 0 && i > body_start {
            break;
        }
        i = skip_spaces(k + sep);
        if chars == 0
            && !blank_seen
            && headers < PEM_HEADER_LINES_MAX
            && (bytes[i..].starts_with(b"Proc-Type:")
                || bytes[i..].starts_with(b"DEK-Info:")
                || pem_header_name(&bytes[i..]).is_some())
        {
            let header_start = i;
            i = lines.header_end(bytes, i)?;
            headers += 1;
            // A manually pasted path such as C:\a\b\n_dir may contain an
            // unescaped LF spelling. Only accept a short path continuation
            // before a blank line, still subject to the full payload checks.
            if pgp
                && lines.slashes > 0
                && headers < PEM_HEADER_LINES_MAX
                && bytes[header_start..=i]
                    .windows(2)
                    .any(|pair| pair == b":\\")
            {
                let next = i + lines.break_len(&bytes[i..]);
                if let Some(end) = lines.header_end(bytes, next)
                    && (1..UNCLOSED_PEM_MIN_PAYLOAD).contains(&(end - next))
                    && bytes[next..end]
                        .iter()
                        .all(|b| b.is_ascii_alphanumeric() || b"_-./\\".contains(b))
                    && lines.break_len(&bytes[end + lines.break_len(&bytes[end..])..]) > 0
                {
                    i = end;
                    headers += 1;
                }
            }
            continue;
        }
        let line = i;
        while i < n && pem_base64_byte(bytes[i]) {
            i += 1;
        }
        if i == line {
            // One blank line may separate armor headers, or an OpenPGP header
            // line, from the payload.
            if sep == 0 || chars > 0 || blank_seen {
                break;
            }
            blank_seen = true;
            continue;
        }
        if !pem_line_end(bytes, i, lines) {
            break;
        }
        let run = &bytes[line..i];
        // OpenPGP armor can end with a CRC line even after a short last row.
        if pgp && width > 0 && run.len() == 5 && run[0] == b'=' {
            end = i;
            break;
        }
        if short_seen {
            break;
        }
        let short = width > 0 && run.len() < width;
        // Encoders wrap at one width: a longer line, or a short line that reads
        // as a word (`Thanks`, `OK`), is text typed after the key.
        if width > 0 && run.len() > width {
            break;
        }
        if short && !pem_tail_line(run) {
            // A CRC on the next line resolves an otherwise ambiguous PGP tail.
            // Keep the old end unless the CRC is actually present.
            if pgp {
                short_seen = true;
                continue;
            }
            break;
        }
        for &b in run {
            upper |= b.is_ascii_uppercase();
            lower |= b.is_ascii_lowercase();
            other |= !b.is_ascii_alphabetic();
        }
        chars += run.len();
        end = i;
        if short && !pgp {
            break;
        }
        short_seen = short;
        width = run.len();
    }
    (chars >= UNCLOSED_PEM_MIN_PAYLOAD && upper && lower && other).then_some(end)
}

/// Literal matches at or below this count are pushed as found.
const LITERAL_SPANS_DIRECT: usize = 64;
/// Longest text reduced through a per-byte table (4 bytes per text byte).
const LITERAL_TABLE_MAX: usize = 1 << 20;

/// Appends every literal match that does not overlap a placeholder.
///
/// The final merge joins overlapping spans and keeps the kind of the span that
/// sorts first, by start and then by longest end. A literal span inside another
/// literal span can never sort first in its group, so dropping it leaves the
/// merged output unchanged. Nested rules (`x`, `xx`, ...) produce many such
/// spans, so beyond a small count they are reduced in one pass over the text
/// instead of being sorted with the rest.
fn push_literal_spans(
    spans: &mut Vec<Span>,
    placeholder_ranges: &[(usize, usize)],
    literals: &literals::LiteralSet,
    text: &str,
) {
    let outside = |start: usize, end: usize| {
        // Matches arrive in no particular order, so test placeholders by
        // binary search instead of a forward-only cursor.
        let next = placeholder_ranges.partition_point(|&(_, e)| e <= start);
        placeholder_ranges.get(next).is_none_or(|&(s, _)| s >= end)
    };
    // A full byte table costs more than sorting sparse hits on long inputs.
    let len = text.len();
    let direct = LITERAL_SPANS_DIRECT.max(len / 64);
    let mut found = Vec::new();
    let mut longest: Vec<u32> = Vec::new();
    literals.for_each_match(text, |start, end| {
        if !outside(start, end) {
            return;
        }
        if longest.is_empty() {
            found.push((start, end));
            if found.len() <= direct || len > LITERAL_TABLE_MAX {
                return;
            }
            longest = vec![0; len + 1];
            for (s, e) in found.drain(..) {
                longest[s] = longest[s].max(e as u32);
            }
        } else {
            longest[start] = longest[start].max(end as u32);
        }
    });
    if longest.is_empty() {
        spans.extend(found.into_iter().map(|(s, e)| (s, e, SecretKind::Token)));
        return;
    }
    let mut reach = 0usize;
    for (start, &end) in longest.iter().enumerate() {
        let end = end as usize;
        if end > reach {
            spans.push((start, end, SecretKind::Token));
            reach = end;
        }
    }
}

const URL_SCHEMES: &[&str] = &[
    "http",
    "https",
    "postgres",
    "postgresql",
    "mysql",
    "mysql2",
    "mariadb",
    "redis",
    "rediss",
    "mongodb",
    "mongodb+srv",
    "amqp",
    "amqps",
    "ws",
    "wss",
    "ftp",
    "ftps",
    "sftp",
    "ssh",
    "ldap",
    "ldaps",
    "smtp",
    "smtps",
    "imap",
    "imaps",
    "nats",
    "mqtt",
    "mqtts",
];

struct UrlRegion {
    start: usize,
    authority: std::ops::Range<usize>,
    end: usize,
    userinfo_end: Option<usize>,
}

impl UrlRegion {
    fn has_suffix(&self) -> bool {
        self.authority.end < self.end
    }

    fn suffix_covers(&self, offset: usize) -> bool {
        self.has_suffix() && (self.authority.end..=self.end).contains(&offset)
    }
}

fn url_scheme_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')
}

fn url_delimiter(c: char) -> bool {
    c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | '"' | '`' | '\\')
}

fn urls_in(text: &str) -> impl Iterator<Item = UrlRegion> {
    // Nested URLs in a query share the same delimiter.
    let mut end = 0;
    text.match_indices("://").filter_map(move |(separator, _)| {
        let scheme_start = text.as_bytes()[..separator]
            .iter()
            .rposition(|&b| !url_scheme_byte(b))
            .map_or(0, |i| i + 1);
        let scheme = &text[scheme_start..separator];
        if !URL_SCHEMES.iter().any(|s| s.eq_ignore_ascii_case(scheme)) {
            return None;
        }
        let authority_start = separator + 3;
        let remainder = &text[authority_start..];
        // RFC 3986 §3.2 ends authority at the first slash, question mark, or hash.
        // In prose it can also end at a whitespace or other URL delimiter.
        let authority_len = remainder
            .find(|c| matches!(c, '/' | '?' | '#') || url_delimiter(c))
            .unwrap_or(remainder.len());
        let authority_end = authority_start + authority_len;
        if authority_end > end {
            end = text[authority_end..]
                .find(url_delimiter)
                .map_or(text.len(), |i| authority_end + i);
        }
        // Tolerate unescaped @ inside userinfo by using the last @ in the authority.
        let userinfo_end = remainder[..authority_len]
            .rfind('@')
            .filter(|&at| at > 0)
            .map(|at| authority_start + at);
        Some(UrlRegion {
            start: scheme_start,
            authority: authority_start..authority_end,
            end,
            userinfo_end,
        })
    })
}

fn is_word_boundary_before(bytes: &[u8], i: usize) -> bool {
    i == 0 || !bytes[i - 1].is_ascii_alphanumeric() && bytes[i - 1] != b'_'
}

fn is_token_start_boundary(bytes: &[u8], i: usize) -> bool {
    i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || matches!(bytes[i - 1], b'_' | b'-' | b'.'))
}

fn is_num_boundary_before(bytes: &[u8], i: usize) -> bool {
    i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_')
}

fn is_num_boundary_after(bytes: &[u8], end: usize) -> bool {
    end >= bytes.len() || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_')
}

fn scan_token_chars(bytes: &[u8], start: usize, allow_extra: bool) -> usize {
    let mut i = start;
    while i < bytes.len() {
        let b = bytes[i];
        let ok = b.is_ascii_alphanumeric()
            || matches!(b, b'_' | b'-')
            || (allow_extra && matches!(b, b'.' | b'+' | b'/' | b'=' | b'~'));
        if !ok {
            break;
        }
        i += 1;
    }
    i
}

// (prefix, min_total_len, allow_dots)
const API_KEY_PREFIXES: &[(&[u8], usize, bool)] = &[
    (b"sk-ant-", 24, false),
    (b"sk-proj-", 24, false),
    (b"sk-svcacct-", 24, false),
    (b"sk-admin-", 24, false),
    (b"sk-or-v1-", 24, false),
    (b"sk_live_", 20, false),
    (b"sk_test_", 20, false),
    (b"pk_live_", 20, false),
    (b"pk_test_", 20, false),
    (b"rk_live_", 20, false),
    (b"rk_test_", 20, false),
    (b"github_pat_", 30, false),
    (b"ghp_", 24, false),
    (b"gho_", 24, false),
    (b"ghu_", 24, false),
    (b"ghs_", 24, false),
    (b"ghr_", 24, false),
    (b"glpat-", 20, false),
    (b"xoxb-", 20, false),
    (b"xoxp-", 20, false),
    (b"xoxa-", 20, false),
    (b"xoxr-", 20, false),
    (b"xoxs-", 20, false),
    (b"hf_", 24, false),
    (b"gsk_", 24, false),
    (b"npm_", 24, false),
    (b"pypi-", 24, false),
    (b"SG.", 36, true),
    (b"sk-", 20, false),
];

// Generated from the same rules used for matching so ordinary word starts
// avoid walking the prefix table without maintaining a parallel allowlist.
const API_KEY_SECOND_BYTES: [u128; 128] = {
    let mut table = [0; 128];
    let mut i = 0;
    while i < API_KEY_PREFIXES.len() {
        let prefix = API_KEY_PREFIXES[i].0;
        table[prefix[0] as usize] |= 1 << prefix[1];
        i += 1;
    }
    table
};

fn match_api_key(bytes: &[u8], start: usize) -> Option<usize> {
    let rest = &bytes[start..];
    let [first, second, ..] = rest else {
        return None;
    };
    if first.is_ascii()
        && second.is_ascii()
        && API_KEY_SECOND_BYTES[*first as usize] & (1 << second) != 0
        && let Some(end) = match_prefixed_api_key(bytes, start)
    {
        return Some(end);
    }
    // AWS and Google keys share this first byte and have fixed lengths.
    if *first != b'A' {
        return None;
    }
    // AWS access key ID: AKIA or ASIA + 16 uppercase alphanumeric chars = 20 chars exact
    if (rest.starts_with(b"AKIA") || rest.starts_with(b"ASIA")) && rest.len() >= 20 {
        let candidate = &rest[..20];
        if candidate
            .iter()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            && is_num_boundary_after(bytes, start + 20)
        {
            return Some(start + 20);
        }
    }
    // Google API Key: AIza + 35 chars
    if rest.starts_with(b"AIza") && rest.len() >= 39 {
        let end = scan_token_chars(bytes, start, false);
        if end - start == 39 {
            return Some(end);
        }
    }
    None
}

fn match_prefixed_api_key(bytes: &[u8], start: usize) -> Option<usize> {
    let rest = &bytes[start..];
    for &(prefix, min_len, allow_dots) in API_KEY_PREFIXES {
        if rest.starts_with(prefix) {
            let end = if allow_dots {
                let mut k = start;
                while k < bytes.len()
                    && (bytes[k].is_ascii_alphanumeric() || matches!(bytes[k], b'_' | b'-' | b'.'))
                {
                    k += 1;
                }
                k
            } else {
                scan_token_chars(bytes, start, false)
            };
            if end - start >= min_len {
                // For generic `sk-`, ensure the suffix has at least one digit or length >= 24
                // so normal hyphenated words never match.
                if prefix == b"sk-" {
                    let suffix = &bytes[start + 3..end];
                    let has_digit = suffix.iter().any(u8::is_ascii_digit);
                    if !has_digit && suffix.len() < 24 {
                        return None;
                    }
                }
                return Some(end);
            }
        }
    }
    None
}

fn match_jwt(bytes: &[u8], start: usize) -> Option<usize> {
    let is_b64 = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_');
    let mut i = start;
    while i < bytes.len() && is_b64(bytes[i]) {
        i += 1;
    }
    if i - start < 10 || i >= bytes.len() || bytes[i] != b'.' {
        return None;
    }
    let seg2_start = i + 1;
    if !bytes[seg2_start..].starts_with(b"eyJ") {
        return None;
    }
    i = seg2_start;
    while i < bytes.len() && is_b64(bytes[i]) {
        i += 1;
    }
    if i - seg2_start < 10 || i >= bytes.len() || bytes[i] != b'.' {
        return None;
    }
    let seg3_start = i + 1;
    i = seg3_start;
    while i < bytes.len() && is_b64(bytes[i]) {
        i += 1;
    }
    if i - seg3_start < 10 {
        return None;
    }
    Some(i)
}

fn match_email_at(bytes: &[u8], at: usize) -> Option<(usize, usize)> {
    if at == 0 || at + 3 >= bytes.len() {
        return None;
    }
    let is_local =
        |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-');
    let mut start = at;
    while start > 0 && is_local(bytes[start - 1]) {
        start -= 1;
    }
    let local = &bytes[start..at];
    if local.is_empty()
        || local.len() > 64
        || local[0] == b'.'
        || local[local.len() - 1] == b'.'
        || local.windows(2).any(|w| w == b"..")
    {
        return None;
    }
    // Check domain
    let mut end = at + 1;
    while end < bytes.len()
        && (bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'.' | b'-'))
    {
        end += 1;
    }
    // Strip trailing dot (e.g. sentence-ending period "user@example.com.")
    while end > at + 1 && bytes[end - 1] == b'.' {
        end -= 1;
    }
    let domain = &bytes[at + 1..end];
    if domain.len() < 4 || domain.len() > 253 || !domain.contains(&b'.') {
        return None;
    }
    let mut label_count = 0usize;
    let mut tld: &[u8] = &[];
    for label in domain.split(|&b| b == b'.') {
        if label.is_empty()
            || label.len() > 63
            || label[0] == b'-'
            || label[label.len() - 1] == b'-'
        {
            return None;
        }
        label_count += 1;
        tld = label;
    }
    if label_count < 2 {
        return None;
    }
    if tld.len() < 2 || tld.len() > 24 || !tld.iter().all(u8::is_ascii_alphabetic) {
        return None;
    }
    // Avoid matching `@` in package versions or paths preceded by `/` without whitespace/quote
    if start > 0 && bytes[start - 1] == b'@' {
        return None;
    }
    Some((start, end))
}

fn match_us_ssn(bytes: &[u8], start: usize) -> Option<usize> {
    if start + 11 > bytes.len() {
        return None;
    }
    let s = &bytes[start..start + 11];
    if s[3] != b'-' || s[6] != b'-' {
        return None;
    }
    if !is_num_boundary_after(bytes, start + 11) {
        return None;
    }
    let digits = [s[0], s[1], s[2], s[4], s[5], s[7], s[8], s[9], s[10]];
    if !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let area = (s[0] - b'0') as u16 * 100 + (s[1] - b'0') as u16 * 10 + (s[2] - b'0') as u16;
    let group = (s[4] - b'0') as u16 * 10 + (s[5] - b'0') as u16;
    let serial = (s[7] - b'0') as u16 * 1000
        + (s[8] - b'0') as u16 * 100
        + (s[9] - b'0') as u16 * 10
        + (s[10] - b'0') as u16;
    if area == 0 || area == 666 || area >= 900 || group == 0 || serial == 0 {
        return None;
    }
    Some(start + 11)
}

fn match_cn_id(bytes: &[u8], start: usize) -> Option<usize> {
    if start + 18 > bytes.len() {
        return None;
    }
    let s = &bytes[start..start + 18];
    if !is_num_boundary_after(bytes, start + 18) {
        return None;
    }
    if !s[..17].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let check_char = s[17].to_ascii_uppercase();
    if !(check_char.is_ascii_digit() || check_char == b'X') {
        return None;
    }
    let province = (s[0] - b'0') * 10 + (s[1] - b'0');
    if !((11..=65).contains(&province) || matches!(province, 71 | 81 | 82)) {
        return None;
    }
    let year = (s[6] - b'0') as u16 * 1000
        + (s[7] - b'0') as u16 * 100
        + (s[8] - b'0') as u16 * 10
        + (s[9] - b'0') as u16;
    let month = (s[10] - b'0') * 10 + (s[11] - b'0');
    let day = (s[12] - b'0') * 10 + (s[13] - b'0');
    if !(1900..=2099).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    const WEIGHTS: [u32; 17] = [7, 9, 10, 5, 8, 4, 2, 1, 6, 3, 7, 9, 10, 5, 8, 4, 2];
    const CHECKS: &[u8; 11] = b"10X98765432";
    let sum: u32 = s[..17]
        .iter()
        .zip(WEIGHTS)
        .map(|(&b, w)| (b - b'0') as u32 * w)
        .sum();
    if CHECKS[(sum % 11) as usize] != check_char {
        return None;
    }
    Some(start + 18)
}

fn match_payment_card(bytes: &[u8], start: usize) -> Option<usize> {
    let mut digits = [0u8; 21];
    let mut digits_len = 0usize;
    let mut i = start;
    let mut last_was_sep = false;
    let mut sep_char: Option<u8> = None;
    while i < bytes.len() && digits_len <= 20 {
        let b = bytes[i];
        if b.is_ascii_digit() {
            digits[digits_len] = b - b'0';
            digits_len += 1;
            last_was_sep = false;
            i += 1;
        } else if matches!(b, b' ' | b'-') && !last_was_sep && digits_len > 0 {
            // Require consistent separator if one was already used, and next byte must be a digit.
            if sep_char.is_some_and(|prev| prev != b) {
                break;
            }
            if i + 1 >= bytes.len() || !bytes[i + 1].is_ascii_digit() {
                break;
            }
            sep_char = Some(b);
            last_was_sep = true;
            i += 1;
        } else {
            break;
        }
    }
    if !(13..=19).contains(&digits_len) {
        return None;
    }
    if !is_num_boundary_after(bytes, i) {
        return None;
    }
    let slice = &digits[..digits_len];
    if !valid_card_iin(slice) || !luhn_valid(slice) {
        return None;
    }
    Some(i)
}

fn valid_card_iin(d: &[u8]) -> bool {
    let len = d.len();
    let d1 = d[0];
    let d2 = d[0] * 10 + d[1];
    let d3 = d2 as u16 * 10 + d[2] as u16;
    let d4 = d3 * 10 + d[3] as u16;
    // Visa
    if d1 == 4 && matches!(len, 13 | 16 | 19) {
        return true;
    }
    // Mastercard
    if ((51..=55).contains(&d2) || (2221..=2720).contains(&d4)) && len == 16 {
        return true;
    }
    // Amex
    if matches!(d2, 34 | 37) && len == 15 {
        return true;
    }
    // Discover
    if (d4 == 6011 || (644..=649).contains(&d3) || d2 == 65) && matches!(len, 16 | 19) {
        return true;
    }
    // UnionPay
    if d2 == 62 && (16..=19).contains(&len) {
        return true;
    }
    // JCB
    if (3528..=3589).contains(&d4) && (16..=19).contains(&len) {
        return true;
    }
    // Diners Club
    if ((300..=305).contains(&d3) || matches!(d2, 36 | 38)) && matches!(len, 14 | 16) {
        return true;
    }
    false
}

fn luhn_valid(digits: &[u8]) -> bool {
    let mut sum = 0u32;
    let mut double = false;
    for &d in digits.iter().rev() {
        let mut v = d as u32;
        if double {
            v *= 2;
            if v > 9 {
                v -= 9;
            }
        }
        sum += v;
        double = !double;
    }
    sum % 10 == 0
}

// ---------- SSE streaming restoration ----------

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum SlotKey {
    AnthropicText(u64),
    AnthropicThinking(u64),
    AnthropicJson(u64),
    OpenAiContent(u64),
    OpenAiToolArgs(u64, u64),
    ResponsesText(u64, u64),
    ResponsesFnArgs(u64),
    GeminiText(u64, u64),
}

const MAX_PENDING_SLOTS: usize = 64;
const INVALID_SSE_DATA: &str = "invalid_privacy_sse_data";

struct PendingSlot {
    window: DeltaWindow,
    template_event: Option<String>,
    template_json: Value,
}

struct SseRestorer {
    vault: Arc<PrivacyVault>,
    slots: HashMap<SlotKey, PendingSlot>,
    last_sequence: Option<u64>,
    renumbering: bool,
}

#[derive(Clone, Copy)]
enum SseField {
    Structural,
    EventType,
    Arguments,
    Delta,
    Other,
}

impl<'de> serde::Deserialize<'de> for SseField {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct FieldVisitor;
        impl<'de> Visitor<'de> for FieldVisitor {
            type Value = SseField;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a JSON field name")
            }

            fn visit_str<E>(self, key: &str) -> Result<SseField, E> {
                Ok(match key {
                    "type" => SseField::EventType,
                    "arguments" | "partial_json" => SseField::Arguments,
                    "content" | "text" | "delta" | "thinking" => SseField::Delta,
                    key if is_structural_key(key) => SseField::Structural,
                    _ => SseField::Other,
                })
            }
        }
        deserializer.deserialize_identifier(FieldVisitor)
    }
}

/// Inspects JSON fields and strings without allocating owned keys or a DOM.
struct EventScan<'a> {
    vault: &'a PrivacyVault,
    field: SseField,
}

impl<'de> de::DeserializeSeed<'de> for EventScan<'_> {
    type Value = bool;
    fn deserialize<D: de::Deserializer<'de>>(self, deserializer: D) -> Result<bool, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for EventScan<'_> {
    type Value = bool;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("any JSON value")
    }

    fn visit_str<E>(self, text: &str) -> Result<bool, E> {
        if text.is_empty() {
            return Ok(false);
        }
        Ok(match self.field {
            // Responses tool arguments use "delta", including the opening JSON
            // punctuation that must reach the inner string lexer.
            SseField::EventType => text == "response.function_call_arguments.delta",
            SseField::Structural => false,
            SseField::Arguments => true,
            SseField::Delta => {
                may_rewrite(self.vault, text) || pending_start(self.vault, text) < text.len()
            }
            SseField::Other => may_rewrite(self.vault, text),
        })
    }

    fn visit_bool<E>(self, _: bool) -> Result<bool, E> {
        Ok(false)
    }
    fn visit_i64<E>(self, _: i64) -> Result<bool, E> {
        Ok(false)
    }
    fn visit_u64<E>(self, _: u64) -> Result<bool, E> {
        Ok(false)
    }
    fn visit_f64<E>(self, _: f64) -> Result<bool, E> {
        Ok(false)
    }
    fn visit_unit<E>(self) -> Result<bool, E> {
        Ok(false)
    }
    fn visit_none<E>(self) -> Result<bool, E> {
        Ok(false)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<bool, A::Error> {
        let mut found = false;
        while let Some(item) = seq.next_element_seed(EventScan {
            vault: self.vault,
            field: SseField::Other,
        })? {
            found |= item;
        }
        Ok(found)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<bool, A::Error> {
        let mut found = false;
        while let Some(field) = map.next_key::<SseField>()? {
            if found || matches!(field, SseField::Structural) {
                map.next_value::<IgnoredAny>()?;
            } else {
                found = map.next_value_seed(EventScan {
                    vault: self.vault,
                    field,
                })?;
            }
        }
        Ok(found)
    }
}

fn rewrite_sse_value(
    vault: &PrivacyVault,
    val: &mut Value,
    key: Option<&str>,
    restore: bool,
) -> bool {
    match val {
        Value::String(s) if !key.is_some_and(is_structural_key) => {
            if matches!(key, Some("arguments" | "partial_json"))
                && let Ok(mut parsed) = serde_json::from_str::<Value>(s)
            {
                if rewrite_sse_value(vault, &mut parsed, None, restore)
                    && let Ok(encoded) = serde_json::to_string(&parsed)
                {
                    *s = encoded;
                    return true;
                }
                return false;
            }
            if let Some(text) = rewrite_complete(vault, s, restore) {
                *s = text;
                return true;
            }
            false
        }
        Value::Array(values) => {
            let mut changed = false;
            for item in values {
                changed |= rewrite_sse_value(vault, item, None, restore);
            }
            changed
        }
        Value::Object(map) => {
            let mut changed = false;
            for (key, value) in map {
                changed |= rewrite_sse_value(vault, value, Some(key), restore);
            }
            changed
        }
        _ => false,
    }
}

impl SseRestorer {
    pub fn new(vault: Arc<PrivacyVault>) -> Self {
        Self {
            vault,
            slots: HashMap::new(),
            last_sequence: None,
            renumbering: false,
        }
    }

    /// Processes a chunk of one or more SSE events and returns restored SSE bytes.
    pub fn process_chunk(&mut self, bytes: &Bytes) -> io::Result<Bytes> {
        let text = std::str::from_utf8(bytes).map_err(|_| io::Error::other("invalid_sse_utf8"))?;
        let mut output = None;
        let mut offset = 0;
        for raw in SseFrames::new(text) {
            let frame_start = offset;
            offset += raw.len();
            let data = parse_sse_event(raw);
            if self.slots.is_empty() && !self.renumbering {
                let needs_edit = match &data {
                    Some((_, data)) if !matches!(data.trim(), "" | "[DONE]") => {
                        let mut de = serde_json::Deserializer::from_str(data.trim());
                        de::DeserializeSeed::deserialize(
                            EventScan {
                                vault: &self.vault,
                                field: SseField::Other,
                            },
                            &mut de,
                        )
                        .and_then(|found| {
                            de.end()?;
                            Ok(found)
                        })
                        .map_err(|_| io::Error::other(INVALID_SSE_DATA))?
                    }
                    _ => false,
                };
                if !needs_edit {
                    if let Some(out) = &mut output {
                        String::push_str(out, raw);
                    }
                    continue;
                }
            }
            let out = output.get_or_insert_with(|| {
                let mut out = String::with_capacity(text.len());
                out.push_str(&text[..frame_start]);
                out
            });
            self.process_event(raw, data, out)?;
        }
        Ok(output.map_or_else(|| bytes.clone(), Bytes::from))
    }

    fn flush_all(&mut self) -> io::Result<Option<Bytes>> {
        let mut output = String::new();
        self.flush_matching(|_| true, &mut output)?;
        Ok((!output.is_empty()).then(|| Bytes::from(output)))
    }

    fn flush_slot(&mut self, key: SlotKey, output: &mut String) -> io::Result<()> {
        let Some(mut slot) = self.slots.remove(&key) else {
            return Ok(());
        };
        let text = slot
            .window
            .feed(&self.vault, "", true)
            .map_err(window_limit)?;
        if !text.is_empty() {
            let mut json_val = slot.template_json;
            set_slot_delta(&mut json_val, &key, text.into_owned());
            if let Some(seq) = json_val["sequence_number"].as_u64() {
                let seq = self
                    .last_sequence
                    .map_or(seq, |prev| prev.saturating_add(1).max(seq));
                self.last_sequence = Some(seq);
                json_val["sequence_number"] = json!(seq);
            }
            emit_sse_event(output, slot.template_event.as_deref(), &json_val);
        }
        Ok(())
    }

    fn flush_matching(
        &mut self,
        predicate: impl Fn(&SlotKey) -> bool,
        output: &mut String,
    ) -> io::Result<()> {
        if self.slots.is_empty() {
            return Ok(());
        }
        let mut keys: Vec<SlotKey> = self
            .slots
            .keys()
            .filter(|k| predicate(k))
            .cloned()
            .collect();
        keys.sort_unstable();
        for key in keys {
            self.flush_slot(key, output)?;
        }
        Ok(())
    }

    fn feed_slot<'a>(
        &mut self,
        key: SlotKey,
        incoming: &'a str,
        arguments: bool,
        event_name: Option<&str>,
        make_template: impl FnOnce() -> Value,
    ) -> io::Result<Cow<'a, str>> {
        if let Some(slot) = self.slots.get_mut(&key) {
            let emit = slot
                .window
                .feed(&self.vault, incoming, false)
                .map_err(window_limit)?;
            if !slot.window.is_pending() {
                self.slots.remove(&key);
            }
            return Ok(emit);
        }

        let mut window = DeltaWindow::new(arguments);
        let emit = window
            .feed(&self.vault, incoming, false)
            .map_err(window_limit)?;
        if window.is_pending() {
            if self.slots.len() == MAX_PENDING_SLOTS {
                return Err(window_limit(()));
            }
            self.slots.insert(
                key,
                PendingSlot {
                    window,
                    template_event: event_name.map(str::to_owned),
                    template_json: make_template(),
                },
            );
        }
        Ok(emit)
    }

    fn process_event(
        &mut self,
        raw_event: &str,
        data: Option<(Option<&str>, Cow<'_, str>)>,
        output: &mut String,
    ) -> io::Result<()> {
        let Some((event_name, data_str)) = data else {
            output.push_str(raw_event);
            return Ok(());
        };
        let trimmed_data = data_str.trim();
        if trimmed_data.is_empty() || trimmed_data == "[DONE]" {
            // Flush all pending slots before [DONE].
            if trimmed_data == "[DONE]" {
                self.flush_matching(|_| true, output)?;
            }
            output.push_str(raw_event);
            return Ok(());
        }
        let mut json_val = serde_json::from_str::<Value>(trimmed_data)
            .map_err(|_| io::Error::other(INVALID_SSE_DATA))?;

        // 1. Anthropic Messages SSE
        if let Some(ev_type) = json_val.get("type").and_then(Value::as_str) {
            match ev_type {
                "content_block_delta" => {
                    let index = json_val["index"].as_u64().unwrap_or(0);
                    let slot_info = match json_val["delta"]["type"].as_str().unwrap_or_default() {
                        "text_delta" => json_val["delta"]["text"]
                            .as_str()
                            .map(|s| (SlotKey::AnthropicText(index), s, false)),
                        "thinking_delta" => json_val["delta"]["thinking"]
                            .as_str()
                            .map(|s| (SlotKey::AnthropicThinking(index), s, false)),
                        "input_json_delta" => json_val["delta"]["partial_json"]
                            .as_str()
                            .map(|s| (SlotKey::AnthropicJson(index), s, true)),
                        _ => None,
                    };
                    if let Some((key, incoming, is_json)) = slot_info {
                        let emit =
                            self.feed_slot(key.clone(), incoming, is_json, event_name, || {
                                delta_template(&json_val, &key)
                            })?;
                        if emit.is_empty() && !incoming.is_empty() {
                            return Ok(());
                        }
                        if let Some(emit) = delta_replacement(emit, incoming.len()) {
                            set_slot_delta(&mut json_val, &key, emit);
                        }
                        self.renumber(&mut json_val);
                        emit_sse_event(output, event_name, &json_val);
                        return Ok(());
                    }
                }
                "content_block_stop" => {
                    let index = json_val["index"].as_u64().unwrap_or(0);
                    self.flush_matching(
                        |k| {
                            matches!(
                                k,
                                SlotKey::AnthropicText(i)
                                    | SlotKey::AnthropicThinking(i)
                                    | SlotKey::AnthropicJson(i)
                                    if *i == index
                            )
                        },
                        output,
                    )?;
                }
                "message_stop" | "message_delta" | "error" => {
                    self.flush_matching(
                        |k| {
                            matches!(
                                k,
                                SlotKey::AnthropicText(_)
                                    | SlotKey::AnthropicThinking(_)
                                    | SlotKey::AnthropicJson(_)
                            )
                        },
                        output,
                    )?;
                }
                // 2. OpenAI Responses SSE
                "response.output_text.delta" => {
                    let out_idx = json_val["output_index"].as_u64().unwrap_or(0);
                    let part_idx = json_val["content_index"].as_u64().unwrap_or(0);
                    if let Some(incoming) = json_val["delta"].as_str() {
                        let key = SlotKey::ResponsesText(out_idx, part_idx);
                        let emit =
                            self.feed_slot(key.clone(), incoming, false, event_name, || {
                                delta_template(&json_val, &key)
                            })?;
                        if emit.is_empty() && !incoming.is_empty() {
                            return Ok(());
                        }
                        if let Some(emit) = delta_replacement(emit, incoming.len()) {
                            set_slot_delta(&mut json_val, &key, emit);
                        }
                        self.renumber(&mut json_val);
                        emit_sse_event(output, event_name, &json_val);
                        return Ok(());
                    }
                }
                "response.function_call_arguments.delta" => {
                    let out_idx = json_val["output_index"].as_u64().unwrap_or(0);
                    if let Some(incoming) = json_val["delta"].as_str() {
                        let key = SlotKey::ResponsesFnArgs(out_idx);
                        let emit =
                            self.feed_slot(key.clone(), incoming, true, event_name, || {
                                delta_template(&json_val, &key)
                            })?;
                        if emit.is_empty() && !incoming.is_empty() {
                            return Ok(());
                        }
                        if let Some(emit) = delta_replacement(emit, incoming.len()) {
                            set_slot_delta(&mut json_val, &key, emit);
                        }
                        self.renumber(&mut json_val);
                        emit_sse_event(output, event_name, &json_val);
                        return Ok(());
                    }
                }
                "response.output_text.done"
                | "response.function_call_arguments.done"
                | "response.output_item.done"
                | "response.completed"
                | "response.incomplete"
                | "response.failed"
                | "response.cancelled" => {
                    let out_idx = json_val["output_index"].as_u64();
                    let part_idx = json_val["content_index"].as_u64();
                    self.flush_matching(
                        |k| match k {
                            SlotKey::ResponsesText(i, p) => {
                                out_idx.is_none_or(|t| t == *i) && part_idx.is_none_or(|t| t == *p)
                            }
                            SlotKey::ResponsesFnArgs(i) => {
                                out_idx.is_none_or(|t| t == *i) && part_idx.is_none()
                            }
                            _ => false,
                        },
                        output,
                    )?;
                }
                _ => {}
            }
        }

        // 3. OpenAI Chat Completions SSE
        if json_val.get("choices").and_then(Value::as_array).is_some() {
            let mut suppressed_all = true;
            let mut touched_delta = false;
            let num_choices = json_val["choices"].as_array().map_or(0, Vec::len);
            for ci in 0..num_choices {
                let choice_idx = json_val["choices"][ci]["index"]
                    .as_u64()
                    .unwrap_or(ci as u64);
                let has_finish = !json_val["choices"][ci]["finish_reason"].is_null();
                if has_finish {
                    suppressed_all = false;
                }
                if !json_val["choices"][ci]["delta"]["role"].is_null() {
                    suppressed_all = false;
                }
                if let Some(incoming) = json_val["choices"][ci]["delta"]["content"].as_str()
                    && !incoming.is_empty()
                {
                    touched_delta = true;
                    let key = SlotKey::OpenAiContent(choice_idx);
                    let emit = self.feed_slot(key.clone(), incoming, false, event_name, || {
                        let mut tmpl = delta_template(&json_val, &key);
                        tmpl["choices"] = json!([{
                            "index": choice_idx,
                            "delta": { "content": "" },
                            "finish_reason": Value::Null,
                        }]);
                        tmpl
                    })?;
                    if !emit.is_empty() {
                        suppressed_all = false;
                    }
                    if let Some(emit) = delta_replacement(emit, incoming.len()) {
                        json_val["choices"][ci]["delta"]["content"] = Value::String(emit);
                    }
                }
                let tc_len = json_val["choices"][ci]["delta"]["tool_calls"]
                    .as_array()
                    .map_or(0, Vec::len);
                for ti in 0..tc_len {
                    let has_id_or_name = json_val["choices"][ci]["delta"]["tool_calls"][ti]
                        .get("id")
                        .is_some_and(|v| !v.is_null())
                        || json_val["choices"][ci]["delta"]["tool_calls"][ti]["function"]
                            .get("name")
                            .is_some_and(|v| !v.is_null());
                    if has_id_or_name {
                        suppressed_all = false;
                    }
                    let tool_idx = json_val["choices"][ci]["delta"]["tool_calls"][ti]["index"]
                        .as_u64()
                        .unwrap_or(ti as u64);
                    if let Some(incoming) =
                        json_val["choices"][ci]["delta"]["tool_calls"][ti]["function"]["arguments"]
                            .as_str()
                        && !incoming.is_empty()
                    {
                        touched_delta = true;
                        let key = SlotKey::OpenAiToolArgs(choice_idx, tool_idx);
                        let emit =
                            self.feed_slot(key.clone(), incoming, true, event_name, || {
                                let mut tmpl = delta_template(&json_val, &key);
                                tmpl["choices"] = json!([{
                                    "index": choice_idx,
                                    "delta": {
                                        "tool_calls": [{
                                            "index": tool_idx,
                                            "function": { "arguments": "" }
                                        }]
                                    },
                                    "finish_reason": Value::Null,
                                }]);
                                tmpl
                            })?;
                        if !emit.is_empty() {
                            suppressed_all = false;
                        }
                        if let Some(emit) = delta_replacement(emit, incoming.len()) {
                            json_val["choices"][ci]["delta"]["tool_calls"][ti]["function"]["arguments"] =
                                Value::String(emit);
                        }
                    }
                }
                if has_finish {
                    // A final event can contain both a finish reason and a content delta.
                    // Append any buffered tail to that delta before emitting the finish.
                    let choice = &mut json_val["choices"][ci]["delta"];
                    if let Some(content) = choice.get_mut("content").filter(|v| v.is_string()) {
                        self.finish_chat_slot(SlotKey::OpenAiContent(choice_idx), content)?;
                    }
                    for ti in 0..tc_len {
                        let tool = &mut choice["tool_calls"][ti];
                        let tool_idx = tool["index"].as_u64().unwrap_or(ti as u64);
                        if let Some(args) = tool
                            .get_mut("function")
                            .and_then(|fun| fun.get_mut("arguments"))
                            .filter(|v| v.is_string())
                        {
                            self.finish_chat_slot(
                                SlotKey::OpenAiToolArgs(choice_idx, tool_idx),
                                args,
                            )?;
                        }
                    }
                    self.flush_matching(
                        |k| matches!(k, SlotKey::OpenAiContent(c) | SlotKey::OpenAiToolArgs(c, _) if *c == choice_idx),
                        output,
                    )?;
                }
            }
            if !json_val.get("usage").is_none_or(Value::is_null) {
                suppressed_all = false;
            }
            if touched_delta {
                if suppressed_all {
                    return Ok(());
                }
                emit_sse_event(output, event_name, &json_val);
                return Ok(());
            }
        }

        // 4. Gemini SSE (`candidates[].content.parts[].text`)
        if json_val
            .get("candidates")
            .and_then(Value::as_array)
            .is_some()
        {
            let mut touched_text = false;
            let mut suppressed_all = true;
            let c_len = json_val["candidates"].as_array().map_or(0, Vec::len);
            for ci in 0..c_len {
                let has_finish = !json_val["candidates"][ci]["finishReason"].is_null();
                if has_finish {
                    self.flush_matching(
                        |k| matches!(k, SlotKey::GeminiText(c, _) if *c == ci as u64),
                        output,
                    )?;
                    suppressed_all = false;
                }
                let p_len = json_val["candidates"][ci]["content"]["parts"]
                    .as_array()
                    .map_or(0, Vec::len);
                for pi in 0..p_len {
                    if let Some(incoming) =
                        json_val["candidates"][ci]["content"]["parts"][pi]["text"].as_str()
                        && !incoming.is_empty()
                    {
                        touched_text = true;
                        let key = SlotKey::GeminiText(ci as u64, pi as u64);
                        let emit =
                            self.feed_slot(key.clone(), incoming, false, event_name, || {
                                let mut tmpl = delta_template(&json_val, &key);
                                tmpl["candidates"] = json!([{
                                    "content": { "role": "model", "parts": [{ "text": "" }] }
                                }]);
                                tmpl
                            })?;
                        if !emit.is_empty() {
                            suppressed_all = false;
                        }
                        if let Some(emit) = delta_replacement(emit, incoming.len()) {
                            json_val["candidates"][ci]["content"]["parts"][pi]["text"] =
                                Value::String(emit);
                        }
                    } else if json_val["candidates"][ci]["content"]["parts"][pi]
                        .get("functionCall")
                        .is_some()
                    {
                        rewrite_sse_value(
                            &self.vault,
                            &mut json_val["candidates"][ci]["content"]["parts"][pi],
                            None,
                            true,
                        );
                        suppressed_all = false;
                    }
                }
            }
            if !json_val.get("usageMetadata").is_none_or(Value::is_null) {
                suppressed_all = false;
            }
            if touched_text {
                if suppressed_all {
                    return Ok(());
                }
                emit_sse_event(output, event_name, &json_val);
                return Ok(());
            }
        }

        let changed = rewrite_sse_value(&self.vault, &mut json_val, None, true);
        let renumbered = self.renumber(&mut json_val);
        if changed || renumbered {
            emit_sse_event(output, event_name, &json_val);
        } else {
            output.push_str(raw_event);
        }
        Ok(())
    }

    fn finish_chat_slot(&mut self, key: SlotKey, value: &mut Value) -> io::Result<()> {
        if let Some(mut slot) = self.slots.remove(&key) {
            let tail = slot
                .window
                .feed(&self.vault, "", true)
                .map_err(window_limit)?;
            if !tail.is_empty()
                && let Value::String(text) = value
            {
                text.push_str(&tail);
            }
        }
        Ok(())
    }

    fn renumber(&mut self, json: &mut Value) -> bool {
        let Some(current) = json["sequence_number"].as_u64() else {
            return false;
        };
        let sequence = self
            .last_sequence
            .map_or(current, |last| current.max(last.saturating_add(1)));
        self.last_sequence = Some(sequence);
        self.renumbering = sequence > current;
        if sequence > current {
            json["sequence_number"] = json!(sequence);
        }
        sequence > current
    }
}

// A delta window only borrows an unchanged prefix of the incoming text.
fn delta_replacement(emit: Cow<'_, str>, incoming_len: usize) -> Option<String> {
    match emit {
        Cow::Borrowed(text) if text.len() == incoming_len => None,
        emit => Some(emit.into_owned()),
    }
}

fn window_limit(_: ()) -> io::Error {
    io::Error::other("privacy_sse_window_limit")
}

fn delta_template(source: &Value, key: &SlotKey) -> Value {
    let fields: &[&str] = match key {
        SlotKey::OpenAiContent(_) | SlotKey::OpenAiToolArgs(_, _) => {
            &["id", "object", "created", "model"]
        }
        SlotKey::AnthropicText(_) | SlotKey::AnthropicThinking(_) | SlotKey::AnthropicJson(_) => {
            &["type", "index"]
        }
        SlotKey::ResponsesText(..) | SlotKey::ResponsesFnArgs(_) => &[
            "type",
            "output_index",
            "content_index",
            "item_id",
            "sequence_number",
        ],
        SlotKey::GeminiText(..) => &[],
    };
    let mut template = Value::Object(serde_json::Map::new());
    for name in fields {
        if let Some(value) = source.get(name) {
            template[*name] = value.clone();
        }
    }
    if matches!(
        key,
        SlotKey::AnthropicText(_) | SlotKey::AnthropicThinking(_) | SlotKey::AnthropicJson(_)
    ) {
        template["delta"] = json!({"type": source["delta"]["type"]});
    }
    template
}

fn set_slot_delta(val: &mut Value, key: &SlotKey, text: String) {
    match key {
        SlotKey::AnthropicText(_) => val["delta"]["text"] = Value::String(text),
        SlotKey::AnthropicThinking(_) => val["delta"]["thinking"] = Value::String(text),
        SlotKey::AnthropicJson(_) => val["delta"]["partial_json"] = Value::String(text),
        SlotKey::OpenAiContent(_) => val["choices"][0]["delta"]["content"] = Value::String(text),
        SlotKey::OpenAiToolArgs(_, _) => {
            val["choices"][0]["delta"]["tool_calls"][0]["function"]["arguments"] =
                Value::String(text);
        }
        SlotKey::ResponsesText(_, _) | SlotKey::ResponsesFnArgs(_) => {
            val["delta"] = Value::String(text)
        }
        SlotKey::GeminiText(_, _) => {
            val["candidates"][0]["content"]["parts"][0]["text"] = Value::String(text);
        }
    }
}

struct SseFrames<'a> {
    remaining: &'a str,
}

impl<'a> SseFrames<'a> {
    fn new(remaining: &'a str) -> Self {
        Self { remaining }
    }
}

impl<'a> Iterator for SseFrames<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        if self.remaining.is_empty() {
            return None;
        }
        let bytes = self.remaining.as_bytes();
        let mut line_empty = true;
        let mut pos = 0;
        while pos < bytes.len() {
            match bytes[pos] {
                b'\r' | b'\n' => {
                    let crlf = bytes[pos] == b'\r' && bytes.get(pos + 1) == Some(&b'\n');
                    pos += if crlf { 2 } else { 1 };
                    if line_empty {
                        break;
                    }
                    line_empty = true;
                }
                _ => {
                    line_empty = false;
                    pos += 1;
                }
            }
        }
        let (frame, remaining) = self.remaining.split_at(pos);
        self.remaining = remaining;
        Some(frame)
    }
}

pub(crate) fn parse_sse_event(raw: &str) -> Option<(Option<&str>, Cow<'_, str>)> {
    let mut event_name = None;
    let mut data: Option<Cow<'_, str>> = None;
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    for line in raw.split(['\r', '\n']) {
        if let Some(ev) = line.strip_prefix("event:") {
            event_name = Some(ev.trim());
        } else if let Some(d) = line.strip_prefix("data:") {
            let trimmed = d.strip_prefix(' ').unwrap_or(d);
            match &mut data {
                None => data = Some(Cow::Borrowed(trimmed)),
                Some(existing) => {
                    let buf = existing.to_mut();
                    buf.push('\n');
                    buf.push_str(trimmed);
                }
            }
        }
    }
    data.map(|d| (event_name, d))
}

fn emit_sse_event(out: &mut String, event_name: Option<&str>, data: &Value) {
    if let Some(ev) = event_name {
        out.push_str("event: ");
        out.push_str(ev);
        out.push('\n');
    }
    out.push_str("data: ");
    if let Ok(encoded) = serde_json::to_string(data) {
        out.push_str(&encoded);
    }
    out.push_str("\n\n");
}

/// Protects raw upstream secrets and restores placeholders originally sent by the gateway.
pub fn protect_sse_stream(
    mut stream: Pin<Box<dyn Stream<Item = io::Result<Chunk>> + Send>>,
    vault: Arc<PrivacyVault>,
) -> impl Stream<Item = io::Result<Chunk>> + Send + 'static {
    async_stream::try_stream! {
        let mut restorer = SseRestorer::new(Arc::clone(&vault));
        while let Some(item) = stream.next().await {
            match item {
                Ok(mut chunk) => {
                    chunk.bytes = match restorer.process_chunk(&chunk.bytes) {
                        Ok(bytes) => bytes,
                        Err(err) if err.get_ref().is_some_and(|inner| inner.to_string() == INVALID_SSE_DATA) => {
                            if let Some(flushed) = restorer.flush_all()? {
                                yield Chunk::from(flushed);
                            }
                            Err(err)?
                        }
                        Err(err) => Err(err)?,
                    };
                    if let Some(resp) = &mut chunk.completed_response {
                        // This sidecar can be persisted for Responses session chaining.
                        rewrite_sse_value(&vault, resp, None, false);
                    }
                    if !chunk.bytes.is_empty() || chunk.completed_response.is_some() || !chunk.tokens.is_empty() {
                        yield chunk;
                    }
                }
                Err(err) => {
                    if let Some(flushed) = restorer.flush_all()? {
                        yield Chunk::from(flushed);
                    }
                    Err(err)?;
                }
            }
        }
        if let Some(flushed) = restorer.flush_all()? {
            yield Chunk::from(flushed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn placeholder_runs_preserve_nested_braces_and_utf8() {
        let vault = PrivacyVault::with_literals(vec!["private".into(), "EMAIL".into()]);
        let (ph, _) = vault.redact_text("a@example.org");
        for n in [4096, 16384, 65536] {
            let run = "{".repeat(n);
            assert_eq!(vault.restore_text(&run, false), (run.clone(), false));
            assert_eq!(vault.redact_text(&run), (run.clone(), 0));
            assert_eq!(vault.redact_display(&run), run);
            for prefix in ["", "{", "{{nested{", "{{placeholder}}🙂"] {
                let input = format!("猫{run}{prefix}{ph}{run}🙂");
                assert_eq!(vault.redact_text(&input), (input.clone(), 0));
                assert_eq!(vault.redact_display(&input), input);
                assert_eq!(
                    vault.restore_text(&input, false),
                    (input.replace(&ph, "a@example.org"), true)
                );
            }
        }
        assert_eq!(
            placeholders(&format!("{{{{{}🙂}}}}", "x".repeat(29)), 0).count(),
            0
        );
    }

    #[test]
    fn dense_ranges_keep_detector_priority_after_unclosed_pem() {
        let vault = PrivacyVault::new();
        let (ph, _) = vault.redact_text("known@example.org");
        let broken = "-----BEGIN PRIVATE KEY-----\n".repeat(512);
        let valid =
            "-----BEGIN RSA PRIVATE KEY-----\ninside@example.org\n-----END RSA PRIVATE KEY-----";
        let row = format!(
            "{ph} https://user:pass@host/keep@example.org x@example.org sk-test-1234567890abcdef123456 4111-1111-1111-1111\n"
        );
        let input = format!("{broken}{valid}\n{}", row.repeat(256));
        let (masked, count) = vault.redact_text(&input);
        assert_eq!(count, 1 + 4 * 256);
        assert_eq!(masked.matches("{{PRIVATE_KEY_").count(), 1);
        assert_eq!(masked.matches("keep@example.org").count(), 256);
        assert_eq!(masked.matches(&ph).count(), 256);
        assert_eq!(
            vault.restore_text(&masked, false).0,
            input.replace(&ph, "known@example.org")
        );
    }

    #[test]
    fn unmatched_brace_scans_scale_linearly() {
        use std::{hint::black_box, time::Instant};
        let vault = PrivacyVault::new();
        vault.redact_text("test@example.org");
        for scan in [
            PrivacyVault::redact_display as fn(&PrivacyVault, &str) -> String,
            |v, s| v.restore_text(s, false).0,
        ] {
            let best = |n| {
                let input = "{".repeat(n);
                (0..5)
                    .map(|_| {
                        let start = Instant::now();
                        black_box(scan(&vault, black_box(&input)));
                        start.elapsed()
                    })
                    .min()
                    .unwrap()
            };
            // 16x input costs ~256x with repeated suffix searches. Take the
            // fastest sample to discount preemption and allow 4x headroom.
            let small = best(4096);
            let large = best(65536);
            assert!(large < small * 64, "{small:?} -> {large:?}");
        }
    }

    #[tokio::test]
    async fn sse_every_wire_byte_split_matches_whole_stream() {
        let vault = Arc::new(PrivacyVault::new());
        let (ph, _) = vault.redact_text("test@example.org");
        let mut wire = String::new();
        for part in ["猫{{{", &ph[..6], &ph[6..], "🙂!"] {
            let data = json!({"choices":[{"index":0,"delta":{"content":part}}]});
            wire.push_str(&format!("data: {data}\r\n\r\n"));
        }
        wire.push_str("data: [DONE]\r\n\r\n");
        let wire = Bytes::from(wire);
        let restore = |parts: Vec<Bytes>| {
            let vault = vault.clone();
            async move {
                let events = crate::sse::validated(
                    futures_util::stream::iter(parts.into_iter().map(Ok)),
                    crate::sse::Mode::Default,
                    |_| {},
                );
                let stream = protect_sse_stream(Box::pin(events), vault);
                futures_util::pin_mut!(stream);
                let mut out = Vec::new();
                while let Some(chunk) = stream.next().await {
                    out.extend_from_slice(&chunk.unwrap().bytes);
                }
                String::from_utf8(out).unwrap()
            }
        };
        let whole = restore(vec![wire.clone()]).await;
        let content: String = SseFrames::new(&whole)
            .filter_map(|frame| {
                let (_, data) = parse_sse_event(frame)?;
                let v: Value = serde_json::from_str(&data).ok()?;
                Some(v["choices"][0]["delta"]["content"].as_str()?.to_owned())
            })
            .collect();
        assert_eq!(content, "猫{{{test@example.org🙂!");
        for i in 1..wire.len() {
            assert_eq!(
                restore(vec![wire.slice(..i), wire.slice(i..)]).await,
                whole,
                "split {i}"
            );
        }
        assert_eq!(
            restore((0..wire.len()).map(|i| wire.slice(i..i + 1)).collect()).await,
            whole
        );
    }

    #[test]
    fn restore_text_without_braces_does_not_touch_vault() {
        let vault = PrivacyVault::with_literals(vec!["private\"value".into()]);
        assert_eq!(
            vault.restore_text("无占位符🙂", false),
            ("无占位符🙂".into(), false)
        );
        let (placeholder, count) = vault.redact_text("private\"value");
        assert_eq!(count, 1);
        for escape in [false, true] {
            for input in [
                "",
                "plain UTF-8 猫🙂",
                "closing }}",
                "stray {",
                "{{unknown}}",
            ] {
                assert_eq!(vault.restore_text(input, escape), (input.into(), false));
            }
        }
        assert_eq!(vault.stats_json(true)["restored_count"], 0);
        let input = format!("before 猫 {{ stray }} {placeholder} after");
        assert_eq!(
            vault.restore_text(&input, false),
            (input.replace(&placeholder, "private\"value"), true)
        );
        assert_eq!(
            vault.restore_text(&input, true),
            (input.replace(&placeholder, "private\\\"value"), true)
        );
        assert_eq!(vault.stats_json(true)["restored_count"], 2);
    }

    #[test]
    #[ignore = "manual release-mode microbenchmark"]
    fn restore_text_microbenchmark() {
        use std::{hint::black_box, time::Instant};
        let vault = PrivacyVault::with_literals(vec!["run24-private".into()]);
        let (placeholder, count) = vault.redact_text("run24-private");
        assert_eq!(count, 1);
        for (name, input) in [
            ("plain-96", "a".repeat(96)),
            ("plain-4096", "a".repeat(4096)),
            (
                "literal-braces",
                format!("{} {{ literal }}", "a".repeat(96)),
            ),
            ("placeholder", format!("{} {placeholder}", "a".repeat(96))),
        ] {
            let mut samples: Vec<f64> = Vec::new();
            let iterations = 150_000;
            for _ in 0..9 {
                let start = Instant::now();
                for _ in 0..iterations {
                    black_box(vault.restore_text(black_box(&input), black_box(false)));
                }
                samples.push(start.elapsed().as_nanos() as f64 / f64::from(iterations));
            }
            samples.sort_by(f64::total_cmp);
            println!("{name}: {:.2} ns/op (median of 9)", samples[4]);
        }
    }

    #[test]
    fn userinfo_markers_protect_only_their_own_bytes() {
        for (userinfo, count) in [
            ("demo:sample{{{EMAIL_12345678}}}", 2),
            ("{{EMAIL_12345678}}", 0),
            ("demo:{{EMAIL_12345678}}", 1),
            ("{{EMAIL_12345678}}:sample{{TOKEN_abcd1234}}尾", 2),
        ] {
            let vault = PrivacyVault::new();
            let url = format!("https://{userinfo}@db/");
            let display = vault.redact_display(&url);
            assert!(!vault.has_entries());
            let mut request = json!({"messages":[{"role":"user","content":url}]});
            assert_eq!(vault.redact_request_value(&mut request), count);
            let masked = request["messages"][0]["content"].as_str().unwrap();
            assert_eq!(masked, display);
            assert!(masked.contains("{{EMAIL_12345678}}"));
            assert!(
                !masked.contains("demo") && !masked.contains("sample") && !masked.contains('尾')
            );
            assert_eq!(vault.redact_display(masked), masked);
            assert_eq!(vault.restore_text(masked, false), (url, count > 0));
        }
    }

    #[test]
    fn url_credentials_are_confined_to_authority() {
        let vault = PrivacyVault::new();
        for url in [
            "https://example.com/pkg@1.2.3/index.js",
            "https://cdn.jsdelivr.net/npm/@scope/pkg@1.2.3/dist/index.mjs",
            "https://example.com/path/user@domain",
            "https://example.com/?tag=v1@beta",
            "https://example.com/#user@section",
            "https://example.com?tag=user@example.test",
            "https://example.com#user@example.test",
        ] {
            let region = urls_in(url).next().unwrap();
            assert!(region.userinfo_end.is_none(), "{url}");
            assert_eq!(vault.redact_text(url), (url.to_owned(), 0));
        }

        for (scheme, authority, suffix) in [
            ("HTTP://", "user:secret@localhost", "/a@b.test"),
            ("HTTPS://", "Admin:P@ss@host:8443", "/pkg@1.2.3"),
            (
                "POSTGRES://",
                ":secret@[::1]:5432",
                "?tag=user@example.test",
            ),
            ("postgres://", ":secret@[::1]:5432", "#user@example.test"),
            ("https://", "user:secret@host", "\u{2003} trailing"),
        ] {
            let url = format!("{scheme}{authority}{suffix}");
            let region = urls_in(&url).next().unwrap();
            assert_eq!(&url[region.authority.clone()], authority);
            let at = region.userinfo_end.unwrap();
            let (redacted, count) = vault.redact_text(&url);
            assert_eq!(count, 1, "{url}");
            assert!(
                redacted.starts_with(&format!("{scheme}{{{{TOKEN_")),
                "{redacted}"
            );
            assert!(redacted.ends_with(&url[at..]), "{redacted}");
            assert_eq!(vault.restore_text(&redacted, false).0, url);
        }
    }

    #[test]
    fn redacts_oauth_refresh_tokens_in_text() {
        let vault = PrivacyVault::new();
        let input = "refresh_token=rt_CANARY_OAUTH_REFRESH_TOKEN_a1b2-c3";
        let (redacted, count) = vault.redact_text(input);
        assert_eq!(count, 1);
        assert!(redacted.starts_with("refresh_token={{TOKEN_"));
        assert_eq!(vault.restore_text(&redacted, false).0, input);
    }

    #[test]
    fn redacts_and_restores_all_secret_types_with_stable_placeholders() {
        let vault = PrivacyVault::new();
        let pem =
            "-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIBAAKCAQEAtest\n-----END RSA PRIVATE KEY-----";
        let key = "sk-ant-api03-1234567890abcdef1234567890abcdef";
        let jwt = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U";
        let email = "alice.smith@example.com";
        // Valid Luhn Visa test card number
        let card = "4111-1111-1111-1111";
        // Valid GB 11643-1999 test ID (11010519491231002X)
        let cn_id = "11010519491231002X";
        // Valid US SSN format
        let ssn = "123-45-6789";

        let input =
            format!("Key={key} Email={email} Card={card} CN={cn_id} SSN={ssn} JWT={jwt} PEM={pem}");
        let (redacted1, count1) = vault.redact_text(&input);
        assert_eq!(count1, 7, "redacted1={redacted1}");
        for secret in [key, email, card, cn_id, ssn, jwt, pem] {
            assert!(!redacted1.contains(secret), "leaked {secret}");
        }
        assert!(redacted1.contains("{{API_KEY_"));
        assert!(redacted1.contains("{{EMAIL_"));
        assert!(redacted1.contains("{{CARD_"));
        assert!(redacted1.contains("{{ID_NUMBER_"));
        assert!(redacted1.contains("{{TOKEN_"));
        assert!(redacted1.contains("{{PRIVATE_KEY_"));

        // Stable placeholders on second call (prompt cache friendly).
        let (redacted2, count2) = vault.redact_text(&input);
        assert_eq!(count2, 7);
        assert_eq!(redacted1, redacted2);

        // Full round-trip restoration.
        let (restored, changed) = vault.restore_text(&redacted1, false);
        assert!(changed);
        assert_eq!(restored, input);
    }

    #[test]
    fn skips_invalid_luhn_and_invalid_cn_id_checksums() {
        let vault = PrivacyVault::new();
        // Invalid Luhn (last digit changed 1 -> 2) and invalid CN ID check digit (X -> 0)
        let input = "not-a-card 4111-1111-1111-1112 and bad-id 110105194912310020 and pkg@1.2.3";
        let (redacted, count) = vault.redact_text(input);
        assert_eq!(count, 0, "unexpected redaction: {redacted}");
        assert_eq!(redacted, input);
    }

    #[test]
    fn sse_restorer_handles_split_placeholders_in_text_and_tool_args() {
        let vault = Arc::new(PrivacyVault::new());
        let (redacted_key, _) = vault.redact_text("sk-test-1234567890abcdef123456");
        let (redacted_pem, _) = vault
            .redact_text("-----BEGIN PRIVATE KEY-----\nLINE1\nLINE2\n-----END PRIVATE KEY-----");
        // Split placeholder into 3 fragments across Anthropic text_delta events
        let p1 = &redacted_key[..4];
        let p2 = &redacted_key[4..12];
        let p3 = &redacted_key[12..];

        let mut restorer = SseRestorer::new(Arc::clone(&vault));
        let mut combined = String::new();
        for frag in [format!("Key: {p1}"), p2.to_owned(), format!("{p3}!")] {
            let ev = format!(
                "event: content_block_delta\ndata: {}\n\n",
                json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":frag}})
            );
            let out = restorer.process_chunk(&Bytes::from(ev)).unwrap();
            combined.push_str(std::str::from_utf8(&out).unwrap());
        }
        let stop =
            "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n";
        let out = restorer.process_chunk(&Bytes::from(stop)).unwrap();
        combined.push_str(std::str::from_utf8(&out).unwrap());

        let mut text = String::new();
        for ev in SseFrames::new(&combined) {
            if let Some((_, data)) = parse_sse_event(ev)
                && let Ok(v) = serde_json::from_str::<Value>(&data)
                && let Some(t) = v["delta"]["text"].as_str()
            {
                text.push_str(t);
            }
        }
        assert_eq!(text, "Key: sk-test-1234567890abcdef123456!");

        // Split PEM placeholder inside OpenAI tool_calls arguments stream and verify valid JSON!
        let mid = redacted_pem.len() / 2;
        let mut args_json = String::new();
        for frag in [
            format!("{{\"pem\":\"{}", &redacted_pem[..mid]),
            format!("{}\"}}", &redacted_pem[mid..]),
        ] {
            let ev = format!(
                "data: {}\n\n",
                json!({"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"function":{"arguments":frag}}]},"finish_reason":null}]})
            );
            let out = restorer.process_chunk(&Bytes::from(ev)).unwrap();
            for part in SseFrames::new(std::str::from_utf8(&out).unwrap()) {
                if let Some((_, data)) = parse_sse_event(part)
                    && let Ok(v) = serde_json::from_str::<Value>(&data)
                    && let Some(a) =
                        v["choices"][0]["delta"]["tool_calls"][0]["function"]["arguments"].as_str()
                {
                    args_json.push_str(a);
                }
            }
        }
        let parsed: Value =
            serde_json::from_str(&args_json).expect("restored tool args must be valid JSON");
        assert_eq!(
            parsed["pem"].as_str().unwrap(),
            "-----BEGIN PRIVATE KEY-----\nLINE1\nLINE2\n-----END PRIVATE KEY-----"
        );
    }

    /// Synthetic key-shaped payload: 64-character base64 lines, no real key.
    fn fake_pem_payload(lines: usize, sep: &str) -> String {
        let line = "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQCrun26Fixture/";
        assert_eq!(line.len(), 64);
        vec![line; lines].join(sep)
    }

    #[test]
    fn truncated_private_key_payloads_are_redacted_without_footer() {
        let vault = PrivacyVault::new();
        for label in [
            "RSA PRIVATE KEY",
            "OPENSSH PRIVATE KEY",
            "PRIVATE KEY",
            "EC PRIVATE KEY",
            "ENCRYPTED PRIVATE KEY",
        ] {
            for sep in ["\n", "\r\n", "\\n", "\\r\\n", "\\\\n"] {
                let payload = fake_pem_payload(3, sep);
                let key = format!("-----BEGIN {label}-----{sep}{payload}");
                let input = format!("please debug:\n{key}{sep}thanks, ops@example.org");
                let (masked, count) = vault.redact_text(&input);
                assert_eq!(count, 2, "{label} {sep:?}: {masked}");
                assert!(
                    !masked.contains("run26Fixture"),
                    "{label} {sep:?}: {masked}"
                );
                assert!(
                    masked.starts_with("please debug:\n{{PRIVATE_KEY_"),
                    "{masked}"
                );
                // Only the key is hidden. The rest of the message is still scanned.
                assert!(
                    masked.contains(&format!("}}}}{sep}thanks, {{{{EMAIL_")),
                    "{masked}"
                );
                assert_eq!(vault.restore_text(&masked, false), (input, true));
            }
        }

        // A key truncated mid-line and a legacy encrypted key with RFC 1421 headers.
        let cut = format!(
            "-----BEGIN RSA PRIVATE KEY-----\n{}",
            &fake_pem_payload(2, "\n")[..100]
        );
        let legacy = format!(
            "-----BEGIN RSA PRIVATE KEY-----\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,0123456789ABCDEF\n\n{}",
            fake_pem_payload(2, "\n")
        );
        let before_prose = format!(
            "-----BEGIN PRIVATE KEY-----\n{}\nMIIE0w\nhello\nworld",
            fake_pem_payload(2, "\n")
        );
        let (masked, _) = vault.redact_text(&before_prose);
        assert!(masked.ends_with("}}\nhello\nworld"), "{masked}");
        for input in [cut, legacy.replace(": ", ":"), legacy] {
            let (masked, count) = vault.redact_text(&input);
            assert_eq!(count, 1, "{masked}");
            assert!(
                masked.starts_with("{{PRIVATE_KEY_") && masked.ends_with("}}"),
                "{masked}"
            );
            assert_eq!(vault.restore_text(&masked, false).0, input);
        }

        // Request bodies hide keys inside message text and unparsable tool arguments.
        let key = format!("-----BEGIN PRIVATE KEY-----\n{}", fake_pem_payload(2, "\n"));
        let escaped = key.replace('\n', "\\n");
        let body = json!({"messages":[{"role":"user","content":key}],
            "tools":[{"function":{"arguments":format!("{{\"pem\":\"{escaped}")}}]});
        let (masked, count) = vault.redact_request_json(&Bytes::from(body.to_string()));
        assert_eq!(count, 2);
        assert!(!String::from_utf8_lossy(&masked).contains("run26Fixture"));
    }

    #[test]
    fn truncated_key_after_a_bare_header_is_still_redacted() {
        let vault = PrivacyVault::new();
        let input = format!(
            "-----BEGIN PRIVATE KEY----- is only the header, keep this\n-----BEGIN OPENSSH PRIVATE KEY-----\n{}",
            fake_pem_payload(3, "\n")
        );
        let (masked, count) = vault.redact_text(&input);
        assert_eq!(count, 1, "{masked}");
        assert!(
            masked.starts_with(
                "-----BEGIN PRIVATE KEY----- is only the header, keep this\n{{PRIVATE_KEY_"
            ),
            "{masked}"
        );
    }

    /// Feeds fragments through one streamed text slot and returns what
    /// the client receives.
    fn stream_text(vault: &Arc<PrivacyVault>, parts: &[&str]) -> String {
        let mut restorer = SseRestorer::new(Arc::clone(vault));
        let mut wire = String::new();
        for part in parts {
            let ev = format!(
                "event: content_block_delta\ndata: {}\n\n",
                json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":part}})
            );
            let out = restorer.process_chunk(&Bytes::from(ev)).unwrap();
            wire.push_str(std::str::from_utf8(&out).unwrap());
        }
        let stop =
            "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n";
        let out = restorer.process_chunk(&Bytes::from(stop)).unwrap();
        wire.push_str(std::str::from_utf8(&out).unwrap());
        let mut joined = String::new();
        for ev in SseFrames::new(&wire) {
            if let Some((_, data)) = parse_sse_event(ev)
                && let Ok(v) = serde_json::from_str::<Value>(&data)
                && let Some(t) = v["delta"]["text"].as_str()
            {
                joined.push_str(t);
            }
        }
        joined
    }

    /// Request redaction and response-stream redaction must make the same call.
    fn assert_request_and_stream_agree(input: &str, expect_key: bool) {
        let vault = Arc::new(PrivacyVault::new());
        let (masked, _) = vault.redact_text(input);
        assert_eq!(
            masked.contains("{{PRIVATE_KEY_"),
            expect_key,
            "request: {input:?} -> {masked:?}"
        );
        let mut expected = String::new();
        let mut rest = masked.as_str();
        while let Some((before, marker)) = rest.split_once("{{PRIVATE_KEY_") {
            expected.push_str(before);
            expected.push_str("{{PRIVATE_KEY_REDACTED}}");
            rest = marker.split_once("}}").unwrap().1;
        }
        expected.push_str(rest);
        let boundaries: Vec<usize> = (1..input.len())
            .filter(|&i| input.is_char_boundary(i))
            .step_by(7)
            .collect();
        assert_eq!(stream_text(&vault, &[input]), expected, "whole {input:?}");
        for cut in boundaries {
            assert_eq!(
                stream_text(&vault, &[&input[..cut], &input[cut..]]),
                expected,
                "{input:?} split at {cut}"
            );
        }
    }

    #[test]
    fn pem_depth_metadata_paths() {
        let vault = PrivacyVault::new();
        for sep in ["\n", "\r\n", "\\n", "\\r\\n", "\\\\n", "\\\\r\\\\n", "\r"] {
            for path in [r"C:\dummy", r"C:\a\b\n_dir", r"C:\report", r"C:\dummy\"] {
                let prefix =
                    format!("-----BEGIN PGP PRIVATE KEY BLOCK-----{sep}Comment: {path}{sep}{sep}");
                let input = format!("{prefix}{}{sep}Thanks", fake_pem_payload(2, sep));
                let (masked, count) = vault.redact_text(&input);
                assert_eq!(count, 1, "{sep:?} {path:?}");
                assert!(
                    !masked.contains("run26Fixture")
                        && masked.ends_with(&format!("}}}}{sep}Thanks"))
                );
                assert_request_and_stream_agree(&input, true);
                let discussion = format!("{prefix}How do I import this?");
                assert_eq!(vault.redact_text(&discussion), (discussion.clone(), 0));
                assert_request_and_stream_agree(&discussion, false);
            }
        }
    }

    #[test]
    fn pem_depth_nested_blocks() {
        let vault = PrivacyVault::new();
        for (label, headers) in [
            ("EC PRIVATE KEY", ""),
            ("PGP PRIVATE KEY BLOCK", "\n"),
            (
                "PGP PRIVATE KEY BLOCK",
                "Comment: C:\\a\\b\\n_dir\nComment: C:\\report\nComment: C:\\dummy\\\n\n",
            ),
        ] {
            for sep in ["\r", "\n", "\r\n"] {
                let open = format!(
                    "-----BEGIN {label}-----\n{headers}{}",
                    fake_pem_payload(2, "\n")
                )
                .replace('\n', sep);
                assert_request_and_stream_agree(&open, true);
                let (masked, count) = vault.redact_text(&open);
                assert_eq!(count, 1);
                assert!(!masked.contains("run26Fixture"));
                assert_eq!(vault.restore_text(&masked, false).0, open);
                let footer = format!("-----END {label}-----");
                let closed = format!("{open}{sep}{footer}");
                for second in ["plain", &closed, &footer] {
                    let mut input = json!({"first":open,"role":"user","second":second}).to_string();
                    for depth in 1..=4 {
                        let (masked, count) = vault.redact_text(&input);
                        assert_eq!(
                            count,
                            if second == closed { 2 } else { 1 },
                            "{label} {sep:?} {depth}"
                        );
                        assert!(!masked.contains("run26Fixture"));
                        let mut decoded = masked.clone();
                        for _ in 1..depth {
                            decoded = serde_json::from_str(&decoded).unwrap();
                        }
                        let fields: Value = serde_json::from_str(&decoded).unwrap();
                        assert_eq!(fields["role"], "user");
                        assert!(
                            fields["first"]
                                .as_str()
                                .unwrap()
                                .starts_with("{{PRIVATE_KEY_")
                        );
                        if second == closed {
                            assert!(
                                fields["second"]
                                    .as_str()
                                    .unwrap()
                                    .starts_with("{{PRIVATE_KEY_")
                            );
                        } else {
                            assert_eq!(fields["second"], second);
                        }
                        assert_eq!(vault.restore_text(&masked, false).0, input);
                        assert_request_and_stream_agree(&input, true);
                        input = serde_json::to_string(&input).unwrap();
                    }
                }
            }
        }
    }

    #[test]
    fn pem_boundary_nested_json() {
        let vault = PrivacyVault::new();
        let key = format!("-----BEGIN PRIVATE KEY-----\n{}", fake_pem_payload(2, "\n"));
        let inner = json!({"key":key,"role":"user"}).to_string();
        let outer = serde_json::to_string(&inner).unwrap();
        let (masked, count) = vault.redact_text(&outer);
        assert_eq!(count, 1);
        let decoded: String = serde_json::from_str(&masked).unwrap();
        let fields: Value = serde_json::from_str(&decoded).unwrap();
        assert_eq!(fields["role"], "user");
        assert!(
            fields["key"]
                .as_str()
                .unwrap()
                .starts_with("{{PRIVATE_KEY_")
        );
        assert!(!masked.contains("run26Fixture"));
        assert_request_and_stream_agree(&outer, true);
        assert_eq!(vault.restore_text(&masked, false).0, outer);
        for slashes in 1..=3 {
            let suffix = format!("{}\" more", "\\".repeat(slashes));
            let input = format!("{key}{suffix}");
            let (masked, count) = vault.redact_text(&input);
            assert_eq!(count, 1);
            assert!(masked.ends_with(&format!("}}}}{suffix}")));
        }
    }

    #[test]
    fn pem_boundary_distinct_blocks_and_stray_footers() {
        let vault = PrivacyVault::new();
        let open = format!("-----BEGIN PRIVATE KEY-----\n{}", fake_pem_payload(2, "\n"));
        let footer = "-----END PRIVATE KEY-----";
        let closed = format!("{open}\n{footer}");
        for second in [&closed[..], footer] {
            let fields = json!({"first":open,"role":"user","second":second}).to_string();
            for input in [fields.clone(), serde_json::to_string(&fields).unwrap()] {
                let (masked, count) = vault.redact_text(&input);
                assert_eq!(count, if second == footer { 1 } else { 2 });
                let decoded =
                    serde_json::from_str::<String>(&masked).unwrap_or_else(|_| masked.clone());
                let result: Value = serde_json::from_str(&decoded).unwrap();
                assert_eq!(result["role"], "user");
                assert!(
                    result["first"]
                        .as_str()
                        .unwrap()
                        .starts_with("{{PRIVATE_KEY_")
                );
                if second == footer {
                    assert_eq!(result["second"], footer);
                } else {
                    assert!(
                        result["second"]
                            .as_str()
                            .unwrap()
                            .starts_with("{{PRIVATE_KEY_")
                    );
                }
                assert!(!masked.contains("run26Fixture"));
                assert_request_and_stream_agree(&input, true);
                assert_eq!(vault.restore_text(&masked, false).0, input);
            }
        }
        let input = format!("{open}\nThanks\n{closed}");
        let (masked, count) = vault.redact_text(&input);
        assert_eq!(count, 2);
        assert!(masked.contains("}}\nThanks\n{{PRIVATE_KEY_"));
        assert_request_and_stream_agree(&input, true);
    }

    #[test]
    fn pgp_private_key_blocks_are_redacted_closed_and_unclosed() {
        let vault = PrivacyVault::new();
        let payload = fake_pem_payload(3, "\n");
        for sep in ["\n", "\r\n", "\\n", "\\r\\n", "\\\\n", "\r"] {
            let body = payload.replace('\n', sep);
            for headers in ["", "Version: GnuPG v2\nComment: run26 fixture\n"] {
                let headers = headers.replace('\n', sep);
                for blank in [sep, ""] {
                    let key = format!(
                        "-----BEGIN PGP PRIVATE KEY BLOCK-----{sep}{headers}{blank}{body}{sep}=Ab3x"
                    );
                    for input in [
                        format!("key:{sep}{key}{sep}thanks"),
                        format!("{key}{sep}-----END PGP PRIVATE KEY BLOCK-----{sep}thanks"),
                    ] {
                        let (masked, count) = vault.redact_text(&input);
                        assert_eq!(count, 1, "{input:?} -> {masked}");
                        assert!(!masked.contains("run26Fixture"), "{masked}");
                        assert!(!masked.contains("=Ab3x"), "{masked}");
                        assert!(masked.ends_with(&format!("}}}}{sep}thanks")), "{masked}");
                        assert_request_and_stream_agree(&input, true);
                        assert_eq!(vault.restore_text(&masked, false), (input, true));
                    }
                }
            }
        }
        for input in [
            "Export it: the file starts with -----BEGIN PGP PRIVATE KEY BLOCK----- and ends with a footer.",
            "-----BEGIN PGP PUBLIC KEY BLOCK-----\n\nmQINBGIbq2sBEADsyHqTjP6n7bR1q3lYc5Z8x0OAbCdEfGhIjKlMnOpQrStUvWxYz0123456789",
            "-----BEGIN PGP PRIVATE KEY BLOCK-----\nComment: see below\n\nWhy does gpg refuse to import this?",
        ] {
            assert_eq!(vault.redact_text(input), (input.to_owned(), 0), "{input}");
        }
        for tail in ["Ab3x==", "QUJD"] {
            let short = format!(
                "-----BEGIN PGP PRIVATE KEY BLOCK-----\n\n{payload}\n{tail}\n=Ab3x\nThanks"
            );
            let (masked, count) = vault.redact_text(&short);
            assert_eq!(count, 1);
            assert!(masked.ends_with("}}\nThanks") && !masked.contains("Ab3x"));
            assert!(!masked.contains(tail));
            assert_request_and_stream_agree(&short, true);
        }
    }

    #[test]
    fn truncated_key_tails_with_spaces_ellipses_or_quotes_are_redacted() {
        let vault = PrivacyVault::new();
        let one = fake_pem_payload(1, "");
        let two = fake_pem_payload(2, "\n");
        for (input, kept) in [
            (format!("-----BEGIN EC PRIVATE KEY-----\n{one} "), " "),
            (format!("-----BEGIN EC PRIVATE KEY-----\n{one}\t\t"), "\t\t"),
            (format!("-----BEGIN EC PRIVATE KEY-----\n{one}..."), "..."),
            (
                format!("-----BEGIN EC PRIVATE KEY-----\n{one} ...\nanything else?"),
                " ...\nanything else?",
            ),
            (format!("-----BEGIN EC PRIVATE KEY-----\n{one}…"), "…"),
            (
                format!("-----BEGIN EC PRIVATE KEY-----\n{two} \nthanks"),
                " \nthanks",
            ),
            (format!("-----BEGIN EC PRIVATE KEY-----  \n{two}"), ""),
        ] {
            let (masked, count) = vault.redact_text(&input);
            assert_eq!(count, 1, "{input:?} -> {masked}");
            assert!(!masked.contains("run26Fixture"), "{masked}");
            assert!(
                masked.ends_with(&format!("}}}}{kept}")),
                "{input:?} -> {masked:?}"
            );
            assert_eq!(vault.restore_text(&masked, false), (input.clone(), true));
            assert_request_and_stream_agree(&input, true);
        }

        // A JSON string that ends inside the key keeps its closing quote.
        let body = json!({"messages":[{"role":"user",
            "content":format!("-----BEGIN EC PRIVATE KEY-----\n{one} ")}],"n":1});
        let (masked, count) = vault.redact_request_json(&Bytes::from(body.to_string()));
        assert_eq!(count, 1);
        let parsed: Value = serde_json::from_slice(&masked).unwrap();
        assert!(
            parsed["messages"][0]["content"]
                .as_str()
                .unwrap()
                .ends_with("}} ")
        );
        assert_eq!(parsed["n"], 1);
        for tail in ["", " ", "...", " ..."] {
            let args =
                format!("{{\"pem\":\"-----BEGIN EC PRIVATE KEY-----\\n{one}{tail}\",\"n\":1}}");
            let (masked, count) = vault.redact_text(&args);
            assert_eq!(count, 1, "{masked}");
            assert!(
                masked.ends_with(&format!("}}}}{tail}\",\"n\":1}}")),
                "{masked}"
            );
            assert_request_and_stream_agree(&args, true);
        }
    }

    #[test]
    fn short_words_after_a_truncated_key_are_not_swallowed() {
        let vault = PrivacyVault::new();
        let two = fake_pem_payload(2, "\n");
        for (tail, kept) in [
            ("\nThanks", "\nThanks"),
            ("\nOK\n", "\nOK\n"),
            ("\nthanks", "\nthanks"),
            ("\nHello World", "\nHello World"),
            ("\nAppreciated", "\nAppreciated"),
            ("\\nThanks", "\\nThanks"),
            // Real short final base64 lines are still part of the key.
            ("\nAbCdEf12==", ""),
            ("\nQUJD0w", ""),
            // Letters only is ambiguous with `OK`, so the body is hidden without it.
            ("\nQUJD", "\nQUJD"),
            ("\nxYz+/w==\nThanks", "\nThanks"),
        ] {
            let input = format!("-----BEGIN EC PRIVATE KEY-----\n{two}{tail}");
            let (masked, count) = vault.redact_text(&input);
            assert_eq!(count, 1, "{tail:?} -> {masked}");
            assert!(!masked.contains("run26Fixture"), "{masked}");
            assert!(
                masked.ends_with(&format!("}}}}{kept}")),
                "{tail:?} -> {masked:?}"
            );
            if !tail.contains('\\') {
                assert_request_and_stream_agree(&input, true);
            }
        }
    }

    #[test]
    fn empty_literals_never_match_on_either_path() {
        for k in [1, 4, 5, 64] {
            let mut literals = vec![String::new(); 2];
            literals.extend((0..k).map(|i| format!("run26-empty-{i:02}")));
            let vault = PrivacyVault::with_literals(literals);
            let text = "猫 plain run26-empty-00 text 🙂";
            let (masked, count) = vault.redact_text(text);
            assert_eq!(count, 1, "K={k}: {masked}");
            assert_eq!(masked.matches("{{").count(), 1, "K={k}: {masked}");
            assert_eq!(vault.redact_display("plain"), "plain");
        }
        let only_empty = PrivacyVault::with_literals(vec![String::new()]);
        assert_eq!(only_empty.redact_text("abc猫"), ("abc猫".to_owned(), 0));
        let stream = stream_text(&Arc::new(only_empty), &["ab", "c猫"]);
        assert_eq!(stream, "abc猫");
    }

    #[test]
    fn contained_literal_spans_merge_like_the_full_set() {
        // Past the direct limit, contained literal spans are reduced first.
        // The result must equal merging every match.
        let mut rng = 0x2545_f491_4f6c_dd1du64;
        let mut next = || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };
        for round in 0..200 {
            let literals: Vec<String> = (0..1 + next() % 12)
                .map(|_| {
                    (0..1 + next() % 6)
                        .map(|_| ["a", "b", "猫"][(next() % 3) as usize])
                        .collect()
                })
                .collect();
            let text: String = (0..next() % 400)
                .map(|_| ["a", "b", "猫", " x@y.io "][(next() % 7).min(3) as usize])
                .collect();
            let set = literals::LiteralSet::new(literals.clone());
            let reduced = find_sensitive_spans(&text, &set, 0);
            let mut all: Vec<Span> =
                find_sensitive_spans(&text, &literals::LiteralSet::new(Vec::new()), 0);
            for literal in literals.iter().filter(|l| !l.is_empty()) {
                for (start, m) in text.match_indices(literal.as_str()) {
                    all.push((start, start + m.len(), SecretKind::Token));
                }
            }
            all.sort_unstable_by_key(|&(start, end, _)| (start, std::cmp::Reverse(end)));
            let mut merged: Vec<Span> = Vec::new();
            for span in all {
                match merged.last_mut() {
                    Some(last) if span.0 < last.1 => last.1 = last.1.max(span.1),
                    _ => merged.push(span),
                }
            }
            assert_eq!(reduced, merged, "round {round}: {literals:?} in {text:?}");
        }
    }

    #[test]
    fn nested_literal_rules_scale_like_per_literal_search() {
        use std::{hint::black_box, time::Instant};
        let nested = PrivacyVault::with_literals((1..=512).map(|n| "x".repeat(n)).collect());
        let input = "x".repeat(65536);
        let (masked, _) = nested.redact_text(&input);
        assert!(!masked.contains('x'));
        let best = |vault: &PrivacyVault| {
            (0..3)
                .map(|_| {
                    let start = Instant::now();
                    black_box(vault.redact_display(black_box(&input)));
                    start.elapsed()
                })
                .min()
                .unwrap()
        };
        // One rule of the same text is the floor. A full suffix chain at every
        // byte costs ~100x that here; allow 16x for debug builds and noise.
        let single = best(&PrivacyVault::with_literals(vec!["x".into()]));
        let all = best(&nested);
        assert!(all < single * 16, "{single:?} -> {all:?}");
    }

    #[test]
    fn bare_pem_headers_in_discussion_are_left_alone() {
        let vault = PrivacyVault::new();
        for input in [
            "A PKCS#8 file starts with -----BEGIN PRIVATE KEY----- and ends with the footer.",
            "-----BEGIN PRIVATE KEY-----\nMIIE...\nsnip",
            "-----BEGIN RSA PRIVATE KEY-----\nThe payload that follows is base64 encoded DER.",
            "```\n-----BEGIN OPENSSH PRIVATE KEY-----\n```\nwhy does ssh-keygen reject this?",
            "{\"pem_header\": \"-----BEGIN EC PRIVATE KEY-----\", \"footer\": null}",
            "-----BEGIN PRIVATE KEY-----\nconst privateKeyPemHeaderConstantName = loadFromEnvironment();",
            "-----BEGIN PRIVATE KEY-----\naaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "-----BEGIN CERTIFICATE-----\nMIIDdzCCAl+gAwIBAgIEAgAAuTANBgkqhkiG9w0BAQUFADBaMQswCQYDVQQGEwJJRTESMBAGA1UEChMJQmFsdGltb3Jl",
            "-----BEGIN PUBLIC KEY-----\nMIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAu1SU1LfVLPHCozMxH2Mo4lgOEePzNm0tRgeLezV6ffAt0gunVTLw7onLRnrq0",
        ] {
            assert_eq!(vault.redact_text(input), (input.to_owned(), 0), "{input}");
        }
    }

    #[test]
    fn unclosed_pem_scans_scale_linearly() {
        use std::{hint::black_box, time::Instant};
        let vault = PrivacyVault::new();
        let payload = fake_pem_payload(1, "");
        let shapes: [fn(usize, &str) -> String; 3] = [
            |n, _| "-----BEGIN PRIVATE KEY-----\n".repeat(n / 28),
            |n, p| format!("-----BEGIN RSA PRIVATE KEY-----\n{}\n", &p[..60]).repeat(n / 93),
            |n, _| "-----BEGIN RSA PRIVATE KEY-----\nProc-Type: ".repeat(n / 43),
        ];
        for shape in shapes {
            let best = |n| {
                let input = shape(n, &payload);
                (0..5)
                    .map(|_| {
                        let start = Instant::now();
                        black_box(vault.redact_display(black_box(&input)));
                        start.elapsed()
                    })
                    .min()
                    .unwrap()
            };
            let small = best(4096);
            let large = best(65536);
            assert!(large < small * 64, "{small:?} -> {large:?}");
        }
        // Truncated keys are each hidden in a run of many.
        let many = format!("-----BEGIN PRIVATE KEY-----\n{payload}\n").repeat(512);
        let (masked, count) = vault.redact_text(&many);
        assert_eq!(count, 512);
        assert!(!masked.contains("run26Fixture"));
    }

    #[test]
    fn literal_sets_match_the_same_spans_as_per_literal_search() {
        let mut literals: Vec<String> = (0..64).map(|i| format!("acct-{i:03}")).collect();
        literals.extend([
            "acct-0".into(),
            "内部域名.corp".into(),
            "域名".into(),
            "🧪tok".into(),
        ]);
        let text = "acct-001 acct-0 acct-06 acct-063x 内部域名.corp 域名 🧪tok acct-999";
        let indexed = PrivacyVault::with_literals(literals.clone());
        for literal in &literals {
            assert!(!indexed.redact_display(literal).contains(literal.as_str()));
        }
        let (masked, count) = indexed.redact_text(text);
        // `acct-06` is no rule, so only its `acct-0` prefix is hidden.
        assert_eq!(count, 7, "{masked}");
        assert!(masked.contains("}}6 "), "{masked}");
        assert!(masked.ends_with(" acct-999"), "{masked}");
        for hidden in ["acct-001", "acct-063", "内部域名", "🧪tok"] {
            assert!(!masked.contains(hidden), "{masked}");
        }
        assert_eq!(
            indexed.restore_text(&masked, false),
            (text.to_owned(), true)
        );
    }

    #[tokio::test]
    async fn literal_sets_survive_every_stream_split() {
        let literals: Vec<String> = (0..32)
            .map(|i| format!("run26-{i:02}-秘密"))
            .chain(["run26-1".into(), "秘密🧪".into()])
            .collect();
        let vault = Arc::new(PrivacyVault::with_literals(literals));
        let text = "x run26-07-秘密 run26-1 秘密🧪 run26-3 秘密 y";
        let expected = text
            .replace("run26-07-秘密", "{{TOKEN_REDACTED}}")
            .replace("run26-1", "{{TOKEN_REDACTED}}")
            .replace("秘密🧪", "{{TOKEN_REDACTED}}");
        let boundaries: Vec<usize> = (1..text.len())
            .filter(|&i| text.is_char_boundary(i))
            .collect();
        for &cut in &boundaries {
            let mut restorer = SseRestorer::new(Arc::clone(&vault));
            let mut wire = String::new();
            for part in [&text[..cut], &text[cut..]] {
                let ev = format!(
                    "event: content_block_delta\ndata: {}\n\n",
                    json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":part}})
                );
                let out = restorer.process_chunk(&Bytes::from(ev)).unwrap();
                wire.push_str(std::str::from_utf8(&out).unwrap());
            }
            let stop = "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n";
            let out = restorer.process_chunk(&Bytes::from(stop)).unwrap();
            wire.push_str(std::str::from_utf8(&out).unwrap());
            let mut joined = String::new();
            for ev in SseFrames::new(&wire) {
                if let Some((_, data)) = parse_sse_event(ev)
                    && let Ok(v) = serde_json::from_str::<Value>(&data)
                    && let Some(t) = v["delta"]["text"].as_str()
                {
                    joined.push_str(t);
                }
            }
            assert_eq!(joined, expected, "split at {cut}");
        }
    }

    #[test]
    fn literal_rule_count_does_not_multiply_scan_cost() {
        use std::{hint::black_box, time::Instant};
        let rules = |k: usize| {
            PrivacyVault::with_literals((0..k).map(|i| format!("tenant-{i:04}.internal")).collect())
        };
        // Shared-prefix input: every position begins a partial match.
        let input = "tenant-00 tenant-0 tenant-".repeat(65536 / 26);
        let best = |vault: &PrivacyVault| {
            (0..5)
                .map(|_| {
                    let start = Instant::now();
                    black_box(vault.redact_display(black_box(&input)));
                    start.elapsed()
                })
                .min()
                .unwrap()
        };
        let (few, many) = (rules(16), rules(512));
        let small = best(&few);
        let large = best(&many);
        // Per-literal search costs ~32x here. Allow 8x headroom for noise.
        assert!(large < small * 8, "{small:?} -> {large:?}");
    }

    #[test]
    fn redact_display_hides_literals_and_patterns_without_mutating_counters() {
        let vault = PrivacyVault::with_literals(vec!["run24-private-fixture".to_owned()]);
        let (body_redacted, body_count) = vault.redact_text("body run24-private-fixture");
        assert_eq!(body_count, 1);
        let placeholder = body_redacted.strip_prefix("body ").unwrap().to_owned();
        assert!(placeholder.starts_with("{{TOKEN_") && placeholder.ends_with("}}"));

        let stats_before = vault.stats_json(true);
        // Exact literal reuses the exact placeholder established during body redaction.
        assert_eq!(vault.redact_display("run24-private-fixture"), placeholder);
        // Substring literal inside a larger task ID is also redacted.
        let composite = vault.redact_display("task-run24-private-fixture-1");
        assert_eq!(composite, format!("task-{placeholder}-1"));
        assert!(!composite.contains("run24-private-fixture"));
        // Built-in API key pattern is redacted even when not seen in a body.
        let api_key = "sk-proj-abcdefghijklmnopqrstuvwxyz123456";
        let redacted_key = vault.redact_display(api_key);
        assert!(redacted_key.starts_with("{{API_KEY_") && redacted_key.ends_with("}}"));
        assert!(!redacted_key.contains(api_key));
        // Idempotent when applied to an already-redacted placeholder.
        assert_eq!(vault.redact_display(&placeholder), placeholder);
        assert_eq!(vault.redact_display(&redacted_key), redacted_key);
        // Benign task IDs remain unchanged.
        assert_eq!(vault.redact_display("fixture-task"), "fixture-task");
        // Display redaction must never inflate request redaction/restoration counters.
        assert_eq!(vault.stats_json(true), stats_before);
    }
}
