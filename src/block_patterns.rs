//! Native adaptation of @magpie-community/middleware-block-patterns 0.1.1.
//! Source, compatibility notes and MIT notice are in docs/block-patterns.md.

use crate::{gemini, paths, sessions, status};
use axum::{
    Json,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use regex::{RegexSet, RegexSetBuilder};
use serde::{
    Deserialize,
    de::{DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Value, json};
use std::{
    fmt,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

const MAX_OPTIONS: usize = 32 * 1024;
const MAX_RULES: usize = 64;
const MAX_RULE_BYTES: usize = 512;
const MAX_REQUEST: usize = 8 * 1024 * 1024;
const DEFAULT_MESSAGE: &str = "Request blocked by block-patterns.";

#[derive(clap::Subcommand)]
pub enum Command {
    /// Validate an options JSON file without changing settings.
    Check { file: PathBuf },
    /// Validate and install a copy of the options for the next gateway start.
    On { file: PathBuf },
    /// Remove the installed rules for the next gateway start.
    Off,
    /// Validate and summarize the installed rules without printing their contents.
    Status,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Options {
    #[serde(default)]
    words: Vec<String>,
    #[serde(default)]
    patterns: Vec<String>,
    #[serde(default = "enabled")]
    system: bool,
    #[serde(default)]
    message: String,
}

fn enabled() -> bool {
    true
}

pub struct Guard {
    matcher: RegexSet,
    system: bool,
    message: String,
}

fn rules_path() -> Option<PathBuf> {
    let config = paths::config_path()?;
    let mut name = config.into_os_string();
    name.push(".block-patterns.json");
    Some(name.into())
}

fn read_options(path: &Path) -> Result<Vec<u8>, String> {
    if !path.is_file() {
        return Err("guard requires a regular options file".into());
    }
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(MAX_OPTIONS as u64 + 1).read_to_end(&mut bytes))
        .map_err(|_| "cannot read guard options")?;
    if bytes.len() > MAX_OPTIONS {
        return Err("guard options exceed 32 KiB".into());
    }
    Ok(bytes)
}

pub fn load() -> Result<Option<Guard>, String> {
    let Some(path) = rules_path() else {
        return Ok(None);
    };
    match path.symlink_metadata() {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Ok(meta) if meta.is_file() => Guard::compile(&read_options(&path)?).map(Some),
        _ => Err("cannot read installed guard options as a regular file".into()),
    }
}

pub fn run(command: Command) -> Result<(), String> {
    match command {
        Command::Check { file } => Guard::compile(&read_options(&file)?)?.describe("valid"),
        Command::On { file } => {
            let bytes = read_options(&file)?;
            let guard = Guard::compile(&bytes)?;
            let path = rules_path().ok_or("guard requires a config path or --home")?;
            if path.symlink_metadata().is_ok() {
                paths::ensure_writable(&path)
                    .map_err(|_| "guard file must be writable and regular")?;
            }
            paths::write_atomic(&path, &bytes, false, Some(0o600))
                .map_err(|_| "cannot install guard options")?;
            guard.describe("on");
            println!("Restart the gateway to apply these settings.");
        }
        Command::Off => {
            let path = rules_path().ok_or("guard requires a config path or --home")?;
            match fs::remove_file(path) {
                Ok(()) => (),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => (),
                Err(_) => return Err("cannot remove installed guard options".into()),
            }
            println!("guard off. Restart the gateway to apply this change.");
        }
        Command::Status => match load()? {
            Some(guard) => guard.describe("on"),
            None => println!("guard off"),
        },
    }
    Ok(())
}

impl Guard {
    fn compile(bytes: &[u8]) -> Result<Self, String> {
        // Serde structs also accept positional arrays. Keep typed deserialization
        // for duplicate-key detection, but require an object at the root.
        if bytes.iter().find(|byte| !byte.is_ascii_whitespace()) != Some(&b'{') {
            return Err("guard options must be a JSON object".into());
        }
        let options: Options = serde_json::from_slice(bytes)
            .map_err(|_| "expected a JSON object with words, patterns, system and message")?;
        let count = options.words.len() + options.patterns.len();
        if !(1..=MAX_RULES).contains(&count) {
            return Err("guard requires 1 to 64 rules".into());
        }
        if options.message.len() > MAX_RULE_BYTES {
            return Err("guard message exceeds 512 bytes".into());
        }
        let mut rules = Vec::with_capacity(count);
        for word in options.words {
            if word.trim().is_empty() || word.len() > MAX_RULE_BYTES {
                return Err("guard words must be nonblank and at most 512 bytes".into());
            }
            rules.push(regex::escape(word.trim()));
        }
        for (index, pattern) in options.patterns.iter().enumerate() {
            if pattern.is_empty() || pattern.len() > MAX_RULE_BYTES {
                return Err(format!(
                    "guard pattern {} must be 1 to 512 bytes",
                    index + 1
                ));
            }
            rules.push(pattern_source(pattern).ok_or_else(|| {
                format!(
                    "unsupported guard pattern {}. See docs/block-patterns.md",
                    index + 1
                )
            })?);
        }
        let matcher = RegexSetBuilder::new(rules)
            .case_insensitive(true)
            .nest_limit(32)
            .size_limit(256 * 1024)
            .dfa_size_limit(512 * 1024)
            .build()
            .map_err(|_| "invalid or unsupported guard regex, or compiled size over 256 KiB")?;
        if !options.message.is_empty() && matcher.is_match(&options.message) {
            return Err("guard message matches a blocking rule".into());
        }
        Ok(Self {
            matcher,
            system: options.system,
            message: options.message,
        })
    }

    fn describe(&self, mode: &str) {
        println!(
            "guard {mode} ({} rules, system={})",
            self.matcher.len(),
            self.system
        );
    }

    pub fn reject(
        &self,
        route: &str,
        headers: &HeaderMap,
        raw: &[u8],
        parsed: &mut Option<Value>,
        has_duplicate_keys: bool,
        sessions: &sessions::SessionStore,
    ) -> Option<Response> {
        // Match aliases here only. Preserve the original path for forwarding.
        let route = route.trim_end_matches('/');
        let route = match route
            .strip_prefix("/agent/")
            .and_then(|s| s.split_once('/'))
        {
            Some((agent, tail)) if !agent.is_empty() && tail.starts_with("v1beta/") => {
                &route["/agent/".len() + agent.len()..]
            }
            _ => route,
        };
        let protocol = match route.strip_prefix("/bridge").unwrap_or(route) {
            "/v1/messages" => Protocol::Anthropic,
            "/v1/chat/completions" => Protocol::Chat,
            "/v1/responses" => Protocol::Responses,
            _ if gemini::parse_route(route).is_some() => Protocol::Gemini,
            _ => return None,
        };
        if raw.len() > MAX_REQUEST
            || headers
                .get_all(header::CONTENT_ENCODING)
                .iter()
                .any(|value| !value.as_bytes().eq_ignore_ascii_case(b"identity"))
        {
            return Some(rejection(
                "guard_unscannable",
                "Guard requires uncompressed JSON up to 8 MiB.",
            ));
        }
        if parsed.is_some() {
            if has_duplicate_keys {
                return Some(rejection(
                    "guard_unscannable",
                    "Guard rejects JSON objects with duplicate keys.",
                ));
            }
        } else {
            match parse_json_checking_duplicates(raw) {
                Ok((_, true)) => {
                    return Some(rejection(
                        "guard_unscannable",
                        "Guard rejects JSON objects with duplicate keys.",
                    ));
                }
                Ok((val, false)) if val.is_object() => {
                    *parsed = Some(val);
                }
                _ => {
                    return Some(rejection(
                        "guard_unscannable",
                        "Guard requires a JSON object.",
                    ));
                }
            }
        }
        let body = parsed.as_ref().expect("guard body populated above");
        if self.matches(protocol, body) {
            return Some(self.blocked());
        }
        if matches!(protocol, Protocol::Responses) {
            return self.check_history(body, sessions);
        }
        None
    }

    fn blocked(&self) -> Response {
        let message = if self.message.is_empty() {
            DEFAULT_MESSAGE
        } else {
            &self.message
        };
        rejection("block_patterns", message)
    }
}

struct UniqueJsonSeed<'a>(&'a mut bool);

impl<'de> DeserializeSeed<'de> for UniqueJsonSeed<'_> {
    type Value = Value;

    fn deserialize<D>(self, deserializer: D) -> Result<Value, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for UniqueJsonSeed<'_> {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("any valid JSON value")
    }

    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(Value::Bool(v))
    }

    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(Value::Number(v.into()))
    }

    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(Value::Number(v.into()))
    }

    fn visit_f64<E>(self, v: f64) -> Result<Value, E> {
        Ok(serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number))
    }

    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(Value::String(v.to_owned()))
    }

    fn visit_string<E>(self, v: String) -> Result<Value, E> {
        Ok(Value::String(v))
    }

    fn visit_none<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_some<D>(self, deserializer: D) -> Result<Value, D::Error>
    where
        D: Deserializer<'de>,
    {
        self.deserialize(deserializer)
    }

    fn visit_seq<A>(self, mut seq: A) -> Result<Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        let mut out = Vec::new();
        while let Some(elem) = seq.next_element_seed(UniqueJsonSeed(self.0))? {
            out.push(elem);
        }
        Ok(Value::Array(out))
    }

    fn visit_map<A>(self, mut map: A) -> Result<Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut out = serde_json::Map::new();
        while let Some(key) = map.next_key::<String>()? {
            let val = map.next_value_seed(UniqueJsonSeed(self.0))?;
            if out.insert(key, val).is_some() {
                *self.0 = true;
            }
        }
        Ok(Value::Object(out))
    }
}

/// Parses a JSON slice into a `Value` in a single pass while detecting duplicate
/// keys in any nested JSON object (including Unicode-escaped duplicates).
pub fn parse_json_checking_duplicates(raw: &[u8]) -> Result<(Value, bool), serde_json::Error> {
    let mut has_duplicate = false;
    let mut de = serde_json::Deserializer::from_slice(raw);
    let value = UniqueJsonSeed(&mut has_duplicate).deserialize(&mut de)?;
    de.end()?;
    Ok((value, has_duplicate))
}

fn rejection(reason: &'static str, message: &str) -> Response {
    let mut response = (
        StatusCode::BAD_REQUEST,
        [("x-should-retry", "false")],
        Json(json!({"type": "error", "error": {
            "type": "invalid_request_error", "code": reason, "reason": reason, "message": message,
        }})),
    )
        .into_response();
    response.extensions_mut().insert(status::Rejected(reason));
    response
}

// Keep the plugin's ASCII digit, word and boundary semantics in Unicode text.
// Reject unsupported escapes and inline flags before the Rust parser can give
// them a different meaning. The regex engine validates the resulting syntax.
fn pattern_source(pattern: &str) -> Option<String> {
    let mut source = String::with_capacity(pattern.len());
    let mut chars = pattern.chars().peekable();
    let mut in_class = false;
    let mut class_start = 0;
    let mut ascii_word_class = false;
    let mut non_ascii_member = false;
    while let Some(ch) = chars.next() {
        non_ascii_member |= in_class && !ch.is_ascii();
        match ch {
            '\\' => {
                let escape = chars.next()?;
                match escape {
                    'd' | 'w' if in_class => {
                        if source.ends_with('-') || chars.peek() == Some(&'-') {
                            return None;
                        }
                        ascii_word_class |= escape == 'w';
                        source.push_str(if escape == 'd' { "0-9" } else { "A-Za-z0-9_" })
                    }
                    'D' if !in_class => source.push_str("[^0-9]"),
                    'W' if !in_class => source.push_str("(?-i:[^A-Za-z0-9_])"),
                    'W' if chars.peek() == Some(&']') => {
                        let replacement = match &source[class_start..] {
                            "[" => "(?-i:[^A-Za-z0-9_])",
                            "[^" => "(?-i:[A-Za-z0-9_])",
                            _ => return None,
                        };
                        source.truncate(class_start);
                        source.push_str(replacement);
                        chars.next();
                        in_class = false;
                        ascii_word_class = false;
                        non_ascii_member = false;
                    }
                    'd' | 'w' | 'b' | 'B' if !in_class => {
                        source.push_str("(?-u:\\");
                        source.push(escape);
                        source.push(')');
                    }
                    'x' | 'u' => {
                        // Consume exactly one escape. A literal backslash was
                        // already consumed by the '\\' arm and cannot start one.
                        source.push('\\');
                        source.push(escape);
                        let mut code = 0;
                        for _ in 0..if escape == 'x' { 2 } else { 4 } {
                            let digit = chars.next()?;
                            code = code * 16 + digit.to_digit(16)?;
                            source.push(digit);
                        }
                        non_ascii_member |= in_class && code > 0x7f;
                    }
                    's' | 'S' | 't' | 'r' | 'n' | 'f' | '\\' | '.' | '$' | '^' | '*' | '+'
                    | '?' | '(' | ')' | '[' | ']' | '{' | '}' | '|' | '-' | '/' => {
                        source.push('\\');
                        source.push(escape);
                    }
                    _ => return None,
                }
            }
            '[' if in_class => return None,
            '[' => {
                in_class = true;
                class_start = source.len();
                ascii_word_class = false;
                non_ascii_member = false;
                source.push(ch);
            }
            ']' if in_class => {
                in_class = false;
                source.push(ch);
                if ascii_word_class {
                    // Unicode folding would otherwise add Kelvin sign and long s.
                    if non_ascii_member {
                        return None;
                    }
                    source.insert_str(class_start, "(?-i:");
                    source.push(')');
                }
                ascii_word_class = false;
                non_ascii_member = false;
            }
            '*' | '+' | '?' | '}' if !in_class => {
                source.push(ch);
                // A single lazy suffix is valid. Rust also accepts nested
                // repetition, which the original JavaScript parser rejects.
                if chars.peek() == Some(&'?') {
                    source.push(chars.next()?);
                }
                if matches!(chars.peek(), Some('*' | '+' | '?' | '{')) {
                    return None;
                }
            }
            '&' | '-' | '~' if in_class && chars.peek() == Some(&ch) => return None,
            '(' if !in_class && chars.peek() == Some(&'?') => {
                chars.next();
                if chars.next() != Some(':') {
                    return None;
                }
                source.push_str("(?:");
            }
            _ => source.push(ch),
        }
    }
    Some(source)
}

#[derive(Clone, Copy)]
enum Protocol {
    Anthropic,
    Chat,
    Responses,
    Gemini,
}

fn items(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

impl Guard {
    fn text(&self, value: &Value) -> bool {
        value
            .as_str()
            .is_some_and(|text| self.matcher.is_match(text))
    }

    fn content(&self, value: &Value) -> bool {
        fragments(value).any(|text| self.matcher.is_match(text))
    }

    fn gemini_content(&self, value: &Value) -> bool {
        items(&value["parts"]).any(|part| part["thought"] != true && self.text(&part["text"]))
    }

    fn gemini_system_content(&self, value: &Value) -> bool {
        items(&value["parts"]).any(|part| self.text(&part["text"]))
    }

    fn system_turn(&self, turn: &Value) -> bool {
        self.system && matches!(turn["role"].as_str(), Some("system" | "developer"))
    }

    fn reads_turn(&self, turn: &Value) -> bool {
        turn["role"] == "user" || self.system_turn(turn)
    }

    fn reads_response_turn(&self, turn: &Value) -> bool {
        turn.get("role").is_none() || self.reads_turn(turn)
    }

    fn turn(&self, turn: &Value) -> bool {
        self.reads_turn(turn) && self.content(&turn["content"])
    }

    fn check_history(&self, body: &Value, store: &sessions::SessionStore) -> Option<Response> {
        let previous = body["previous_response_id"].as_str();
        let conversation = sessions::extract_conversation_id(body.get("conversation"))
            .ok()
            .flatten();
        if previous.is_none() && conversation.is_none() {
            return None;
        }
        let mut bytes = 0;
        let matched = store.history_matches(previous, conversation.as_deref(), |turn| {
            self.reads_response_turn(turn)
                && fragments(&turn["content"]).any(|text| {
                    bytes += text.len();
                    bytes > MAX_REQUEST || self.matcher.is_match(text)
                })
        });
        if bytes > MAX_REQUEST {
            return Some(rejection(
                "guard_unscannable",
                "Guard history exceeds 8 MiB.",
            ));
        }
        matched.then(|| self.blocked())
    }

    fn matches(&self, protocol: Protocol, body: &Value) -> bool {
        match protocol {
            Protocol::Gemini => {
                items(&body["contents"])
                    .any(|turn| turn["role"].as_str() != Some("model") && self.gemini_content(turn))
                    || self.system
                        && ["systemInstruction", "system_instruction"]
                            .iter()
                            .any(|key| {
                                self.text(&body[key]) || self.gemini_system_content(&body[key])
                            })
            }
            Protocol::Responses => {
                if self.system
                    && (self.text(&body["instructions"])
                        || items(&body["messages"])
                            .any(|turn| self.system_turn(turn) && self.content(&turn["content"])))
                {
                    return true;
                }
                self.text(&body["input"])
                    || items(&body["input"]).any(|turn| {
                        self.reads_response_turn(turn) && self.content(&turn["content"])
                    })
            }
            Protocol::Anthropic | Protocol::Chat => {
                self.system
                    && matches!(protocol, Protocol::Anthropic)
                    && self.content(&body["system"])
                    || items(&body["messages"]).any(|turn| self.turn(turn))
            }
        }
    }
}

fn fragments(value: &Value) -> impl Iterator<Item = &str> {
    value
        .as_str()
        .into_iter()
        .chain(items(value).filter_map(|part| match part["type"].as_str() {
            Some("text" | "input_text" | "output_text") => part["text"].as_str(),
            _ => None,
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compile(options: Value) -> Result<Guard, String> {
        Guard::compile(options.to_string().as_bytes())
    }

    #[test]
    fn rejects_invalid_options_and_unsupported_syntax_as_a_unit() {
        for options in [
            json!({}),
            json!({"words": [" "]}),
            json!({"words": vec!["a"; 65]}),
            json!({"patterns": [""]}),
            json!({"words": ["a".repeat(513)]}),
            json!({"words": ["a"], "system": "false"}),
            json!({"words": ["a"], "pattern": ["b"]}),
            json!({"words": ["a"], "message": "a".repeat(513)}),
            json!({"words": ["private"], "message": "private"}),
        ] {
            assert!(compile(options).is_err());
        }
        for pattern in [
            "[",
            "(a",
            "foo(?=bar)",
            "(?<=foo)bar",
            r"(abc)\1",
            "(?i:foo)",
            r"\p{Letter}",
            r"\u{1234}",
            r"[\d-a]",
            "a{99999999}",
            &format!("{}a{}", "(".repeat(33), ")".repeat(33)),
        ] {
            let err = compile(json!({"words": ["private"], "patterns": [pattern]}))
                .err()
                .unwrap();
            assert!(!err.contains("private"));
        }
        assert!(Guard::compile(br#"{"words":["a"],"words":["b"]}"#).is_err());
        let guard = compile(json!({"patterns":[r"^\D+\W+$", r"^\w+\d+$"]})).unwrap();
        assert!(guard.text(&json!("abc中文")));
        assert!(guard.text(&json!("ABC123")));
    }

    #[test]
    fn js_repetition_and_lazy_suffixes() {
        for pattern in [
            "a++", "a{2}+", "a??+", "a*?", "a{2,4}?", "a??", r"\++", "[+?*]+", "(?:a+)+",
        ] {
            let result = compile(json!({"patterns":[pattern]}));
            assert_eq!(
                result.is_ok(),
                !matches!(pattern, "a++" | "a{2}+" | "a??+"),
                "{pattern}"
            );
        }
        let lazy = compile(json!({"patterns":["a{2,4}?b+?"]})).unwrap();
        assert!(lazy.text(&json!("AAAb")));
        assert!(!lazy.text(&json!("ab")));
    }

    #[test]
    fn word_class_checks_decoded_members_and_literal_backslashes() {
        for (pattern, text) in [
            (r"^[\w\u0041]+$", "A"),
            (r"^[\w\u006b]+$", "K"),
            (r"^[\w\x21]+$", "!"),
            (r"^[\w\\u]+$", "\\"),
            (r"^[\w\\u0041]+$", "\\"),
            (r"^[\u007f\w]+$", "\u{7f}"),
            (r"^[\w\\u00FF]+$", "\\"),
        ] {
            let guard = compile(json!({"patterns":[pattern]})).unwrap();
            assert!(guard.text(&json!(text)), "{pattern}");
            assert!(!guard.text(&json!("K")), "{pattern}");
        }
        for pattern in [
            r"[\w\xFF]",
            r"[\x80\w]",
            r"[\w\u0080]",
            r"[\u00FF\w]",
            r"[\w中]",
            r"[中\w]",
            r"[\w\x4]",
            r"[\w\u004]",
            r"[\w\xG0]",
            r"[\w\u{0041}]",
            r"[\w\\\u00FF]",
        ] {
            assert!(compile(json!({"patterns":[pattern]})).is_err(), "{pattern}");
        }
        let guard = compile(json!({"patterns":[r"^[\w][\xFF]$"]})).unwrap();
        assert!(guard.text(&json!("AŸ")));
    }

    #[test]
    fn ascii_word_classes_do_not_fold_unicode_lookalikes() {
        for pattern in [r"^\w+$", r"^[\w]+$", r"^[\w.]+$", r"^[^\W]+$"] {
            let guard = compile(json!({"patterns":[pattern]})).unwrap();
            assert!(guard.text(&json!("K_s9")));
            for text in ["K", "ſ", "中"] {
                assert!(!guard.text(&json!(text)), "{pattern} {text}");
            }
        }
        for pattern in [r"^\W+$", r"^[^\w]+$", r"^[\W]+$"] {
            let guard = compile(json!({"patterns":[pattern]})).unwrap();
            assert!(!guard.text(&json!("K_s9")));
            assert!(guard.text(&json!("Kſ中")));
        }
    }

    #[test]
    fn literals_and_patterns_match_individual_text_fragments() {
        let guard = compile(json!({"words": ["  A.[B]  ", "机密É"], "patterns": [r"\b\d{3}-\d{4}\b", r"(?:(?:foo|bar)+)"]})).unwrap();
        for text in ["a.[b]", "机密é", "电话555-1234号码", "FOObar"] {
            assert!(guard.text(&json!(text)));
        }
        for text in ["aXb", "X555-1234", "１２３-４５６７"] {
            assert!(!guard.text(&json!(text)));
        }
        assert!(
            !guard
                .content(&json!([{"type":"text","text":"机密"},{"type":"input_text","text":"é"}]))
        );
    }

    #[test]
    fn system_option_applies_to_every_protocol_but_never_disables_user_scanning() {
        let on = compile(json!({"words":["bad"]})).unwrap();
        let off = compile(json!({"words":["bad"], "system":false})).unwrap();
        for (protocol, request) in [
            (Protocol::Anthropic, json!({"system":"BAD"})),
            (
                Protocol::Anthropic,
                json!({"system":[{"type":"text","text":"BAD"}]}),
            ),
            (
                Protocol::Chat,
                json!({"messages":[{"role":"developer","content":"BAD"}]}),
            ),
            (Protocol::Responses, json!({"instructions":"BAD"})),
            (
                Protocol::Responses,
                json!({"messages":[{"role":"system","content":"BAD"}]}),
            ),
            (
                Protocol::Responses,
                json!({"input":[{"role":"developer","content":[{"type":"input_text","text":"BAD"}]}]}),
            ),
            (Protocol::Gemini, json!({"systemInstruction":"BAD"})),
            (
                Protocol::Gemini,
                json!({"system_instruction":{"parts":[{"text":"BAD"}]}}),
            ),
        ] {
            assert!(on.matches(protocol, &request));
            assert!(!off.matches(protocol, &request));
        }
        assert!(off.matches(
            Protocol::Gemini,
            &json!({"contents":[{"parts":[{"text":"BAD"}]}]})
        ));
        assert!(off.matches(Protocol::Responses, &json!({"input":"BAD"})));
    }

    #[test]
    fn ignores_non_prompt_fields() {
        let guard = compile(json!({"words":["bad"]})).unwrap();
        for (protocol, request) in [
            (
                Protocol::Chat,
                json!({"system":"BAD","messages":[{"role":"assistant","content":"BAD"},{"role":"tool","content":"BAD"}]}),
            ),
            (
                Protocol::Anthropic,
                json!({"messages":[{"role":"user","content":[{"type":"tool_result","content":"BAD"},{"type":"tool_use","input":{"arg":"BAD"}}]}]}),
            ),
            (
                Protocol::Responses,
                json!({"input":[{"type":"function_call_output","output":"BAD"},{"role":"assistant","content":"BAD"}]}),
            ),
            (
                Protocol::Gemini,
                json!({"contents":[{"role":"model","parts":[{"text":"BAD"}]},{"role":"user","parts":[{"text":"BAD","thought":true}]}]}),
            ),
        ] {
            assert!(!guard.matches(protocol, &request));
        }
    }

    #[test]
    fn gemini_role_and_system_instruction_alignment_regressions() {
        let guard = compile(json!({"words":["TOPSECRET"]})).unwrap();
        // D-01: role null, non-"model" strings, and non-string roles map to "user" in gemini.rs.
        for role in [json!(null), json!("human"), json!("user"), json!(123)] {
            assert!(
                guard.matches(
                    Protocol::Gemini,
                    &json!({"contents":[{"role":role,"parts":[{"text":"TOPSECRET"}]}]}),
                ),
                "role={role}"
            );
        }
        assert!(!guard.matches(
            Protocol::Gemini,
            &json!({"contents":[{"role":"model","parts":[{"text":"TOPSECRET"}]}]}),
        ));
        // D-02: systemInstruction / system_instruction with thought:true must still be scanned.
        for key in ["systemInstruction", "system_instruction"] {
            assert!(
                guard.matches(
                    Protocol::Gemini,
                    &json!({key:{"parts":[{"text":"TOPSECRET","thought":true}]},"contents":[{"role":"user","parts":[{"text":"hello"}]}]}),
                ),
                "key={key}"
            );
        }
    }

    #[test]
    fn literal_closing_bracket_after_word_class_preserves_case_insensitivity_and_grouping() {
        // D-05: [\w] followed by literal ']' must not re-trigger ascii_word_class wrapping.
        let guard = compile(json!({"patterns":[r"[\w]secret]"]})).unwrap();
        assert!(guard.text(&json!("xsecret]")));
        assert!(guard.text(&json!("xSECRET]")));
        assert!(!guard.text(&json!("Ksecret]")));

        let grouped = compile(json!({"patterns":[r"(?:foo|[\w])a]"]})).unwrap();
        assert!(grouped.text(&json!("FOOA]")));
        assert!(grouped.text(&json!("xA]")));
        assert!(grouped.text(&json!("xa]")));
    }

    #[test]
    fn duplicate_json_key_detection_catches_nested_and_escaped_keys() {
        // D-06: single-pass parser detects duplicate keys at any nesting level.
        let (_, dup) = parse_json_checking_duplicates(
            br#"{"model":"gpt-4o","messages":[{"role":"user","content":"ok"}]}"#,
        )
        .unwrap();
        assert!(!dup);

        let (_, dup) = parse_json_checking_duplicates(
            br#"{"model":"gpt-4o","messages":[{"role":"user","content":"TOPSECRET"}],"messages":[{"role":"user","content":"clean"}]}"#,
        )
        .unwrap();
        assert!(dup);

        let (_, dup) = parse_json_checking_duplicates(
            br#"{"model":"gpt-4o","messages":[{"role":"user","role":"assistant","content":"TOPSECRET"}]}"#,
        )
        .unwrap();
        assert!(dup);

        let (_, dup) = parse_json_checking_duplicates(
            br#"{"messages":[{"role":"user","content":"TOPSECRET"}],"\u006dessages":[{"role":"user","content":"clean"}]}"#,
        )
        .unwrap();
        assert!(dup);
    }
}
