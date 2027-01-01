use std::borrow::Cow;

use super::{
    API_KEY_PREFIXES, PrivacyVault, SecretKind, URL_SCHEMES, WIREGUARD_LABELS,
    find_sensitive_spans, is_num_boundary_before, is_private_key_label, is_token_start_boundary,
    is_word_boundary_before, push_json_escaped, trailing_placeholder_prefix_len, url_delimiter,
    urls_in, wireguard_label_len,
};

pub(super) const MAX_PENDING_BYTES: usize = 16 * 1024;
const PEM_BEGIN: &str = "-----BEGIN ";
const EXTRA_TOKEN_PREFIXES: &[&[u8]] = &[b"rt_", b"AKIA", b"ASIA", b"AIza", b"eyJ"];

fn token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

fn local_byte(b: u8) -> bool {
    token_byte(b) || matches!(b, b'.' | b'%' | b'+')
}

fn bearer_byte(b: u8) -> bool {
    token_byte(b) || matches!(b, b'.' | b'+' | b'/' | b'=' | b'~')
}

fn token_prefixes() -> impl Iterator<Item = &'static [u8]> {
    API_KEY_PREFIXES
        .iter()
        .map(|&(p, _, _)| p)
        .chain(EXTRA_TOKEN_PREFIXES.iter().copied())
}

fn credential_prefix(bytes: &[u8], i: usize, partial: bool) -> bool {
    let candidate = &bytes[i..];
    let plausible = match candidate {
        [first] => {
            partial
                && matches!(
                    first,
                    b'A' | b'S' | b'e' | b'r' | b's' | b'p' | b'g' | b'x' | b'h' | b'n'
                )
        }
        [first, second, ..] => matches!(
            &[*first, *second],
            b"sk"
                | b"pk"
                | b"rk"
                | b"gi"
                | b"gh"
                | b"gl"
                | b"xo"
                | b"hf"
                | b"gs"
                | b"np"
                | b"py"
                | b"SG"
                | b"AK"
                | b"AS"
                | b"AI"
                | b"ey"
                | b"rt"
        ),
        _ => false,
    };
    plausible
        && is_token_start_boundary(bytes, i)
        && token_prefixes().any(|prefix| {
            candidate.starts_with(prefix) || (partial && prefix.starts_with(candidate))
        })
}

fn suffix_start(bytes: &[u8], allowed: impl Fn(u8) -> bool) -> usize {
    bytes
        .iter()
        .rposition(|&b| !allowed(b))
        .map_or(0, |i| i + 1)
}

/// Detects complete candidates cheaply before allocating a JSON DOM or scanning spans.
pub(super) fn may_rewrite(vault: &PrivacyVault, text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() < 6 && vault.literals.is_empty() {
        return false;
    }
    bytes.iter().copied().enumerate().any(|(i, b)| match b {
        b'@' => true,
        b'{' => vault.has_entries() && bytes[i..].starts_with(b"{{"),
        b':' => bytes[i..].starts_with(b"://"),
        b'-' => bytes[i..].starts_with(PEM_BEGIN.as_bytes()),
        b'B' => is_word_boundary_before(bytes, i) && bytes[i..].starts_with(b"Bearer "),
        b'0'..=b'9' => {
            bytes.len() - i >= 11
                && is_num_boundary_before(bytes, i)
                && bytes[i + 1].is_ascii_digit()
                && bytes[i + 2].is_ascii_digit()
        }
        b'P' => wireguard_label_len(bytes, i).is_some(),
        b'p' => wireguard_label_len(bytes, i).is_some() || credential_prefix(bytes, i, false),
        _ => credential_prefix(bytes, i, false),
    }) || vault.literals.contains_any(text)
}

/// The start of the earliest candidate whose classification still depends on another fragment.
pub(super) fn pending_start(vault: &PrivacyVault, text: &str) -> usize {
    let last_url = if text.contains("://") {
        urls_in(text).last()
    } else {
        None
    };
    // A URL with an open path, query, or fragment needs slot state even with an empty holdback.
    if let Some(url) = &last_url
        && url.end == text.len()
    {
        return url.start;
    }
    pending(vault, text, 0, last_url.as_ref())
}

fn pending(
    vault: &PrivacyVault,
    text: &str,
    url_suffix_end: usize,
    last_url: Option<&super::UrlRegion>,
) -> usize {
    let bytes = text.as_bytes();
    let len = bytes.len();
    if vault.literals.is_empty()
        && bytes.last() == Some(&b' ')
        && !bytes
            .get(len.saturating_sub(2))
            .is_some_and(u8::is_ascii_digit)
        && !text.ends_with("Bearer ")
        && !text.contains(PEM_BEGIN)
        && trailing_wireguard_prefix(bytes).is_none()
    {
        return len;
    }

    let mut start = len;
    if vault.has_entries() {
        start -= trailing_placeholder_prefix_len(text);
    }

    // A word can become an email only while its local part is still legal.
    let local = suffix_start(bytes, local_byte);
    let continuing_suffix = url_suffix_end == len && len > 0
        || last_url.is_some_and(|url| url.end == len && url.has_suffix());
    if local < len
        && len - local <= 64
        && bytes[local] != b'.'
        && (!continuing_suffix
            || URL_SCHEMES.iter().any(|scheme| {
                scheme
                    .as_bytes()
                    .get(..len - local)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case(&bytes[local..]))
            }))
    {
        start = start.min(local);
    }
    let domain = suffix_start(bytes, |b| token_byte(b) && b != b'_' || b == b'.');
    if !continuing_suffix && domain > 0 && len - domain <= 253 && bytes[domain - 1] == b'@' {
        let local = suffix_start(&bytes[..domain - 1], local_byte);
        if domain - 1 > local && domain - 1 - local <= 64 {
            start = start.min(local);
        }
    }

    // Allow JWT periods, SendGrid keys, and Bearer's wider alphabet when finding the suffix.
    let bearer = suffix_start(bytes, bearer_byte);
    if bearer >= 7
        && &bytes[bearer - 7..bearer] == b"Bearer "
        && is_word_boundary_before(bytes, bearer - 7)
    {
        start = start.min(bearer - 7);
    }
    let token = suffix_start(bytes, |b| token_byte(b) || b == b'.');
    if token < len && credential_prefix(bytes, token, true) {
        start = start.min(token);
    }
    if let Some(i) = text.rfind('B')
        && "Bearer ".starts_with(&text[i..])
        && is_word_boundary_before(bytes, i)
    {
        start = start.min(i);
    }
    if let Some(wg_start) = trailing_wireguard_prefix(bytes) {
        start = start.min(wg_start);
    }

    let number = suffix_start(bytes, |b| b.is_ascii_digit() || matches!(b, b' ' | b'-'));
    if let Some(offset) = bytes[number..].iter().rposition(|b| b.is_ascii_digit()) {
        // Cards permit a single intervening separator. A trailing separator can therefore
        // change the match, but two trailing separators cannot.
        if len - (number + offset + 1) <= 1 {
            let lower = number.max(len.saturating_sub(40));
            for i in lower..=number + offset {
                if bytes[i].is_ascii_digit() && is_num_boundary_before(bytes, i) {
                    let digits = bytes[i..].iter().filter(|b| b.is_ascii_digit()).count();
                    if digits <= 19 {
                        start = start.min(i);
                        break;
                    }
                }
            }
        }
    }

    if let Some(url) = last_url
        && url.end == len
        && !url.has_suffix()
    {
        start = start.min(url.start);
    }
    // A partial scheme followed by ':' or ':/' isn't an email candidate.
    if text.ends_with(':') || text.ends_with(":/") {
        let scheme_end = len - if text.ends_with(':') { 1 } else { 2 };
        let scheme = suffix_start(&bytes[..scheme_end], super::url_scheme_byte);
        if URL_SCHEMES
            .iter()
            .any(|s| s.eq_ignore_ascii_case(&text[scheme..scheme_end]))
        {
            start = start.min(scheme);
        }
    }

    if let Some((i, kind)) = unfinished_pem(text) {
        start = start.min(i);
        // If a valid header has started, nothing in its body is independently scanned
        // or released until we reach the corresponding footer.
        if kind.is_some() {
            return start;
        }
    }
    let prefix_start = len.saturating_sub(PEM_BEGIN.len() - 1);
    for (i, _) in bytes
        .iter()
        .enumerate()
        .skip(prefix_start)
        .filter(|&(_, b)| *b == b'-')
    {
        if PEM_BEGIN.as_bytes().starts_with(&bytes[i..]) {
            start = start.min(i);
            break;
        }
    }

    vault.literals.pending_start(bytes, start)
}

/// Returns the start of a partial WireGuard `PrivateKey = <base64>` / `PresharedKey = <base64>`
/// assignment at the tail of `bytes` so streamed fragments stay intact until classified.
fn trailing_wireguard_prefix(bytes: &[u8]) -> Option<usize> {
    let len = bytes.len();
    let lower = len.saturating_sub(80);
    for i in lower..len {
        if !matches!(bytes[i], b'P' | b'p') {
            continue;
        }
        if i > 0 && bytes[i - 1].is_ascii_alphanumeric() {
            continue;
        }
        let tail = &bytes[i..];
        if let Some(label_len) = wireguard_label_len(bytes, i) {
            let mut k = i + label_len;
            if matches!(bytes.get(k), Some(b'"' | b'\'')) {
                k += 1;
            }
            while k < len && matches!(bytes[k], b' ' | b'\t') {
                k += 1;
            }
            if k == len {
                return Some(i);
            }
            if !matches!(bytes[k], b'=' | b':') {
                continue;
            }
            k += 1;
            while k < len && matches!(bytes[k], b' ' | b'\t') {
                k += 1;
            }
            if k < len && matches!(bytes[k], b'"' | b'\'') {
                k += 1;
            }
            let val = &bytes[k..];
            if val.len() <= 44
                && val
                    .iter()
                    .all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
            {
                return Some(i);
            }
        } else if tail.len() < 13
            && WIREGUARD_LABELS.iter().any(|label| {
                label.len() > tail.len() && label[..tail.len()].eq_ignore_ascii_case(tail)
            })
        {
            return Some(i);
        }
    }
    None
}

/// Returns a partial header or a PEM whose full header has arrived but footer is missing.
fn unfinished_pem(text: &str) -> Option<(usize, Option<SecretKind>)> {
    let mut offset = 0;
    while let Some(i) = text[offset..].find(PEM_BEGIN) {
        let begin = offset + i;
        let label_start = begin + PEM_BEGIN.len();
        let rest = &text[label_start..];
        if let Some(header_end) = rest.find("-----") {
            let label = &rest[..header_end];
            if is_private_key_label(label) {
                let body_start = label_start + header_end + 5;
                if let Some(end) = super::pem_block_end(text, body_start, label) {
                    offset = end;
                    continue;
                }
                return Some((begin, Some(SecretKind::PrivateKey)));
            }
        } else if rest.len() <= 36 && !rest.contains(['\n', '\r']) {
            return Some((begin, None));
        }
        offset = label_start;
    }
    None
}

fn write_marker(out: &mut String, kind: SecretKind) {
    out.push_str("{{");
    out.push_str(kind.tag());
    out.push_str("_REDACTED}}");
}

struct TextPlan {
    cutoff: usize,
    still_in_url_suffix: bool,
    spans: Vec<(usize, usize, SecretKind)>,
}

impl TextPlan {
    fn new(vault: &PrivacyVault, text: &str, final_fragment: bool, in_url_suffix: bool) -> Self {
        let suffix_end = if in_url_suffix {
            text.find(url_delimiter).unwrap_or(text.len())
        } else {
            0
        };
        let last_url = if text.contains("://") {
            urls_in(text).last()
        } else {
            None
        };
        let mut cutoff = if final_fragment {
            text.len()
        } else {
            pending(vault, text, suffix_end, last_url.as_ref())
        };
        // A single PEM can contain email-, card-, or token-like text in its body,
        // so nothing after an unfinished private-key header is scanned until the
        // footer arrives. The last fragment decides an unclosed block with the
        // same payload rules that redact request text.
        let scan_end = if final_fragment {
            text.len()
        } else {
            unfinished_pem(text)
                .filter(|(_, kind)| kind.is_some())
                .map_or(text.len(), |(i, _)| i)
        };
        let spans = if may_rewrite(vault, &text[..scan_end]) {
            find_sensitive_spans(&text[..scan_end], &vault.literals, suffix_end)
        } else {
            Vec::new()
        };
        for &(start, end, _) in spans.iter().rev() {
            if start < cutoff && cutoff < end {
                cutoff = start;
            }
        }
        // A complete placeholder cannot be split just because its last character
        // also starts a custom rule.
        if cutoff < text.len() && vault.has_entries() {
            let prefix = trailing_placeholder_prefix_len(&text[..cutoff]);
            if prefix >= 2 {
                cutoff -= prefix;
            }
        }
        let still_in_url_suffix = (in_url_suffix && cutoff <= suffix_end)
            || last_url.as_ref().is_some_and(|url| {
                url.suffix_covers(cutoff)
                    // An independent candidate later in the retained tail must not
                    // erase the URL context at the actual emission boundary.
                    || (cutoff < url.start
                        && urls_in(text).any(|region| region.suffix_covers(cutoff)))
            });
        Self {
            cutoff,
            still_in_url_suffix,
            spans,
        }
    }

    fn emit(&self, vault: &PrivacyVault, text: &str, restore: bool) -> Option<String> {
        let text = &text[..self.cutoff];
        let mut output = None;
        let mut cursor = 0;
        for &(start, end, kind) in &self.spans {
            if end > self.cutoff {
                break;
            }
            let out = output.get_or_insert_with(|| String::with_capacity(text.len()));
            append(vault, out, &text[cursor..start], restore);
            write_marker(out, kind);
            cursor = end;
        }
        if let Some(out) = &mut output {
            append(vault, out, &text[cursor..], restore);
        } else if restore {
            return vault.restore_text_if_changed(text, false);
        }
        output
    }
}

fn append(vault: &PrivacyVault, out: &mut String, text: &str, restore: bool) {
    if restore && let Some(restored) = vault.restore_text_if_changed(text, false) {
        out.push_str(&restored);
    } else {
        out.push_str(text);
    }
}

pub(super) fn rewrite_complete(vault: &PrivacyVault, text: &str, restore: bool) -> Option<String> {
    TextPlan::new(vault, text, true, false).emit(vault, text, restore)
}

#[derive(Default)]
pub(super) struct TextWindow {
    pending: String,
    in_url_suffix: bool,
}

impl TextWindow {
    fn feed<'a>(
        &mut self,
        vault: &PrivacyVault,
        text: &'a str,
        final_fragment: bool,
    ) -> Result<Cow<'a, str>, ()> {
        if self.pending.is_empty() {
            let plan = TextPlan::new(vault, text, final_fragment, self.in_url_suffix);
            if text.len() - plan.cutoff > MAX_PENDING_BYTES {
                return Err(());
            }
            self.pending.push_str(&text[plan.cutoff..]);
            self.in_url_suffix = !final_fragment && plan.still_in_url_suffix;
            return Ok(plan
                .emit(vault, text, true)
                .map_or_else(|| Cow::Borrowed(&text[..plan.cutoff]), Cow::Owned));
        }

        self.pending.push_str(text);
        let plan = TextPlan::new(vault, &self.pending, final_fragment, self.in_url_suffix);
        if self.pending.len() - plan.cutoff > MAX_PENDING_BYTES {
            return Err(());
        }
        let output = plan
            .emit(vault, &self.pending, true)
            .unwrap_or_else(|| self.pending[..plan.cutoff].to_owned());
        self.pending.drain(..plan.cutoff);
        if self.pending.capacity() > 2 * MAX_PENDING_BYTES {
            self.pending.shrink_to(MAX_PENDING_BYTES);
        }
        self.in_url_suffix = !final_fragment && plan.still_in_url_suffix;
        Ok(Cow::Owned(output))
    }

    fn is_pending(&self) -> bool {
        !self.pending.is_empty() || self.in_url_suffix
    }
}

/// Tracks the inner JSON string lexer separately from the outer SSE JSON. Escape
/// sequences yield decoded characters before scanning and are re-escaped on output.
#[derive(Default)]
pub(super) struct ArgumentWindow {
    text: TextWindow,
    in_string: bool,
    escape: String,
}

impl ArgumentWindow {
    fn feed(
        &mut self,
        vault: &PrivacyVault,
        mut input: &str,
        final_fragment: bool,
    ) -> Result<String, ()> {
        let mut out = String::new();
        while !input.is_empty() {
            if !self.in_string {
                let end = input.find('"').map_or(input.len(), |i| {
                    self.in_string = true;
                    i + 1
                });
                out.push_str(&input[..end]);
                input = &input[end..];
                continue;
            }
            if !self.escape.is_empty() || input.starts_with('\\') {
                if self.escape.is_empty() {
                    self.escape.push('\\');
                    input = &input[1..];
                }
                self.decode_escape(vault, &mut input, &mut out)?;
                continue;
            }
            let end = input.find(['"', '\\']).unwrap_or(input.len());
            let closes = input.as_bytes().get(end) == Some(&b'"');
            let safe = self.text.feed(vault, &input[..end], closes)?;
            push_json_escaped(&mut out, &safe);
            input = &input[end..];
            if closes {
                out.push('"');
                input = &input[1..];
                self.in_string = false;
            }
        }
        if final_fragment {
            push_json_escaped(&mut out, &self.text.feed(vault, "", true)?);
            out.push_str(&self.escape);
            self.escape.clear();
        }
        Ok(out)
    }

    fn decode_escape(
        &mut self,
        vault: &PrivacyVault,
        input: &mut &str,
        out: &mut String,
    ) -> Result<(), ()> {
        while let Some(c) = input.chars().next() {
            self.escape.push(c);
            *input = &input[c.len_utf8()..];
            let encoded = format!("\"{}\"", self.escape);
            if let Ok(decoded) = serde_json::from_str::<String>(&encoded) {
                push_json_escaped(out, &self.text.feed(vault, &decoded, false)?);
                self.escape.clear();
                return Ok(());
            }
            // A unicode escape is six ASCII bytes, or twelve for a surrogate pair.
            // Malformed escapes must never be treated as untrusted raw JSON.
            if self.escape.len() >= 12 || self.escape.as_bytes().get(1) != Some(&b'u') {
                return Err(());
            }
        }
        Ok(())
    }

    pub(super) fn is_pending(&self) -> bool {
        self.in_string || self.text.is_pending() || !self.escape.is_empty()
    }
}

pub(super) enum DeltaWindow {
    Text(TextWindow),
    Arguments(ArgumentWindow),
}

impl DeltaWindow {
    pub(super) fn new(arguments: bool) -> Self {
        if arguments {
            Self::Arguments(ArgumentWindow::default())
        } else {
            Self::Text(TextWindow::default())
        }
    }

    pub(super) fn feed<'a>(
        &mut self,
        vault: &PrivacyVault,
        input: &'a str,
        final_fragment: bool,
    ) -> Result<Cow<'a, str>, ()> {
        match self {
            Self::Text(window) => window.feed(vault, input, final_fragment),
            Self::Arguments(window) => window.feed(vault, input, final_fragment).map(Cow::Owned),
        }
    }

    pub(super) fn is_pending(&self) -> bool {
        match self {
            Self::Text(window) => window.is_pending(),
            Self::Arguments(window) => window.is_pending(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retained_tail_keeps_url_suffix_context_when_it_contains_a_later_url() {
        let first = "https://example.com/pkg@some.test https://second.example";
        let last = " ordinary";
        let vault = PrivacyVault::with_literals(vec![
            "pkg@some.test https://second.example secret".to_owned(),
        ]);
        let mut window = TextWindow::default();
        let mut actual = window.feed(&vault, first, false).unwrap().into_owned();
        actual.push_str(&window.feed(&vault, last, true).unwrap());
        assert_eq!(actual, format!("{first}{last}"));
    }

    #[test]
    fn authority_boundary_survives_every_two_and_three_fragment_split() {
        let vault = PrivacyVault::new();
        for (url, expected) in [
            (
                "https://example.com/pkg@1.2.3/index.js",
                "https://example.com/pkg@1.2.3/index.js",
            ),
            (
                "HTTPS://Admin:P@ss@host:8443/pkg@1.2.3",
                "HTTPS://{{TOKEN_REDACTED}}@host:8443/pkg@1.2.3",
            ),
            (
                "HTTP://user:pass@host?tag=v1@beta.test",
                "HTTP://{{TOKEN_REDACTED}}@host?tag=v1@beta.test",
            ),
            (
                "POSTGRES://:pass@[::1]#user@section.test",
                "POSTGRES://{{TOKEN_REDACTED}}@[::1]#user@section.test",
            ),
        ] {
            for first in 1..url.len() {
                for second in first..url.len() {
                    let mut window = TextWindow::default();
                    let mut actual = String::new();
                    for part in [&url[..first], &url[first..second], &url[second..]] {
                        actual.push_str(&window.feed(&vault, part, false).unwrap());
                    }
                    actual.push_str(&window.feed(&vault, "", true).unwrap());
                    assert_eq!(actual, expected, "{url} at {first}, {second}");
                }
            }
        }
    }
}
