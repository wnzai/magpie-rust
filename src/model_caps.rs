//! What a model can do, as `/v1/models` rows and original Magpie catalogs
//! describe it: context window, reply limit, input modalities and reasoning
//! levels. Only validated values are kept; anything unknown stays unset and
//! no other field of a row is carried.
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};

/// Reasoning levels, weakest first, as the original gateway lists them.
const LEVELS: [&str; 9] = [
    "none",
    "minimal",
    "low",
    "medium",
    "high",
    "xhigh",
    "max",
    "ultra",
    "persistent",
];
/// Input kinds a client may be told about.
const MODALITIES: [&str; 5] = ["text", "image", "audio", "video", "pdf"];
/// Largest integer every JSON reader keeps exactly.
const SAFE_MAX: u64 = (1 << 53) - 1;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct ModelCaps {
    #[serde(skip_serializing_if = "Option::is_none")]
    context: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    inputs: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_call: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    levels: Option<Vec<String>>,
}

// Read without trust: only an object, each field validated like a catalog row.
impl<'de> Deserialize<'de> for ModelCaps {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = Map::<String, Value>::deserialize(d)?;
        Ok(Self {
            context: raw.get("context").and_then(positive),
            output: raw.get("output").and_then(positive),
            inputs: raw.get("inputs").and_then(modalities),
            tool_call: raw.get("tool_call").and_then(Value::as_bool),
            reasoning: raw.get("reasoning").and_then(Value::as_bool),
            levels: raw.get("levels").and_then(levels),
        })
    }
}

fn positive(v: &Value) -> Option<u64> {
    let n = match v {
        Value::Number(n) => n.as_u64().or_else(|| {
            n.as_f64()
                .filter(|f| f.fract() == 0.0 && *f >= 1.0)
                .map(|f| f as u64)
        })?,
        _ => return None,
    };
    (1..=SAFE_MAX).contains(&n).then_some(n)
}

/// Known names from `v`, in their canonical order, or None if none are known.
fn known(
    v: &Value,
    allowed: &[&str],
    name: impl Fn(&Value) -> Option<&str>,
) -> Option<Vec<String>> {
    let items = v.as_array()?;
    let mut seen: Vec<&str> = Vec::new();
    for item in items {
        if let Some(word) = name(item).map(str::trim)
            && let Some(k) = allowed.iter().find(|k| k.eq_ignore_ascii_case(word))
            && !seen.contains(k)
        {
            seen.push(k);
        }
    }
    let out: Vec<String> = allowed
        .iter()
        .filter(|k| seen.contains(k))
        .map(|k| (*k).to_owned())
        .collect();
    (!out.is_empty()).then_some(out)
}

pub(crate) fn levels(v: &Value) -> Option<Vec<String>> {
    // plain names, or the {"effort": …} objects of supported_reasoning_levels
    known(v, &LEVELS, |item| {
        item.as_str()
            .or_else(|| item.get("effort").and_then(Value::as_str))
    })
}

fn modalities(v: &Value) -> Option<Vec<String>> {
    let mut out = known(v, &MODALITIES, Value::as_str)?;
    // text is what every chat model takes
    if !out.iter().any(|m| m == "text") {
        out.insert(0, "text".to_owned());
    }
    Some(out)
}

impl ModelCaps {
    /// Whether this exact effort is advertised, if the catalog makes a claim.
    pub(crate) fn supports_effort(&self, effort: &str) -> Option<bool> {
        if self.reasoning == Some(false) {
            return Some(false);
        }
        self.levels
            .as_ref()
            .map(|levels| levels.iter().any(|level| level == effort))
    }

    /// A model-specific owner override wins. A provider-wide window can
    /// lower a known limit but must never silently raise it.
    pub fn imported(row: &Value, id: &str, contexts: Option<&Value>) -> Option<Self> {
        let mut caps = Self::from_row(row).unwrap_or_default();
        let window = |key: &str| contexts?.get(key).and_then(positive);
        if let Some(n) = window(id) {
            caps.context = Some(n);
        } else if let Some(n) = window("*") {
            caps.context = Some(caps.context.map_or(n, |known| known.min(n)));
        }
        (caps != Self::default()).then_some(caps)
    }

    /// Reads one model object: the original catalog's `context`, `output`,
    /// `images` and `efforts`, or a `/v1/models` row's aliases. Returns None
    /// when the row is not an object or tells nothing usable.
    pub fn from_row(row: &Value) -> Option<Self> {
        let row = row.as_object()?;
        let first = |keys: &[&str]| keys.iter().find_map(|k| row.get(*k).and_then(positive));
        let context = first(&[
            "context",
            "context_window",
            "context_length",
            "max_input_tokens",
        ]);
        let output = first(&[
            "output",
            "max_output_tokens",
            "max_tokens",
            "max_completion_tokens",
        ]);
        let mut inputs = row
            .get("modalities")
            .and_then(|m| m.get("input"))
            .or_else(|| row.get("input_modalities"))
            .and_then(modalities);
        match row
            .get("images")
            .or_else(|| row.get("supports_vision"))
            .and_then(Value::as_bool)
        {
            Some(true) => {
                let list = inputs.get_or_insert_with(|| vec!["text".to_owned()]);
                if !list.iter().any(|m| m == "image") {
                    list.insert(1, "image".to_owned());
                }
            }
            Some(false) => {
                inputs
                    .get_or_insert_with(|| vec!["text".to_owned()])
                    .retain(|m| m != "image");
            }
            None => {}
        }
        let levels = ["efforts", "reasoning_levels", "supported_reasoning_levels"]
            .iter()
            .find_map(|k| row.get(*k).and_then(levels));
        let reasoning = row.get("reasoning").and_then(Value::as_bool);
        let caps = Self {
            context,
            output,
            inputs,
            reasoning,
            tool_call: row.get("tool_call").and_then(Value::as_bool).or_else(|| {
                row.get("supported_parameters")?
                    .as_array()?
                    .contains(&json!("tools"))
                    .then_some(true)
            }),
            levels,
        };
        (caps != Self::default()).then_some(caps)
    }

    /// Writes the caps into a `/v1/models` row under the names clients read:
    /// the window as `context_window`, `context_length` and
    /// `max_input_tokens`, the reply limit within that window as
    /// `max_output_tokens`, `modalities.input`, `reasoning`, and the levels
    /// both as plain `reasoning_levels` and as `supported_reasoning_levels`
    /// objects. Keys it has nothing for are left as they are.
    pub fn publish(&self, row: &mut Value) {
        let Some(obj) = row.as_object_mut() else {
            return;
        };
        if let Some(c) = self.context {
            for k in ["context_window", "context_length", "max_input_tokens"] {
                obj.insert(k.into(), json!(c));
            }
        }
        if let Some(o) = self.output {
            let within = self.context.map_or(o, |c| o.min(c));
            obj.insert("max_output_tokens".into(), json!(within));
        }
        if let Some(inputs) = &self.inputs {
            let modalities = obj
                .entry("modalities")
                .or_insert_with(|| Value::Object(Map::new()));
            if !modalities.is_object() {
                *modalities = Value::Object(Map::new());
            }
            modalities["input"] = json!(inputs);
        }
        if let Some(tool) = self.tool_call {
            obj.insert("tool_call".into(), json!(tool));
        }
        let levels = if self.reasoning == Some(false) {
            &[][..]
        } else {
            self.levels.as_deref().unwrap_or_default()
        };
        if !levels.is_empty() {
            publish_efforts(row, levels);
        } else if let Some(reasoning) = self.reasoning {
            obj.insert("reasoning".into(), json!(reasoning));
        }
    }
}

/// The five `output_config.effort` levels of a Claude that thinks adaptively.
pub(crate) const CLAUDE_EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
/// Opus 4.6 and Sonnet 4.6 think adaptively but have no `xhigh`, which
/// arrived with Claude 4.7.
const CLAUDE_46_EFFORTS: [&str; 4] = ["low", "medium", "high", "max"];
/// The six reasoning levels mapped to `budget_tokens` for older Claude and
/// unknown models on Anthropic Messages (Codex-only levels such as `ultra`
/// and `persistent` have no Anthropic equivalent and are rejected).
const ANTHROPIC_BUDGET_EFFORTS: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];

/// How a Claude model takes a reasoning level on Anthropic Messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClaudeThinking {
    /// `thinking: {type: "adaptive"}` with the level in
    /// `output_config.effort`, one of these. Claude 4.6 and later refuse or
    /// deprecate `budget_tokens`.
    Adaptive(&'static [&'static str]),
    /// `thinking: {type: "enabled", budget_tokens}`: Claude before 4.6.
    Budget,
}

/// Family and version of a Claude model however a relay or provider names
/// it: `claude-opus-5-5`, `lumina/claude-opus-5-5`, `opus-5.5`,
/// `anthropic.claude-sonnet-4-6-v1:0`, `claude-sonnet-4-6@20260101`,
/// `claude-opus-5-5-20260401`, or the older `claude-3-7-sonnet`. None for a
/// name that is not read as a Claude.
fn take_digits(s: &str) -> (&str, &str) {
    let n = s.bytes().take_while(u8::is_ascii_digit).count();
    s.split_at(n)
}

fn is_version_boundary(rest: &str) -> bool {
    match rest.as_bytes().first() {
        None => true,
        Some(b) => matches!(b, b'-' | b'@' | b':' | b'[' | b'_'),
    }
}

fn strip_bedrock_prefix(segment: &str) -> (bool, &str) {
    if let Some(rest) = segment.strip_prefix("anthropic.") {
        return (true, rest);
    }
    for geo in ["us.", "eu.", "ap.", "apac.", "au.", "jp.", "ca.", "global."] {
        if let Some(after_geo) = segment.strip_prefix(geo)
            && let Some(rest) = after_geo.strip_prefix("anthropic.")
        {
            return (true, rest);
        }
    }
    (false, segment)
}

fn parse_modern_version(s: &str) -> Option<(u32, u32)> {
    let (maj_str, rest) = take_digits(s);
    if maj_str.is_empty() || maj_str.len() > 2 {
        return None;
    }
    let major: u32 = maj_str.parse().ok()?;
    if rest.is_empty() {
        return Some((major, 0));
    }
    match rest.as_bytes()[0] {
        b'.' => {
            let (min_str, after) = take_digits(&rest[1..]);
            if min_str.is_empty() || min_str.len() > 2 || !is_version_boundary(after) {
                return None;
            }
            let minor: u32 = min_str.parse().ok()?;
            Some((major, minor))
        }
        b'-' => {
            let after_dash = &rest[1..];
            let (num, after_num) = take_digits(after_dash);
            if num.is_empty() {
                return (!after_dash.is_empty()).then_some((major, 0));
            }
            if !is_version_boundary(after_num) {
                return None;
            }
            if num.len() <= 2 {
                let minor: u32 = num.parse().ok()?;
                Some((major, minor))
            } else if num.len() == 8 {
                Some((major, 0))
            } else {
                None
            }
        }
        b'@' | b':' | b'[' | b'_' => Some((major, 0)),
        _ => None,
    }
}

fn parse_legacy_version(s: &str) -> Option<(u32, u32)> {
    let (maj_str, rest) = take_digits(s);
    if maj_str.len() != 1 {
        return None;
    }
    let major: u32 = maj_str.parse().ok()?;
    let (minor, after_ver) = match rest.as_bytes().first() {
        Some(b'-' | b'.') => {
            let after_sep = &rest[1..];
            let (min_str, after_min) = take_digits(after_sep);
            if min_str.len() == 1 && after_min.starts_with('-') {
                (min_str.parse().ok()?, &after_min[1..])
            } else if rest.as_bytes()[0] == b'-' && min_str.is_empty() {
                (0, after_sep)
            } else {
                return None;
            }
        }
        _ => return None,
    };
    for family in ["opus", "sonnet", "haiku"] {
        if let Some(after_family) = after_ver.strip_prefix(family)
            && is_version_boundary(after_family)
        {
            return Some((major, minor));
        }
    }
    None
}

pub(crate) fn claude_version(model: &str) -> Option<(u32, u32)> {
    let lower = model.to_ascii_lowercase();
    if lower.starts_with('/') || lower.contains("//") {
        return None;
    }
    let segment = lower.rsplit('/').next()?;
    let (has_bedrock, after_bedrock) = strip_bedrock_prefix(segment);
    if let Some(rest) = after_bedrock.strip_prefix("claude-") {
        for family in ["opus-", "sonnet-", "haiku-", "fable-", "mythos-"] {
            if let Some(ver) = rest.strip_prefix(family) {
                return parse_modern_version(ver);
            }
        }
        return parse_legacy_version(rest);
    }
    if !has_bedrock {
        for family in ["opus-", "sonnet-", "haiku-", "fable-", "mythos-"] {
            if let Some(ver) = segment.strip_prefix(family) {
                return parse_modern_version(ver);
            }
        }
    }
    None
}

/// How the Claude named by `model` takes reasoning, from Anthropic's model
/// documentation; None when `model` is not read as a Claude, whose levels
/// only its catalog can tell.
pub(crate) fn claude_thinking(model: &str) -> Option<ClaudeThinking> {
    Some(match claude_version(model)? {
        (4, 6) => ClaudeThinking::Adaptive(&CLAUDE_46_EFFORTS),
        (major, minor) if major > 4 || (major == 4 && minor > 6) => {
            ClaudeThinking::Adaptive(&CLAUDE_EFFORTS)
        }
        _ => ClaudeThinking::Budget,
    })
}

pub(crate) fn publish_efforts(row: &mut Value, levels: &[impl Serialize]) {
    row["reasoning"] = json!(true);
    row["reasoning_levels"] = json!(levels);
    row["supported_reasoning_levels"] = Value::Array(
        levels
            .iter()
            .map(|level| json!({"effort": level}))
            .collect(),
    );
}

fn publish_filtered_levels(row: &mut Value, supported: &[&str], declared: &[String]) {
    let allowed: Vec<&str> = supported
        .iter()
        .copied()
        .filter(|level| declared.iter().any(|d| d == level))
        .collect();
    if allowed.is_empty() {
        if let Some(obj) = row.as_object_mut() {
            obj.remove("reasoning_levels");
            obj.remove("supported_reasoning_levels");
            obj.insert("reasoning".into(), json!(false));
        }
    } else {
        publish_efforts(row, &allowed);
    }
}

/// Publishes `/v1/models` reasoning levels for a model on an Anthropic
/// Messages provider while respecting explicit catalog declarations:
///
/// * `reasoning: false` is never overridden;
/// * adaptive Claudes (4.6+) publish their supported table levels, narrowed by
///   any explicit catalog `levels` list (filtering out Codex-only levels such
///   as `ultra` and unmappable `minimal`);
/// * budget and unknown models filter any explicit catalog `levels` list to
///   `ANTHROPIC_BUDGET_EFFORTS` so unmappable levels such as `ultra` are never
///   advertised.
///
/// When filtering an explicit catalog `levels` list leaves no supported
/// levels, level arrays are omitted and `reasoning` is marked `false`.
pub(crate) fn publish_anthropic_efforts(row: &mut Value, model: &str, caps: Option<&ModelCaps>) {
    if caps.is_some_and(|c| c.reasoning == Some(false)) {
        return;
    }
    match claude_thinking(model) {
        Some(ClaudeThinking::Adaptive(levels)) => {
            if let Some(declared) = caps.and_then(|c| c.levels.as_deref()) {
                publish_filtered_levels(row, levels, declared);
            } else {
                publish_efforts(row, levels);
            }
        }
        Some(ClaudeThinking::Budget) | None => {
            if let Some(declared) = caps.and_then(|c| c.levels.as_deref()) {
                publish_filtered_levels(row, &ANTHROPIC_BUDGET_EFFORTS, declared);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_thinking_reads_every_spelling_of_a_model_name() {
        for (model, version) in [
            ("claude-opus-5-5", (5, 5)),
            ("claude-sonnet-4-7", (4, 7)),
            ("lumina/claude-opus-5-5", (5, 5)),
            ("opus-5.5", (5, 5)),
            ("anthropic.claude-opus-4-7-v1:0", (4, 7)),
            ("us.anthropic.claude-opus-4-7-v1:0", (4, 7)),
            ("claude-sonnet-4-7-20261001", (4, 7)),
            ("claude-opus-4-6", (4, 6)),
            ("claude-sonnet-4-6@20260101", (4, 6)),
            ("anthropic.claude-haiku-4-5-20251001-v1:0", (4, 5)),
            ("claude-opus-5", (5, 0)),
            ("claude-fable-5-2", (5, 2)),
            ("claude-3-7-sonnet", (3, 7)),
            ("claude-3-7-sonnet-latest", (3, 7)),
            ("claude-sonnet-4-20260101", (4, 0)),
            ("CLAUDE-SONNET-5-5", (5, 5)),
        ] {
            assert_eq!(claude_version(model), Some(version), "{model}");
        }
        for model in [
            "gpt-6.1",
            "deepseek-flash",
            "glm-5.4",
            "magnum-opus",
            "magnum-opus-5-5",
            "notclaude-4-7-sonnet",
            "ant/notclaude-4-7-sonnet",
            "ant/magnum-opus-5-5",
            "notclaude-opus-5-5",
            "my-claude-opus-5-5",
            "foo_claude-opus-5-5",
            "foo.claude-opus-5-5",
            "foo.opus-5-5",
            "anthropic.opus-5-5",
            "notanthropic.claude-opus-4-7",
            "/claude-opus-5-5",
            "vendor//claude-opus-5-5",
            "claude-3-7-sonnetish",
            "opus-5.5x",
            "claude-opus-5-5abc",
            "claude-opus-4-7abc",
            "opus-5x",
            "claude-opus-5.5.1",
            "claude-sonnet-4-20260101abc",
            "claude-opus-4-123",
        ] {
            assert_eq!(claude_thinking(model), None, "{model}");
        }
        assert_eq!(
            claude_thinking("claude-opus-4-6"),
            Some(ClaudeThinking::Adaptive(&CLAUDE_46_EFFORTS))
        );
        assert_eq!(
            claude_thinking("sub2/claude-opus-4-7"),
            Some(ClaudeThinking::Adaptive(&CLAUDE_EFFORTS))
        );
        assert_eq!(
            claude_thinking("claude-sonnet-4-5"),
            Some(ClaudeThinking::Budget)
        );
        assert_eq!(
            claude_thinking("claude-3-7-sonnet"),
            Some(ClaudeThinking::Budget)
        );
        assert_eq!(
            claude_thinking("claude-sonnet-4-20260101"),
            Some(ClaudeThinking::Budget)
        );
    }

    #[test]
    fn adaptive_claude_publication_respects_explicit_catalog_caps() {
        let mut denied_row = json!({"id": "ant/claude-opus-5-5"});
        let denied = ModelCaps::from_row(&json!({"reasoning": false})).unwrap();
        denied.publish(&mut denied_row);
        publish_anthropic_efforts(&mut denied_row, "claude-opus-5-5", Some(&denied));
        assert_eq!(denied_row["reasoning"], false);
        assert!(denied_row.get("reasoning_levels").is_none());
        assert!(denied_row.get("supported_reasoning_levels").is_none());

        let mut narrowed_row = json!({"id": "ant/claude-opus-5-5"});
        let narrowed: ModelCaps =
            serde_json::from_value(json!({"levels": ["low", "high", "ultra"]})).unwrap();
        narrowed.publish(&mut narrowed_row);
        publish_anthropic_efforts(&mut narrowed_row, "claude-opus-5-5", Some(&narrowed));
        assert_eq!(narrowed_row["reasoning_levels"], json!(["low", "high"]));

        let mut codex_row = json!({"id": "ant/claude-opus-5-5"});
        let codex: ModelCaps = serde_json::from_value(
            json!({"levels": ["low", "medium", "high", "xhigh", "max", "ultra"]}),
        )
        .unwrap();
        codex.publish(&mut codex_row);
        publish_anthropic_efforts(&mut codex_row, "claude-opus-5-5", Some(&codex));
        assert_eq!(codex_row["reasoning_levels"], json!(CLAUDE_EFFORTS));

        for spec in [
            json!({"levels": ["ultra"]}),
            json!({"levels": ["minimal"]}),
            json!({"levels": ["minimal"], "reasoning": true}),
        ] {
            let mut row = json!({"id": "ant/claude-opus-5-5"});
            let caps: ModelCaps = serde_json::from_value(spec).unwrap();
            caps.publish(&mut row);
            publish_anthropic_efforts(&mut row, "claude-opus-5-5", Some(&caps));
            assert_eq!(row["reasoning"], false);
            assert!(row.get("reasoning_levels").is_none());
            assert!(row.get("supported_reasoning_levels").is_none());
        }

        // Budget and unknown models on Anthropic filter out unmappable levels
        // such as `ultra`, keeping valid budget levels intact and marking
        // `reasoning: false` if nothing mappable remains.
        let mut budget_row = json!({"id": "ant/claude-3-7-sonnet"});
        let budget_caps: ModelCaps =
            serde_json::from_value(json!({"levels": ["low", "high", "ultra"]})).unwrap();
        budget_caps.publish(&mut budget_row);
        publish_anthropic_efforts(&mut budget_row, "claude-3-7-sonnet", Some(&budget_caps));
        assert_eq!(budget_row["reasoning"], true);
        assert_eq!(budget_row["reasoning_levels"], json!(["low", "high"]));

        let mut unknown_row = json!({"id": "ant/unknown-model"});
        let unknown_caps: ModelCaps =
            serde_json::from_value(json!({"levels": ["minimal", "ultra"]})).unwrap();
        unknown_caps.publish(&mut unknown_row);
        publish_anthropic_efforts(&mut unknown_row, "unknown-model", Some(&unknown_caps));
        assert_eq!(unknown_row["reasoning"], true);
        assert_eq!(unknown_row["reasoning_levels"], json!(["minimal"]));

        let mut unmappable_row = json!({"id": "ant/unknown-model"});
        let unmappable_caps: ModelCaps =
            serde_json::from_value(json!({"levels": ["ultra", "persistent"]})).unwrap();
        unmappable_caps.publish(&mut unmappable_row);
        publish_anthropic_efforts(&mut unmappable_row, "unknown-model", Some(&unmappable_caps));
        assert_eq!(unmappable_row["reasoning"], false);
        assert!(unmappable_row.get("reasoning_levels").is_none());
        assert!(unmappable_row.get("supported_reasoning_levels").is_none());
    }

    #[test]
    fn reads_the_original_catalog_shape() {
        let caps = ModelCaps::from_row(&json!({
            "id": "demo/alpha", "context": 200000, "output": 64000, "images": true,
            "efforts": ["high", "low", "bogus", "LOW", "none"], "secret": "TEST_PRIVATE"
        }))
        .unwrap();
        assert_eq!(
            caps,
            ModelCaps {
                context: Some(200000),
                output: Some(64000),
                inputs: Some(vec!["text".into(), "image".into()]),
                reasoning: None,
                tool_call: None,
                levels: Some(vec!["none".into(), "low".into(), "high".into()]),
            }
        );
        assert!(
            !serde_json::to_string(&caps)
                .unwrap()
                .contains("TEST_PRIVATE")
        );
    }

    #[test]
    fn reads_v1_models_aliases() {
        let caps = ModelCaps::from_row(&json!({
            "context_length": 131072, "max_output_tokens": 8192,
            "modalities": {"input": ["text", "image", "pdf", "hologram"]},
            "supported_reasoning_levels": [{"effort": "medium"}, {"effort": "xhigh"}, {"x": 1}],
            "reasoning": true
        }))
        .unwrap();
        assert_eq!(caps.context, Some(131072));
        assert_eq!(caps.output, Some(8192));
        assert_eq!(
            caps.inputs,
            Some(vec!["text".into(), "image".into(), "pdf".into()])
        );
        assert_eq!(caps.levels, Some(vec!["medium".into(), "xhigh".into()]));
        assert_eq!(caps.reasoning, Some(true));
        // the first valid alias wins, in the order the original reads them
        let caps = ModelCaps::from_row(
            &json!({"context_window": "x", "context_length": 0, "max_input_tokens": 4096}),
        )
        .unwrap();
        assert_eq!(caps.context, Some(4096));
        let caps = ModelCaps::from_row(
            &json!({"reasoning_levels": ["low"], "input_modalities": ["audio"]}),
        )
        .unwrap();
        assert_eq!(caps.inputs, Some(vec!["text".into(), "audio".into()]));
    }

    #[test]
    fn invalid_values_stay_unknown() {
        for row in [
            json!({}),
            json!({"context": 0, "output": -5, "images": "yes", "efforts": ["turbo"]}),
            json!({"context": 1.5, "output": 9007199254740993u64, "modalities": {"input": []}}),
            json!({"context": "200000", "max_output_tokens": null, "efforts": "high"}),
            json!({"context": true, "modalities": "text", "reasoning": "true"}),
        ] {
            assert_eq!(ModelCaps::from_row(&row), None, "{row}");
        }
        for row in [json!(null), json!([1]), json!("model")] {
            assert_eq!(ModelCaps::from_row(&row), None);
        }
        assert_eq!(
            ModelCaps::from_row(&json!({"context": 2.0e5}))
                .unwrap()
                .context,
            Some(200000)
        );
        assert_eq!(
            ModelCaps::from_row(&json!({"images": false}))
                .unwrap()
                .inputs,
            Some(vec!["text".into()])
        );
    }

    #[test]
    fn overrides_and_explicit_denials_take_precedence() {
        let row = json!({"context": 8000, "reasoning": false, "efforts": ["high"]});
        let overrides = json!({"*": 12000, "local": 16000});
        let mut out = json!({});
        ModelCaps::imported(&row, "local", Some(&overrides))
            .unwrap()
            .publish(&mut out);
        assert_eq!(out["context_window"], 16000);
        assert_eq!(out["reasoning"], false);
        assert!(out.get("reasoning_levels").is_none());
        assert_eq!(
            ModelCaps::imported(&row, "other", Some(&overrides))
                .unwrap()
                .context,
            Some(8000)
        );
    }

    #[test]
    fn publishes_the_original_names_with_output_within_the_window() {
        let caps = ModelCaps::from_row(&json!({
            "context": 32000, "output": 64000, "images": true, "efforts": ["low", "high"]
        }))
        .unwrap();
        let mut row = json!({"id": "demo/alpha", "object": "model", "owned_by": "demo"});
        caps.publish(&mut row);
        assert_eq!(
            row,
            json!({
                "id": "demo/alpha", "object": "model", "owned_by": "demo",
                "context_window": 32000, "context_length": 32000, "max_input_tokens": 32000,
                "max_output_tokens": 32000,
                "modalities": {"input": ["text", "image"]},
                "reasoning": true,
                "reasoning_levels": ["low", "high"],
                "supported_reasoning_levels": [{"effort": "low"}, {"effort": "high"}]
            })
        );
        // a published row reads back to the same caps
        assert_eq!(ModelCaps::from_row(&row).unwrap().levels, caps.levels);
        let mut bare = json!({"id": "x"});
        ModelCaps::default().publish(&mut bare);
        assert_eq!(bare, json!({"id": "x"}));
        let mut not_object = json!([1]);
        caps.publish(&mut not_object);
        assert_eq!(not_object, json!([1]));
        // an existing modalities.output is kept
        let mut with_output = json!({"modalities": {"output": ["text"]}});
        caps.publish(&mut with_output);
        assert_eq!(with_output["modalities"]["output"], json!(["text"]));
        let mut no_levels = json!({});
        ModelCaps::from_row(&json!({"reasoning": false, "context": 10}))
            .unwrap()
            .publish(&mut no_levels);
        assert_eq!(no_levels["reasoning"], false);
        assert!(no_levels.get("reasoning_levels").is_none());
    }

    #[test]
    fn serde_round_trips_and_deserialization_validates() {
        let caps =
            ModelCaps::from_row(&json!({"context": 8192, "output": 1024, "efforts": ["max"]}))
                .unwrap();
        let text = serde_json::to_string(&caps).unwrap();
        assert_eq!(serde_json::from_str::<ModelCaps>(&text).unwrap(), caps);
        let tainted: ModelCaps = serde_json::from_value(json!({
            "context": -1, "output": 1e300, "inputs": ["text", "shell"], "reasoning": "yes",
            "levels": ["high", "rm -rf"], "extra": "TEST_PRIVATE"
        }))
        .unwrap();
        assert_eq!(
            tainted,
            ModelCaps {
                inputs: Some(vec!["text".into()]),
                levels: Some(vec!["high".into()]),
                ..Default::default()
            }
        );
        assert!(
            !serde_json::to_string(&tainted)
                .unwrap()
                .contains("TEST_PRIVATE")
        );
        assert_eq!(
            serde_json::from_str::<ModelCaps>("{}").unwrap(),
            ModelCaps::default()
        );
        assert!(serde_json::from_str::<ModelCaps>("[]").is_err());
    }
}
