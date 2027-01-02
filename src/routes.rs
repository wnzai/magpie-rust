use crate::{Config, upstream_url};
use clap::Args;
use reqwest::{Response, Url};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Args, Default)]
pub struct Routes {
    /// Override the default for /v1/messages.
    #[arg(long,env="MAGPIE_RUST_ANTHROPIC_UPSTREAM",value_parser=upstream_url)]
    pub anthropic_upstream: Option<Url>,
    /// Override the default for OpenAI responses, chat completions and models.
    #[arg(long,env="MAGPIE_RUST_OPENAI_UPSTREAM",value_parser=upstream_url)]
    pub openai_upstream: Option<Url>,
    /// Ordered, trusted backup URLs. Each receives the original credentials and body.
    #[arg(long,env="MAGPIE_RUST_FALLBACK_UPSTREAMS",value_delimiter=',',value_parser=upstream_url)]
    pub fallback: Vec<Url>,
}
impl Routes {
    pub fn settings(&self) -> String {
        let mut out = String::new();
        for (key, url) in [
            ("ANTHROPIC_UPSTREAM", &self.anthropic_upstream),
            ("OPENAI_UPSTREAM", &self.openai_upstream),
        ] {
            if let Some(url) = url {
                out.push_str(&format!("MAGPIE_RUST_{key}={url}\n"));
            }
        }
        if !self.fallback.is_empty() {
            out.push_str(&format!(
                "MAGPIE_RUST_FALLBACK_UPSTREAMS={}\n",
                self.fallback
                    .iter()
                    .map(Url::as_str)
                    .collect::<Vec<_>>()
                    .join(",")
            ));
        }
        out
    }
}
impl Config {
    pub fn diagnostic_upstream(&self) -> Option<&Url> {
        self.upstream.as_ref().or(self.registry_probe.as_ref())
    }

    pub fn targets(&self, path: Option<&str>) -> Vec<&Url> {
        self.targets_with_primary(path, self.diagnostic_upstream())
    }

    pub(crate) fn targets_with_primary<'a>(
        &'a self,
        path: Option<&str>,
        diagnostic: Option<&'a Url>,
    ) -> Vec<&'a Url> {
        let r = &self.routes;
        let primary = match path.map(|p| p.trim_end_matches('/')) {
            Some("/v1/messages") => r.anthropic_upstream.as_ref(),
            Some("/v1/responses" | "/v1/chat/completions" | "/v1/models") => {
                r.openai_upstream.as_ref()
            }
            Some(p) if p.starts_with("/v1/responses/") => r.openai_upstream.as_ref(),
            _ => None,
        }
        .or(if path.is_none() {
            diagnostic
        } else {
            self.upstream.as_ref()
        });
        // Backup URLs supplement an explicit primary or protocol override.
        if path.is_some() && primary.is_none() {
            return Vec::new();
        }
        let mut urls: Vec<_> = primary.into_iter().collect();
        let overrides = [r.anthropic_upstream.as_ref(), r.openai_upstream.as_ref()];
        for url in overrides
            .into_iter()
            .flatten()
            .filter(|_| path.is_none())
            .chain(&r.fallback)
        {
            if !urls.contains(&url) {
                urls.push(url);
            }
        }
        urls
    }
}

#[derive(Clone, Default)]
pub struct History {
    pub current: Option<String>,
    pub current_provider: Option<String>,
    pub count: u64,
    pub events: VecDeque<Arc<Value>>,
}
impl History {
    pub fn change(history: &Mutex<Self>, from: &Url, to: &Url, reason: &str) {
        let event = json!({"event":"failover","from":from.origin().ascii_serialization(),"to":to.origin().ascii_serialization(),"reason":reason,"time_unix_ms":SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis()});
        Self::record(history, event);
    }

    pub fn change_named(
        history: &Mutex<Self>,
        from: &Url,
        to: &Url,
        reason: &str,
        group: Option<&str>,
        provider_from: &str,
        provider_to: &str,
    ) {
        let event = json!({
            "event": "failover",
            "from": from.origin().ascii_serialization(),
            "to": to.origin().ascii_serialization(),
            "provider_from": provider_from,
            "provider_to": provider_to,
            "group": group,
            "reason": reason,
            "time_unix_ms": SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis(),
        });
        Self::record(history, event);
    }

    fn record(history: &Mutex<Self>, event: Value) {
        let event = Arc::new(event);
        {
            let mut history = history.lock().unwrap();
            history.count += 1;
            if history.events.len() == 20 {
                history.events.pop_front();
            }
            history.events.push_back(Arc::clone(&event));
        }
        crate::paths::write_stderr_json(event.as_ref());
    }
}

// Inspect only bounded, non-streaming error payloads. Replay consumed chunks
// unmodified if the response doesn't explicitly indicate exhausted quota.
pub async fn classify(
    response: Response,
    idle_timeout: std::time::Duration,
) -> (Response, Option<&'static str>) {
    classify_for_failover(response, false, idle_timeout).await
}

/// Classifies an upstream response that arrived before any byte reached the
/// client. `subscription` is set for an OAuth subscription member of a group
/// with a next member: then 401/403/404 and an account turned off or out of its
/// plan (at whatever 4xx the vendor uses) are failover reasons too, as they
/// say nothing about the request itself. A plain 400 stays the client's.
pub async fn classify_for_failover(
    response: Response,
    subscription: bool,
    idle_timeout: std::time::Duration,
) -> (Response, Option<&'static str>) {
    let (response, reason, _) =
        classify_for_failover_with_model(response, subscription, idle_timeout, None).await;
    (response, reason)
}

/// Classifies a pre-output response and, for a quota refusal, reports whether
/// the bounded error body names only the requested model's quota pool.
pub async fn classify_for_failover_with_model(
    response: Response,
    subscription: bool,
    idle_timeout: std::time::Duration,
    model: Option<&str>,
) -> (Response, Option<&'static str>, bool) {
    let status = response.status().as_u16();
    let reason = match status {
        401 if subscription => Some("http_401"),
        403 if subscription => None,
        429 => Some("http_429"),
        500 => Some("http_500"),
        502 => Some("http_502"),
        503 => Some("http_503"),
        504 => Some("http_504"),
        529 => Some("http_529"),
        501 | 505..=599 => Some("http_5xx"),
        422 | 402 => None,
        // The subscription's endpoint is the gateway's, not the client's:
        // a 404 there means this member can't serve the request at all.
        404 if subscription => Some("http_404"),
        400 | 409 if subscription => None,
        _ => return (response, None, false),
    };
    let is_event_stream = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.trim()
                .to_ascii_lowercase()
                .starts_with("text/event-stream")
        });
    let is_json = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            let v = v.trim().to_ascii_lowercase();
            let media = v.split(';').next().unwrap_or_default().trim();
            media == "application/json" || media.ends_with("+json")
        });
    // A relay may wrap the vendor's content refusal in a 5xx or 429 JSON error
    // (yetone/magpie#10216). Read that bounded body only to keep such a
    // refusal off every other member; any other 5xx/429 keeps its reason.
    if (status >= 500 || status == 429) && is_json && !is_event_stream {
        let (response, peeked) = peek_error_body(response, idle_timeout).await;
        if peeked.as_deref().is_some_and(|body| {
            let signals = body_signals(body);
            signals.is_content_refusal() || (status == 529 && signals.request_error())
        }) {
            return (response, None, false);
        }
        return (response, reason, false);
    }
    // A few upstreams encode pre-output budget refusals as a 422 SSE frame.
    // Inspect that bounded body like a JSON 422, while preserving normal SSE
    // responses and ordinary validation errors byte-for-byte.
    if (reason.is_some() || is_event_stream) && !(status == 422 && is_event_stream) {
        let reason = reason.or((status == 403 && subscription).then_some("http_403"));
        return (response, reason, false);
    }
    let (response, peeked) = peek_error_body(response, idle_timeout).await;
    // One reading of the whole bounded error tree decides, whichever layer
    // (`error`, `detail`, `response`, `cause`, JSON inside a message) says
    // what.
    let reading = peeked.as_deref().map(read_error_body);
    let signals = reading.as_ref().map(|r| r.signals).unwrap_or_default();
    // The vendor's account ruling is about the member, never the content.
    if subscription && signals.disabled_words {
        return (response, Some("account_disabled"), false);
    }
    // The vendor's safety filter refused what the request says: every
    // member would be refused it alike, so nobody fails over or rests.
    if signals.is_content_refusal() {
        return (response, None, false);
    }
    // A validation message may mention an exceeded context or thinking
    // budget. An explicit parameter error, or context-window wording, stays
    // with the client unless an explicit member failure (quota, billing,
    // account, rate limit, outage) says otherwise at any layer.
    if matches!(status, 400 | 402 | 409 | 422)
        && !signals.member()
        && (signals.param_validation || signals.context_words)
    {
        return (response, None, false);
    }
    let quota = signals.quota_exhausted || signals.quota_words;
    let payment_402 =
        status == 402 && (signals.billing_failure || (subscription && signals.billing_words));
    let result = if quota || payment_402 || subscription && signals.plan_words {
        Some("quota_exhausted")
    } else if subscription && status == 403 {
        Some("http_403")
    } else {
        None
    };
    let model_scoped = result == Some("quota_exhausted")
        && model.is_some_and(|name| {
            reading
                .as_ref()
                .is_some_and(|r| r.names_pool_or_model(name))
        });
    (response, result, model_scoped)
}

/// The vendor turned the subscription account itself off: ChatGPT's
/// deactivated workspace, Claude's disabled organization or account on hold,
/// Google's Terms-of-Service suspension, or a plain inactive account. The
/// wording follows yetone/magpie's `claudeOffWords`, `googleToS` and
/// `accountInactive`; none of it says anything about the request.
pub fn account_disabled(text: &str) -> bool {
    const WORDS: [&str; 10] = [
        "deactivated_workspace",
        "account_deactivated",
        "account has been deactivated",
        "this organization has been disabled",
        "organization has disabled claude subscription access",
        "oauth authentication is currently not allowed for this organization",
        "account is on hold",
        "disabled in this account for violation of terms of service",
        "account_inactive",
        "account is not active",
    ];
    WORDS.iter().any(|w| text.contains(w))
}

/// A subscription refusing for its plan's allowance rather than the request:
/// Codex's `usage_limit_reached` / `usage_not_included`, or a usage limit
/// said in words.
pub fn plan_exhausted(text: &str) -> bool {
    const WORDS: [&str; 5] = [
        "usage_limit_reached",
        "usage_not_included",
        "usage limit has been reached",
        "reached your usage limit",
        "hit your usage limit",
    ];
    WORDS.iter().any(|w| text.contains(w))
}

/// A 402's words that say the account must pay: "payment required", an
/// expired subscription, a billing problem or limit. `billing` alone is not
/// enough: a field such as `billing_address` is named by a parameter error.
fn billing_words(text: &str) -> bool {
    static BILLING: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"\bpayment (?:is )?required\b|\bsubscription (?:has )?expired\b",
            r"|\b(?:billing|payment)s? (?:is |was |has )?(?:required|failed|declined|overdue|past due",
            r"|issue|problem|error|hold|suspended|limit reached)\b",
            r"|\bbilling (?:hard |soft )?limit\b|\bupdate your (?:billing|payment)\b",
            r"|\boutstanding (?:balance|invoice)\b",
        ))
        .expect("static regex")
    });
    BILLING.is_match(text)
}

/// One object of a bounded error tree: its own code, status and type, a
/// typed parameter, and its message, as every classifier reads them.
struct ErrorNode<'a> {
    value: &'a Value,
    codes: Vec<&'a str>,
    types: Vec<&'a str>,
    has_typed_param: bool,
    messages: Vec<&'a str>,
}

impl<'a> ErrorNode<'a> {
    fn all_codes(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.codes.iter().chain(self.types.iter()).copied()
    }

    fn of(value: &'a Value) -> Self {
        let mut node = ErrorNode {
            value,
            codes: Vec::new(),
            types: Vec::new(),
            has_typed_param: false,
            messages: Vec::new(),
        };
        let Some(obj) = value.as_object() else {
            return node;
        };
        for key in ["code", "status"] {
            if let Some(s) = obj.get(key).and_then(Value::as_str) {
                push_unique(&mut node.codes, s);
            }
        }
        if let Some(t) = obj.get("type").and_then(Value::as_str) {
            push_unique(&mut node.types, t);
            node.has_typed_param = t == "invalid_request_error"
                && obj
                    .get("param")
                    .and_then(Value::as_str)
                    .is_some_and(|p| !p.trim().is_empty());
        }
        if let Some(m) = obj.get("message").and_then(Value::as_str) {
            push_unique(&mut node.messages, m);
        }
        // A bare string under `error` or `detail` is that error's message.
        for key in ["error", "detail"] {
            if let Some(m) = obj.get(key).and_then(Value::as_str) {
                push_unique(&mut node.messages, m);
            }
        }
        node
    }
}

fn push_unique<'a>(out: &mut Vec<&'a str>, s: &'a str) {
    let trimmed = s.trim();
    if !trimmed.is_empty() && !out.contains(&s) {
        out.push(s);
    }
}

/// The keys an error nests another error under. Each is walked the same
/// way at every level, so `detail.error`, `response.error`, `cause.detail.error`
/// and `detail.cause.error` all read alike.
const ERROR_CONTAINERS: [&str; 4] = ["error", "detail", "response", "cause"];

/// How deep a bounded error tree is walked, counting each container key,
/// array and JSON object embedded in a message as one level.
const MAX_ERROR_DEPTH: u8 = 6;

/// How many objects of one error tree are read at most, and how many items
/// of one array or JSON objects of one message.
const MAX_ERROR_NODES: usize = 64;
const MAX_ERROR_FANOUT: usize = 16;

/// Visits every object of a bounded error tree: the value, each error
/// container under it, array items and JSON objects a message carries as
/// text, within `MAX_ERROR_DEPTH`, `MAX_ERROR_NODES` and
/// `MAX_ERROR_FANOUT`.
fn walk_error_tree(value: &Value, visit: &mut impl FnMut(&ErrorNode<'_>)) {
    fn go(value: &Value, depth: u8, budget: &mut usize, visit: &mut impl FnMut(&ErrorNode<'_>)) {
        if depth > MAX_ERROR_DEPTH || *budget == 0 {
            return;
        }
        if let Value::Array(items) = value {
            for item in items.iter().take(MAX_ERROR_FANOUT) {
                go(item, depth + 1, budget, visit);
            }
            return;
        }
        let Some(obj) = value.as_object() else {
            return;
        };
        *budget -= 1;
        let node = ErrorNode::of(value);
        visit(&node);
        for key in ERROR_CONTAINERS {
            if let Some(child) = obj.get(key).filter(|v| v.is_object() || v.is_array()) {
                go(child, depth + 1, budget, visit);
            }
        }
        for message in &node.messages {
            for inner in embedded_objects(message) {
                go(&inner, depth + 1, budget, visit);
            }
        }
    }
    let mut budget = MAX_ERROR_NODES;
    go(value, 0, &mut budget, visit);
}

/// The JSON objects a relay carries in an error message's text, each read
/// from its own `{` to its own end, so words after it (`[trace 7]`) don't
/// hide it.
fn embedded_objects(message: &str) -> Vec<Value> {
    let mut found = Vec::new();
    let mut from = 0;
    for _ in 0..MAX_ERROR_FANOUT {
        let Some(at) = message.get(from..).and_then(|rest| rest.find('{')) else {
            break;
        };
        let at = from + at;
        let mut values = serde_json::Deserializer::from_str(&message[at..]).into_iter::<Value>();
        match values.next() {
            Some(Ok(inner)) if inner.is_object() => {
                found.push(inner);
                from = at + values.byte_offset().max(1);
            }
            _ => from = at + 1,
        }
    }
    found
}

/// Service/infrastructure outage codes: never content refusals and never
/// account-quota codes even when prefixed with `content_policy_` or
/// `moderation_`.
fn is_service_fault_code(lower: &str) -> bool {
    const FAULT_WORDS: [&str; 14] = [
        "unavailable",
        "timeout",
        "timed_out",
        "backend_failure",
        "backend_error",
        "service_error",
        "service_failure",
        "system_error",
        "internal_error",
        "gateway_error",
        "upstream_error",
        "overload",
        "failed_to_respond",
        "temporarily_failed",
    ];
    FAULT_WORDS.iter().any(|w| lower.contains(w))
        || lower.contains("_service_")
        || matches!(
            lower,
            "service_unavailable"
                | "internal_error"
                | "internal_server_error"
                | "overloaded"
                | "overloaded_error"
                | "server_is_overloaded"
                | "timeout"
                | "gateway_timeout"
                | "upstream_error"
                | "bad_gateway"
        )
}

/// Structured request-parameter or context-size error codes (such as
/// `invalid_budget_tokens`, `invalid_parameter`, `unsupported_parameter`,
/// `context_length_exceeded`): always the caller's request, never the
/// account's quota.
fn is_param_error_code(lower: &str) -> bool {
    matches!(
        lower,
        "invalid_parameter"
            | "unsupported_parameter"
            | "missing_parameter"
            | "unknown_parameter"
            | "context_length_exceeded"
            | "context_budget_exceeded"
            | "max_tokens_exceeded"
    ) || lower.starts_with("context_")
        || (lower.starts_with("invalid_")
            && (lower.ends_with("_tokens")
                || lower.ends_with("_param")
                || lower.ends_with("_parameter")
                || lower.ends_with("_parameters")
                || lower.ends_with("_budget")
                || lower.contains("_param_")
                || lower.contains("_budget_")))
        || (lower.starts_with("unsupported_")
            && (lower.contains("param") || lower.ends_with("_tokens")))
}

/// Message-level parameter constraint wording (such as
/// `thinking.budget_tokens must be less than max_tokens`) that talks about
/// request token parameters rather than account billing/quota.
fn param_constraint_message(text: &str) -> bool {
    static CONSTRAINT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"\b(?:budget_tokens|max_tokens|thinking\.budget_tokens",
            r"|max_completion_tokens|max_output_tokens)\b",
            r".{0,48}\b(?:must be|cannot exceed|exceeds?|greater than|less than|too large|too small|invalid)\b",
            r"|\bthinking budget (?:exceeded|must be|cannot exceed)\b",
        ))
        .expect("static regex")
    });
    CONSTRAINT.is_match(text)
}

/// The JSON values of a bounded error body: the body itself, or each `data:`
/// frame of an error event stream.
fn error_values(body: &[u8]) -> Vec<Value> {
    if let Ok(value) = serde_json::from_slice::<Value>(body) {
        return vec![value];
    }
    let Ok(text) = std::str::from_utf8(body) else {
        return Vec::new();
    };
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    normalized
        .split("\n\n")
        .filter_map(|frame| {
            crate::bridge::extract_sse_data(frame.as_bytes())
                .and_then(|data| serde_json::from_str::<Value>(&data).ok())
        })
        .collect()
}

/// An explicit parameter or request-size error anywhere in a bounded body.
#[cfg(test)]
fn validation_error(body: &[u8]) -> bool {
    body_signals(body).param_validation
}

/// A request past the model's context window, said in words. Checked before
/// allowance keywords, as "context budget exceeded" is about the request's
/// size, not the account's plan (yetone/magpie `streamStatus`, #1944).
fn context_overflow(text: &str) -> bool {
    const WORDS: [&str; 9] = [
        "context_length_exceeded",
        "context length",
        "context window",
        "context budget",
        "maximum context",
        "context limit",
        "prompt is too long",
        "input is too long",
        "too many tokens in the prompt",
    ];
    WORDS.iter().any(|w| text.contains(w))
}

/// Codes and types a vendor's safety filter refuses a request's content
/// with, after yetone/magpie's `filterReasons` (fallback.go): Factory's
/// `content_policy_rejected`, OpenAI's `content_policy_violation` and
/// `moderation_blocked`, Azure's `content_filter`, Gemini's block reasons,
/// DashScope's `DataInspectionFailed`, InternLM's and StepFun's filters.
const REFUSAL_CODES: [&str; 28] = [
    "refusal",
    "safety_refusal",
    "safeguards",
    "content_filter",
    "content-filter",
    "content_filtered",
    "content_policy_violation",
    "content_policy_rejected",
    "content_policy_blocked",
    "content_policy_refused",
    "content_policy_flagged",
    "moderation_blocked",
    "content_check_rejected",
    "content_check_error",
    "censorship_blocked",
    "sensitive",
    "data_inspection_failed",
    "DataInspectionFailed",
    "SAFETY",
    "PROHIBITED_CONTENT",
    "BLOCKLIST",
    "SPII",
    "IMAGE_SAFETY",
    "IMAGE_PROHIBITED_CONTENT",
    "IMAGE_RECITATION",
    "RECITATION",
    "JAILBREAK",
    "responsible_ai_policy_violation",
];

/// Safety and content policy codes of the `<word>_policy` form (OpenAI's
/// `cyber_policy`, `bio_policy`). Only these: `billing_policy`,
/// `organization_policy`, `quota_policy`, `payment_policy` and
/// `account_policy` speak of the account, not the request's content.
const POLICY_CODES: [&str; 16] = [
    "content_policy",
    "cyber_policy",
    "bio_policy",
    "safety_policy",
    "moderation_policy",
    "usage_policy",
    "acceptable_use_policy",
    "harm_policy",
    "violence_policy",
    "sexual_policy",
    "hate_policy",
    "self_harm_policy",
    "csam_policy",
    "child_safety_policy",
    "weapons_policy",
    "chemical_policy",
];

/// Semantic-family content refusal codes: accepts safety/moderation/content
/// policy codes (including synonyms like `content_policy_denied`) while
/// uniformly excluding infrastructure outages (`*_unavailable`, `*_timeout`,
/// `*_service_*`, `*_error`), parameter codes, and account/billing/quota/
/// organization codes.
fn refusal_code(code: &str) -> bool {
    let code = code.trim();
    if code.is_empty() {
        return false;
    }
    let lower = code.to_ascii_lowercase();
    if is_service_fault_code(&lower)
        || is_param_error_code(&lower)
        || account_code(&lower)
        || lower.contains("billing")
        || lower.contains("quota")
        || lower.contains("payment")
        || lower.contains("account")
        || lower.contains("organization")
        || rate_limit_code(&lower)
    {
        return false;
    }
    let not_infra_suffix = !lower.ends_with("_error");
    REFUSAL_CODES.iter().any(|c| c.eq_ignore_ascii_case(code))
        || code.ends_with("SensitiveContentDetected")
        || POLICY_CODES.contains(&lower.as_str())
        || (not_infra_suffix
            && (lower.starts_with("content_policy")
                || lower.starts_with("content_filter")
                || lower.starts_with("usage_policy")
                || lower.starts_with("safety_policy")
                || lower.starts_with("moderation_")))
}

/// Semantic-family account quota/credit/balance/budget exhaustion codes
/// (e.g. `quota_exhausted`, `monthly_quota_exceeded`, `insufficient_credits`,
/// `budget_exceeded`). Excludes service outages, parameter codes such as
/// `invalid_budget_tokens` or `context_*`, and policy codes (`*_policy*`)
/// which keep their HTTP status reason on 403.
fn quota_code(code: &str) -> bool {
    let lower = code.trim().to_ascii_lowercase();
    if lower.is_empty()
        || is_service_fault_code(&lower)
        || is_param_error_code(&lower)
        || lower.ends_with("_policy")
        || lower.contains("_policy_")
    {
        return false;
    }
    let has_allowance_noun = lower.contains("quota")
        || lower.contains("credit")
        || lower.contains("balance")
        || lower.contains("budget")
        || lower.contains("spend_limit")
        || lower.contains("usage_limit")
        || lower.contains("billing_hard_limit")
        || lower.contains("billing_limit");
    let has_exhaustion_verb = lower.contains("exhaust")
        || lower.contains("exceed")
        || lower.contains("insufficient")
        || lower.contains("depleted")
        || lower.contains("reached")
        || lower.contains("too_low")
        || lower.contains("not_included")
        || lower.contains("over_limit");
    (has_allowance_noun && has_exhaustion_verb)
        || matches!(
            lower.as_str(),
            "usage_limit_reached" | "usage_not_included" | "resource_exhausted"
        )
}

/// Explicit billing, payment or subscription-expiry codes (such as
/// `payment_required` on 402): always account-level failures, never
/// content refusals; drive failover on 402 while keeping `http_403` on 403.
fn billing_payment_code(code: &str) -> bool {
    let lower = code.trim().to_ascii_lowercase();
    if lower.is_empty() || is_service_fault_code(&lower) || is_param_error_code(&lower) {
        return false;
    }
    lower.starts_with("billing_")
        || lower.starts_with("payment_")
        || lower.starts_with("subscription_")
        || matches!(
            lower.as_str(),
            "payment_required" | "subscription_expired" | "plan_expired"
        )
}

/// An explicit quota, billing, payment, account or organization code. It
/// rules on the member and outranks any safety word a message quotes or a
/// secondary field carries.
fn account_code(code: &str) -> bool {
    let lower = code.trim().to_ascii_lowercase();
    if lower.is_empty() || is_service_fault_code(&lower) || is_param_error_code(&lower) {
        return false;
    }
    quota_code(&lower)
        || billing_payment_code(&lower)
        || [
            "account_",
            "organization_",
            "quota_",
            "insufficient_",
            "credit_",
            "balance_",
        ]
        .iter()
        .any(|p| lower.starts_with(p))
        || matches!(
            lower.as_str(),
            "deactivated_workspace" | "usage_policy_quota"
        )
}

/// A bounded error body with an explicit quota/credit/balance exhaustion
/// code at any layer.
#[cfg(test)]
fn structured_quota(body: &[u8]) -> bool {
    body_signals(body).quota_exhausted
}

/// Splits a message into sentences on sentence-ending punctuation without
/// breaking URLs (`anthropic.com/legal/aup`) or dotted identifiers
/// (`thinking.budget_tokens`).
fn split_sentences(text: &str) -> Vec<&str> {
    let mut sentences = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        let is_break = matches!(ch, '!' | '?' | '。' | '！' | '？' | ';' | '；' | '\n')
            || (ch == '.'
                && chars.peek().is_none_or(|&(_, next)| {
                    next.is_whitespace() || matches!(next, ')' | ']' | '"' | '\'')
                }));
        if is_break {
            let part = text[start..idx].trim();
            if !part.is_empty() {
                sentences.push(part);
            }
            start = idx + ch.len_utf8();
        }
    }
    let tail = text[start..].trim();
    if !tail.is_empty() {
        sentences.push(tail);
    }
    sentences
}

/// True only when a whole sentence is a pure no-charge reassurance (e.g.
/// "No credits were charged to your account", "No charges were applied to
/// your account") with no causal or account-fault clause ("because your
/// account was suspended ...").
fn is_no_charge_disclaimer(sentence: &str) -> bool {
    static CAUSAL_OR_FAULT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"\b(?:because|due to|since|after|suspended?|disabled?|banned|terminated",
            r"|deactivat\w*|revoked|expired|on hold|inactive|not active|no access",
            r"|disallow\w*|insufficient|exhaust\w*|exceed\w*|remaining|left|out of",
            r"|update your payment|payment method)\b",
            r"|因为|由于|封禁|停用|冻结|欠费|过期|核验",
        ))
        .expect("static regex")
    });
    static NO_CHARGE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"\b(?:no (?:credits?|tokens?|charges?|fees?|billing) ",
            r"(?:were|was|have been|has been|will be) ",
            r"(?:charged|billed|deducted|applied|made|incurred|used)",
            r"|you (?:were|will) not (?:be )?(?:charged|billed|deducted)",
            r"|not (?:be )?(?:charged|billed|deducted)(?: to your (?:account|organization|workspace))?",
            r"|(?:your )?(?:account|organization|workspace) ",
            r"(?:was|were|will) not (?:be )?(?:charged|billed|deducted))\b",
        ))
        .expect("static regex")
    });
    !CAUSAL_OR_FAULT.is_match(sentence) && NO_CHARGE.is_match(sentence)
}

/// Removes no-charge disclaimer clauses so both account-ruling and
/// content-refusal classifiers read the exact same cleaned sentences. Only
/// the disclaimer clause goes: "Claude safeguards flagged this message, no
/// credits were charged to your account" keeps its refusal, and a clause
/// giving a cause ("because your account was suspended") is never one.
fn cleaned_sentences(message: &str) -> Vec<String> {
    let lower = message.trim().to_lowercase();
    split_sentences(&lower)
        .into_iter()
        .filter_map(|sentence| {
            let kept: Vec<&str> = sentence
                .split([',', '，', '、'])
                .map(str::trim)
                .filter(|clause| !clause.is_empty() && !is_no_charge_disclaimer(clause))
                .collect();
            (!kept.is_empty()).then(|| kept.join(", "))
        })
        .collect()
}

/// A message that speaks of an account, organization, identity, business
/// credential or key being turned off, suspended, expired, unpaid or
/// failing entity review. Evaluated per cleaned sentence so a bare mention
/// ("Contact your organization administrator") or stripped disclaimer never
/// masks a real content refusal, while an actual suspension ("No credits
/// were charged because your account was suspended for
/// content_policy_violation") always outranks content refusal.
fn account_ruling_sentences(sentences: &[String]) -> bool {
    static NOUN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"\b(?:account|organization|api[ _-]?key|workspace|subscription|merchant|tenant)s?\b",
            r"|账号|账户|企业|主体|资质|身份|实名|营业执照|商户|组织",
        ))
        .expect("static regex")
    });
    static STATE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"disabled|suspend|deactivat|banned|terminated|on hold|inactive|not active",
            r"|revoked|expired|billing|payment|quota|credit|balance|disallow|not allowed",
            r"|does not have access|no access|verif|kyc",
            r"|实名|认证|核验|审核(?:未|不)通过|封禁|停用|冻结|欠费|过期|营业执照",
        ))
        .expect("static regex")
    });
    sentences
        .iter()
        .any(|s| account_disabled(s) || (NOUN.is_match(s) && STATE.is_match(s)))
}

/// OpenAI's `invalid_prompt` held to its usage policy rather than
/// malformed (yetone/magpie `flaggedWords`).
fn flagged_words(sentences: &[String]) -> bool {
    sentences
        .iter()
        .any(|s| s.contains("flagged") || s.contains("usage polic"))
}

/// Anthropic's safeguards/AUP refusal and content filtering, OpenAI's
/// "rejected by the safety system", content-context high-risk refusal,
/// content/prompt policy violations and content moderation turning the
/// request away (yetone/magpie `moderationWords`), evaluated on cleaned
/// sentences after account rulings have already been excluded.
fn refusal_sentences(sentences: &[String]) -> bool {
    static MODERATION: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"\bmoderation[ _-]?(?:blocked|rejected|refused|flagged)\b",
            r"|\b(?:rejected|blocked|refused|flagged|filtered) (?:by|as a result of|due to) ",
            r"(?:the |our )?(?:safety|moderation|content) (?:system|filters?|polic(?:y|ies))\b",
            r"|\bmay contain (?:inappropriate content|sensitive information)\b",
            r"|(?:内容安全|内容|文本|图片|图像|音频|视频|输入|输出|提示词|对话)审核(?:未|不)通过",
            r"|(?:涉嫌|包含|含有)(?:违规|敏感)内容",
        ))
        .expect("static regex")
    });
    static POLICY_VIOLATION: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"\b(?:prompt|request|message|content|input|output) ",
            r"(?:violates?|breach(?:es)?|was (?:blocked|rejected|denied|refused|flagged) (?:by|under|for)) ",
            r"(?:the |our )?(?:content|usage|safety|acceptable use|moderation) polic(?:y|ies)\b",
        ))
        .expect("static regex")
    });
    static HIGH_RISK_CONTENT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"\b(?:request|prompt|message|content|input|output) was rejected because it was considered high risk\b",
        )
        .expect("static regex")
    });
    static PAYMENT_RISK: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"\b(?:payment|billing|card|charge|transaction|invoice|checkout|purchase|payout|fraud)s?\b",
        )
        .expect("static regex")
    });
    let joined = sentences.join(". ");
    if joined.is_empty() {
        return false;
    }
    let has_payment_risk = PAYMENT_RISK.is_match(&joined);
    sentences.iter().any(|s| {
        s.contains("safeguards flagged this message")
            || s.contains("anthropic.com/legal/aup")
            || s.contains("request was refused by anthropic")
            || s.trim_end_matches('.')
                .ends_with("output blocked by content filtering policy")
            || s.contains("rejected by the safety system")
            || s.contains("rejected as a result of our safety system")
            || (HIGH_RISK_CONTENT.is_match(s) && !has_payment_risk)
            || POLICY_VIOLATION.is_match(s)
            || s.contains("content_policy_violation")
            || s.contains("content_policy_rejected")
            || s.contains("content_policy_denied")
            || MODERATION.is_match(s)
    })
}

/// Gemini's refusal in a reply or error body: `promptFeedback.blockReason`
/// or a candidate's `finishReason` naming its safety filter.
fn gemini_blocked(value: &Value) -> bool {
    let check = |obj: &Value| {
        obj["promptFeedback"]["blockReason"]
            .as_str()
            .is_some_and(refusal_code)
            || obj["candidates"].as_array().is_some_and(|candidates| {
                candidates
                    .iter()
                    .take(16)
                    .any(|c| c["finishReason"].as_str().is_some_and(refusal_code))
            })
    };
    check(value)
        || value.get("response").is_some_and(check)
        || value.get("error").is_some_and(check)
        || value.get("detail").is_some_and(check)
}

/// Generic relay wrapper codes: they say a relay carried an error, not what
/// went wrong, so the wrapped error decides.
fn wrapper_code(lower: &str) -> bool {
    matches!(
        lower,
        "upstream_error" | "bad_gateway" | "gateway_error" | "relay" | "proxy_error"
    )
}

/// Explicit rate-limit codes and types: the member is busy, whatever the
/// message goes on to quote.
fn rate_limit_code(lower: &str) -> bool {
    lower.contains("rate_limit")
        || lower.contains("ratelimit")
        || lower.contains("rate-limit")
        || lower.contains("too_many_requests")
        || lower.contains("throttl")
        || lower == "resource_exhausted"
}

/// A sentence saying the vendor's own service failed, not that it refused
/// the content ("Moderation backend unavailable", "service timed out").
fn service_fault_sentences(sentences: &[String]) -> bool {
    static FAULT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"\b(?:service|backend|server|system|moderation|classifier|filter)s? ",
            r"(?:is |was |are |has |have )?(?:temporarily |currently )?",
            r"(?:unavailable|down|overloaded|timed out|failed to respond|not responding)\b",
        ))
        .expect("static regex")
    });
    sentences.iter().any(|s| FAULT.is_match(s))
}

/// Quota or budget said in words: "Monthly quota exhausted", "Budget has
/// been exceeded". Weaker than an explicit code: a parameter error saying
/// "thinking budget exceeded max_tokens" keeps its request at fault.
fn quota_words(text: &str) -> bool {
    if text.contains("third-party usage limit reached")
        || text.contains("third-party usage limit exceeded")
    {
        return true;
    }
    (text.contains("budget") || text.contains("quota"))
        && [
            "exhaust",
            "exceed",
            "insufficient",
            "depleted",
            "reached",
            "used up",
            "no remaining",
        ]
        .iter()
        .any(|w| text.contains(w))
}

/// What a whole bounded error tree says, gathered before any decision so
/// that which layer wraps which never changes the verdict. The first five
/// fields are explicit member failures; they outrank an explicit parameter
/// error, which outranks a content refusal. The `*_words` fields are
/// looser wording the route classifier weighs after those.
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ErrorSignals {
    /// An account, organization, workspace or key ruling: its code
    /// (`account_disabled`, `organization_policy_disabled`) or its words
    /// ("your account was suspended").
    pub account_disabled: bool,
    /// An explicit rate-limit code (`rate_limit_exceeded`, `throttled`).
    pub rate_limited: bool,
    /// An explicit quota, credit or budget exhaustion code.
    pub quota_exhausted: bool,
    /// An explicit billing, payment or subscription code.
    pub billing_failure: bool,
    /// The vendor's own service failing (`moderation_backend_failure`,
    /// "service temporarily unavailable").
    pub service_outage: bool,
    /// An explicit parameter or request-size error.
    pub param_validation: bool,
    /// The vendor's safety filter refused the request's content.
    pub content_refusal: bool,
    /// yetone/magpie's account-off wording (`account_disabled`).
    pub disabled_words: bool,
    /// Quota or budget exhaustion in words.
    pub quota_words: bool,
    /// A plan's usage limit in words (`plan_exhausted`).
    pub plan_words: bool,
    /// A 402's billing wording (`billing_words`).
    pub billing_words: bool,
    /// A request past the context window in words (`context_overflow`).
    pub context_words: bool,
    /// A Claude `rate_limit_error` at some layer with no code and words
    /// that name no shared window or allowance: one model's limit.
    pub claude_model_rate: bool,
    /// A `rate_limit_error` at some layer that names a shared window, an
    /// allowance or a code: the whole account's limit.
    pub claude_shared_rate: bool,
}

impl ErrorSignals {
    /// An explicit member failure at any layer.
    pub fn member(&self) -> bool {
        self.account_disabled
            || self.rate_limited
            || self.quota_exhausted
            || self.billing_failure
            || self.service_outage
            || self.disabled_words
    }

    /// An explicit failure of the whole account at any layer: its ruling,
    /// quota, billing or plan. It outranks a plain per-model rate limit.
    pub fn account_wide(&self) -> bool {
        self.account_disabled
            || self.quota_exhausted
            || self.billing_failure
            || self.disabled_words
            || self.plan_words
            || self.claude_shared_rate
    }

    /// The one priority order: member failure, then parameter error, then
    /// content refusal.
    pub fn is_content_refusal(&self) -> bool {
        self.content_refusal && !self.member() && !self.param_validation
    }

    fn request_error(&self) -> bool {
        !self.member() && (self.content_refusal || self.param_validation || self.context_words)
    }

    /// Wording signals read from an error's text, JSON or not.
    fn read_words(&mut self, text: &str) {
        self.disabled_words |= account_disabled(text);
        self.quota_words |= quota_words(text);
        self.plan_words |= plan_exhausted(text);
        self.billing_words |= billing_words(text);
        self.context_words |= context_overflow(text);
    }

    fn read_codes(&mut self, node: &ErrorNode<'_>) -> bool {
        let mut node_has_quota = false;
        for code in node.all_codes() {
            let lower = code.trim().to_ascii_lowercase();
            if lower.is_empty() {
                continue;
            }
            if quota_code(&lower) {
                self.quota_exhausted = true;
                node_has_quota = true;
            } else if billing_payment_code(&lower) {
                self.billing_failure = true;
            } else if account_code(&lower) {
                self.account_disabled = true;
            }
            self.rate_limited |= rate_limit_code(&lower);
            self.service_outage |= is_service_fault_code(&lower) && !wrapper_code(&lower);
            self.param_validation |= is_param_error_code(&lower);
            self.content_refusal |= refusal_code(code);
        }
        self.param_validation |= node.has_typed_param;
        node_has_quota
    }

    fn read_messages(&mut self, node: &ErrorNode<'_>, node_has_quota: bool) {
        let has_invalid_prompt = node.all_codes().any(|c| c == "invalid_prompt");
        for message in &node.messages {
            let cleaned = cleaned_sentences(message);
            self.account_disabled |= account_ruling_sentences(&cleaned);
            self.service_outage |= service_fault_sentences(&cleaned);
            self.content_refusal |=
                refusal_sentences(&cleaned) || (has_invalid_prompt && flagged_words(&cleaned));
            self.param_validation |=
                !node_has_quota && param_constraint_message(&message.to_lowercase());
        }
        self.content_refusal |= gemini_blocked(node.value);
        if node.types.contains(&"rate_limit_error") {
            let coded = node.value.get("code").is_some_and(|c| !c.is_null());
            let message = node
                .value
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !coded && !message.trim().is_empty() && !shared_rate_words(message) {
                self.claude_model_rate = true;
            } else {
                self.claude_shared_rate = true;
            }
        }
        let text = node
            .all_codes()
            .chain(node.messages.iter().copied())
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        self.read_words(&text);
    }
}

/// Only an explicit error envelope can override a normal output field.
/// Inspect the already decoded JSON, with the same tree bounds as HTTP errors.
pub(crate) fn wrapped_error_status(value: &Value) -> Option<axum::http::StatusCode> {
    use axum::http::StatusCode;
    let explicit = value.get("type").and_then(Value::as_str) == Some("error");
    if !explicit {
        let error = value.get("error")?;
        if !(error.is_object() || error.as_str().is_some_and(|s| !s.trim().is_empty()))
            || ["choices", "content", "output", "candidates", "data"]
                .iter()
                .any(|field| value.get(*field).is_some_and(|v| !v.is_null()))
        {
            return None;
        }
    }
    // Prefer structured evidence across the whole envelope. A generic
    // invalid_request_error needs no param, but a nested member code wins.
    let mut codes = ErrorSignals::default();
    let mut words = ErrorSignals::default();
    walk_error_tree(value, &mut |node| {
        let has_quota = codes.read_codes(node);
        codes.param_validation |= node.all_codes().any(|code| {
            matches!(
                code.trim().to_ascii_lowercase().as_str(),
                "invalid_request_error"
                    | "invalid_request"
                    | "invalid_value"
                    | "invalid_argument"
                    | "invalid_type"
                    | "missing_required_parameter"
                    | "unsupported_value"
            )
        });
        words.read_messages(node, has_quota);
    });
    Some(
        if !codes.member() && (codes.request_error() || words.request_error()) {
            StatusCode::BAD_REQUEST
        } else {
            StatusCode::BAD_GATEWAY
        },
    )
}

/// Everything the gateway decides from a bounded error body, read in one
/// walk of its tree: the signals, and the lowercased words of every layer
/// (the raw text for a body that is not one JSON value).
pub(crate) struct ErrorReading {
    pub signals: ErrorSignals,
    text: String,
}

/// Reads a bounded error body once: every layer of its JSON, or of each
/// SSE error frame, and for a body that is not one JSON value the wording
/// of its raw text too.
pub(crate) fn read_error_body(body: &[u8]) -> ErrorReading {
    let mut signals = ErrorSignals::default();
    let mut words: Vec<String> = Vec::new();
    let whole = serde_json::from_slice::<Value>(body).ok();
    let values = match whole {
        Some(value) => vec![value],
        None => error_values(body),
    };
    let json = serde_json::from_slice::<serde::de::IgnoredAny>(body).is_ok();
    for value in &values {
        walk_error_tree(value, &mut |node| {
            let has_quota = signals.read_codes(node);
            signals.read_messages(node, has_quota);
            if json {
                for w in node.all_codes().chain(node.messages.iter().copied()) {
                    if !words.iter().any(|seen| seen == w) {
                        words.push(w.to_owned());
                    }
                }
            }
        });
    }
    let text = if json {
        words.join(" ").to_lowercase()
    } else {
        let raw = String::from_utf8_lossy(body).to_lowercase();
        signals.read_words(&raw);
        raw
    };
    ErrorReading { signals, text }
}

impl ErrorReading {
    /// The refusal is about one model's quota pool or names the requested
    /// model as a whole id (see `model_scoped_limit`).
    pub fn names_pool_or_model(&self, model: &str) -> bool {
        static POOL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(concat!(
                r"\b(?:individual|third-party) quota reached\b",
                r"|\bthird-party usage limit (?:reached|exceeded)\b",
                r"|\bexhausted your capacity on this model\b",
                r"|\bantigravity quota (?:or rate limit )?reached\b",
                r"|\bantigravity rate limited\b",
            ))
            .expect("static regex")
        });
        if POOL.is_match(&self.text) {
            return true;
        }
        let model = model.trim().to_lowercase();
        if model.is_empty() {
            return false;
        }
        names_model(&self.text, &model)
            || model
                .rsplit_once('/')
                .is_some_and(|(_, bare)| !bare.is_empty() && names_model(&self.text, bare))
    }

    /// Whether a 429 rests only `model` rather than the whole account.
    ///
    /// A refusal naming the model or its pool is the model's. Otherwise an
    /// explicit account-wide failure at any layer (quota, billing, account
    /// ruling, plan, a shared Claude window) rests the account, over any
    /// plain rate limit beside it. Only then does a Claude subscription's
    /// plain `rate_limit_error`, at any layer, rest just the model.
    pub fn rate_limit_scoped_to_model(
        &self,
        model: &str,
        claude: bool,
        headers: &reqwest::header::HeaderMap,
    ) -> bool {
        if self.names_pool_or_model(model) {
            return true;
        }
        if self.signals.account_wide() {
            return false;
        }
        claude && !shared_rate_claim(headers) && self.signals.claude_model_rate
    }
}

/// Signals of a bounded error body (see `read_error_body`).
pub(crate) fn body_signals(body: &[u8]) -> ErrorSignals {
    read_error_body(body).signals
}

/// The vendor's safety filter refused the request's content (yetone/magpie
/// `policyRefusal`): not the account at fault, so no member fails over or
/// rests for it, and the client gets the vendor's answer as is.
///
/// One priority order decides, whichever layer says what: an explicit
/// member failure (account, rate limit, quota, billing, service outage)
/// first, then an explicit parameter error, and only then a content refusal.
#[cfg(test)]
pub fn content_refusal(body: &[u8]) -> bool {
    body_signals(body).is_content_refusal()
}

/// Lowercased error words of a small JSON (or plain-text) error body: the
/// codes, types and messages of every layer the classifiers read.
#[cfg(test)]
pub fn error_text(buf: &[u8]) -> String {
    read_error_body(buf).text
}

pub(crate) const MAX_ERROR_PEEK_BYTES: usize = 64 * 1024;

/// How long a 429's bounded body may take to arrive before the gateway
/// decides from its status alone. The gateway reads it once and decides
/// cooldown and failover from that one reading.
pub(crate) const RATE_LIMIT_PROBE: std::time::Duration = std::time::Duration::from_secs(1);

/// Reads up to 64 KiB of a bounded, non-streaming error body and returns a
/// response that replays the same bytes. The body is `Some` only when it
/// ended within the limit and the probe deadline.
pub async fn peek_error_body(
    mut response: Response,
    idle_timeout: std::time::Duration,
) -> (Response, Option<Vec<u8>>) {
    // Inspect decoded quota errors, then replay the same bytes if the caller
    // needs to forward the response. A failed decoder must reach the normal
    // upstream error path instead of becoming a successful, truncated body.
    let Ok(decoding) = crate::decompress::prepare(response.headers_mut(), false, false) else {
        return (response, None);
    };
    let rate_limited = response.status() == axum::http::StatusCode::TOO_MANY_REQUESTS;
    let mut rebuilt = axum::http::Response::builder()
        .status(response.status())
        .version(response.version());
    *rebuilt.headers_mut().unwrap() = response.headers().clone();
    use futures_util::StreamExt;
    let mut stream = Box::pin(decoding.stream(
        response,
        idle_timeout,
        Some(crate::decompress::MAX_ERROR_DECOMPRESSED_BYTES),
    ));
    // A 429 already tells us to try the next eligible target. Its body
    // refines cooldown scope and may say the content was refused, which
    // keeps the request off every member. Bound that extra wait
    // independently of the idle timeout on a body we may still have to
    // forward intact; a body still arriving after it is read as a plain 429.
    let idle_timeout = if rate_limited {
        idle_timeout.min(RATE_LIMIT_PROBE)
    } else {
        idle_timeout
    };
    let mut buf = Vec::new();
    let mut complete = false;
    let mut error = None;
    let probe_deadline =
        tokio::time::Instant::now() + idle_timeout.min(std::time::Duration::from_secs(5));
    while buf.len() <= MAX_ERROR_PEEK_BYTES {
        match tokio::time::timeout_at(probe_deadline, stream.next()).await {
            Ok(Some(Ok(chunk))) => buf.extend_from_slice(&chunk),
            Ok(None) => {
                complete = true;
                break;
            }
            Ok(Some(Err(e))) => {
                error = Some(e);
                break;
            }
            Err(_) => break,
        }
    }
    let peeked = complete.then(|| buf.clone());
    let chunks = futures_util::stream::iter([Ok(axum::body::Bytes::from(buf))])
        .chain(futures_util::stream::iter(error.map(Err)))
        .chain(stream);
    (
        rebuilt
            .body(reqwest::Body::wrap_stream(chunks))
            .unwrap()
            .into(),
        peeked,
    )
}

/// A rate limit's words that name a window or allowance the whole Claude
/// account shares: 5-hour, weekly, overage, credits, quota, the account.
fn shared_rate_words(message: &str) -> bool {
    static SHARED: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"5.?hour|five.?hour|session|weekly|7.?day|seven.?day|usage limit|your limit",
            r"|organization|overage|extra usage|credit|balance|budget|billing|quota",
            r"|account|monthly|daily|spend|usage_limit|insufficient|[57] ?(?:小时|天)",
        ))
        .expect("static regex")
    });
    SHARED.is_match(&message.to_lowercase())
}

/// Anthropic's unified rate-limit claim naming a window the account shares.
fn shared_rate_claim(headers: &reqwest::header::HeaderMap) -> bool {
    headers
        .get("anthropic-ratelimit-unified-representative-claim")
        .is_some_and(|claim| {
            ["five_hour", "seven_day", "overage", "session", "weekly"]
                .iter()
                .any(|v| claim.as_bytes().eq_ignore_ascii_case(v.as_bytes()))
        })
}

/// Claude subscriptions can return a plain rate_limit_error for a single
/// model. Shared usage windows and balance failures still affect the account.
/// This inference does not apply to API keys or other OAuth providers. Reads
/// every layer of the body, as the 429 path does.
#[cfg(test)]
pub(crate) fn claude_model_rate(body: &[u8], headers: &reqwest::header::HeaderMap) -> bool {
    let reading = read_error_body(body);
    !reading.signals.account_wide()
        && !shared_rate_claim(headers)
        && reading.signals.claude_model_rate
}

/// Says a 429 refusal is about one model's quota pool rather than the whole
/// provider account, so only that provider+model should cool down.
///
/// Two kinds of wording count: Antigravity's per-pool quota notices (Google
/// counts Claude/GPT and Gemini quotas separately, so "individual quota
/// reached" leaves the account's other pools usable, yetone/magpie#11935),
/// and a refusal that names the requested model as a whole id. Anything else
/// (plain "rate limited", "insufficient balance") keeps the account-wide
/// cooldown.
#[cfg(test)]
pub fn model_scoped_limit(body: &[u8], model: &str) -> bool {
    read_error_body(body).names_pool_or_model(model)
}

/// `name` appears in `text` as a whole model id: not as the prefix of a longer
/// id (`gpt-4o` in `gpt-4o-mini`, `模型` in `模型/other` or `模型.新版`) and not
/// as a suffix. A sentence-ending `.` (before a space or the end), `。` or
/// `:` still ends the id.
fn names_model(text: &str, name: &str) -> bool {
    let id_byte = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.');
    // What may follow a `.` inside one id: a version or sub-id in any script.
    let id_char = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_');
    let Some(first) = name.chars().next() else {
        return false;
    };
    let bytes = text.as_bytes();
    let mut from = 0;
    while let Some(off) = text.get(from..).and_then(|rest| rest.find(name)) {
        let start = from + off;
        let end = start + name.len();
        // Step past the match's first character, not its first byte, so
        // the next search starts on a UTF-8 boundary and overlapping ids
        // still match.
        from = start + first.len_utf8();
        if start > 0 && (id_byte(bytes[start - 1]) || bytes[start - 1] == b'/') {
            continue;
        }
        // `end` is a char boundary: the match is a whole `name`.
        let mut after = text[end..].chars();
        let continues = match after.next() {
            // A path segment of the same composite id, as on the left.
            Some('/') => true,
            Some('.') => after.next().is_some_and(id_char),
            Some(c) => c.is_ascii() && id_byte(c as u8),
            None => false,
        };
        if continues {
            continue;
        }
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapped_errors_require_a_clear_envelope_and_respect_tree_priority() {
        use axum::http::StatusCode;
        use serde_json::json;
        for error in [
            json!(null),
            json!(false),
            json!(true),
            json!(" "),
            json!([]),
            json!(0),
        ] {
            assert_eq!(wrapped_error_status(&json!({"error":error})), None);
        }
        for field in ["choices", "content", "output", "candidates", "data"] {
            assert_eq!(
                wrapped_error_status(&json!({(field):[], "error":{"message":"metadata"}})),
                None
            );
        }
        for body in [
            json!({"type":"error","content":[]}),
            json!({"error":"overload"}),
            json!({"error":{"type":"invalid_request_error","code":"rate_limit_exceeded"}}),
            json!({"error":{"type":"overloaded_error","message":"context length exceeded"}}),
            json!({"error":{}}),
            json!({"error":{"code":"content_policy_violation","cause":{"code":"rate_limit_exceeded"}}}),
        ] {
            assert_eq!(
                wrapped_error_status(&body),
                Some(StatusCode::BAD_GATEWAY),
                "{body}"
            );
        }
        for body in [
            json!({"error":{"detail":{"code":"content_policy_violation"}}}),
            json!({"type":"error","error":{"type":"invalid_request_error","message":"bad param"}}),
            json!({"type":"error","code":"invalid_value","message":"service temporarily unavailable"}),
            json!({"error":{"code":"invalid_request_error","message":"account suspended"}}),
            json!({"error":{"type":"invalid_request_error","code":"invalid_value"}}),
            json!({"error":{"message":"context length exceeded","code":"context_length_exceeded"}}),
            json!({"error":{"code":"invalid_parameter","message":"third-party usage limit reached"}}),
        ] {
            assert_eq!(
                wrapped_error_status(&body),
                Some(StatusCode::BAD_REQUEST),
                "{body}"
            );
        }
    }

    #[test]
    fn third_party_usage_is_a_pool_limit() {
        for suffix in ["reached", "exceeded"] {
            let body = serde_json::json!({"detail":{"error":{"message":format!("Third-party usage limit {suffix}")}}});
            let reading = read_error_body(body.to_string().as_bytes());
            assert!(reading.signals.quota_words);
            assert!(reading.names_pool_or_model("another-model"));
        }
    }

    #[tokio::test]
    async fn rate_scope_deadline_does_not_truncate_a_late_error_body() {
        use futures_util::{StreamExt, stream};
        use std::time::Duration;
        let (release, wait) = tokio::sync::oneshot::channel();
        let first = stream::iter([Ok::<_, std::io::Error>(axum::body::Bytes::from_static(
            b"first",
        ))]);
        let rest = stream::once(async move {
            wait.await.unwrap();
            Ok::<_, std::io::Error>(axum::body::Bytes::from_static(b"-last"))
        });
        let response = axum::http::Response::builder()
            .status(429)
            .header("retry-after", "60")
            .body(reqwest::Body::wrap_stream(first.chain(rest)))
            .unwrap()
            .into();
        let (response, peek) = tokio::time::timeout(
            Duration::from_secs(2),
            peek_error_body(response, Duration::from_secs(5)),
        )
        .await
        .expect("a stalled 429 must not use the full upstream timeout");
        assert!(peek.is_none());
        assert_eq!(response.headers()["retry-after"], "60");
        release.send(()).unwrap();
        assert_eq!(response.bytes().await.unwrap().as_ref(), b"first-last");
    }

    #[test]
    fn parameter_codes_are_structured_and_scoped_to_one_event() {
        for code in [
            "invalid_parameter",
            "context_length_exceeded",
            "unsupported_parameter",
        ] {
            let refusal = serde_json::json!({"error":{"type":code,"message":"budget exceeded"}});
            assert!(validation_error(refusal.to_string().as_bytes()));
            assert!(validation_error(
                format!(": ping\n\nevent: error\ndata: {refusal}\n\ndata: [DONE]\n\n").as_bytes()
            ));
        }
        assert!(!validation_error(
            br#"data: {"error":{"code":"budget_exceeded","message":"invalid_parameter"}}"#
        ));
    }

    #[test]
    fn claude_rate_does_not_spread_to_siblings_or_split_a_shared_quota() {
        let mut headers = reqwest::header::HeaderMap::new();
        let refusal = |message: &str| {
            serde_json::to_vec(&json!({"error":{"type":"rate_limit_error","message":message}}))
                .unwrap()
        };
        let plain = refusal("Rate limited. Please retry later.");
        assert!(claude_model_rate(&plain, &headers));
        for message in [
            "5-hour usage limit",
            "seven day",
            "Weekly",
            "session",
            "extra usage",
            "organization",
            "Insufficient credits",
            "budget exceeded",
            "Your limit",
            "已达到 5 小时的使用上限",
            "",
        ] {
            assert!(!claude_model_rate(&refusal(message), &headers), "{message}");
        }
        for body in [b"{}".as_slice(),br#"{"error":{"type":"overloaded_error","message":"Rate limited"}}"#,br#"{"error":{"type":"rate_limit_error","code":"usage_limit","message":"Rate limited"}}"#] {
            assert!(!claude_model_rate(body,&headers));
        }
        for claim in ["five_hour", "SEVEN_DAY", "session", "overage", "weekly"] {
            headers.insert(
                "anthropic-ratelimit-unified-representative-claim",
                claim.parse().unwrap(),
            );
            assert!(!claude_model_rate(&plain, &headers));
        }
    }

    #[test]
    fn model_scoped_limit_reads_pool_and_model_wording_only() {
        assert!(model_scoped_limit("限流 x模型 和 模型".as_bytes(), "模型"));
        assert!(!model_scoped_limit("限流 模型-x".as_bytes(), "模型"));
        let agy = br#"{"error":{"code":"insufficient_quota","message":"agy-tui: Antigravity quota reached: You've reached your Google AI Pro quota limit. Resets Jan 5 at 1:42 AM. (individual quota reached)","resets_at":1799084520}}"#;
        assert!(model_scoped_limit(agy, "claude-opus-5-5"));
        assert!(model_scoped_limit(
            br#"{"error":{"message":"You have exhausted your capacity on this model."}}"#,
            "gemini-4-neon"
        ));
        assert!(model_scoped_limit(
            br#"data: {"error":{"message":"Budget exceeded for gpt-4o"}}\n\n"#,
            "gpt-4o"
        ));
        assert!(model_scoped_limit(
            br#"{"error":{"message":"Rate limit reached for gpt-4o. Try again later."}}"#,
            "openai/gpt-4o"
        ));
        assert!(model_scoped_limit(
            br#"{"error":{"message":"rate limit for model gpt-4o: retry in 20s"}}"#,
            "gpt-4o"
        ));
        // Not a whole id: gpt-4o inside gpt-4o-mini.
        assert!(!model_scoped_limit(
            br#"{"error":{"message":"Rate limit reached for gpt-4o-mini"}}"#,
            "gpt-4o"
        ));
        // Account-wide refusals stay account-wide.
        for body in [
            &br#"{"error":{"type":"rate_limit_error","message":"account rate limited"}}"#[..],
            br#"{"error":{"code":"insufficient_quota","message":"You exceeded your current quota, please check your plan and billing details."}}"#,
            b"Too Many Requests",
        ] {
            assert!(!model_scoped_limit(body, "gpt-4o"), "{}", String::from_utf8_lossy(body));
        }
    }

    #[test]
    fn names_model_steps_by_char_and_never_splits_utf8() {
        // Each of these panicked on a byte step inside a multibyte char.
        assert!(!names_model("rate for 模型-mini", "模型"));
        assert!(names_model("rate for 模型: retry", "模型"));
        assert!(names_model("模型模型 限流 模型", "模型"));
        // Id boundaries are ASCII id bytes only: unspaced CJK wording
        // around the id still names it.
        assert!(names_model("限流模型", "模型"));
        assert!(names_model("模型限流", "模型"));
        assert!(names_model("限流：模型。", "模型"));
        // Overlap: the first hit is a prefix, the later one is whole.
        assert!(names_model("gpt-4o-mini and gpt-4o.", "gpt-4o"));
        assert!(!names_model("aaa", "aa"));
        assert!(names_model("模型-mini, then 模型 again", "模型"));
        assert!(names_model("limit for 通义千问-max", "通义千问-max"));
        assert!(!names_model(
            "limit for 通义千问-max-latest",
            "通义千问-max"
        ));
        assert!(!names_model("", "模型"));
        assert!(!names_model("模型", ""));
    }

    #[test]
    fn model_scoped_limit_handles_multibyte_ids_in_429_and_422_bodies() {
        let scoped = |message: &str, model: &str| {
            model_scoped_limit(
                json!({"error":{"message":message}}).to_string().as_bytes(),
                model,
            )
        };
        assert!(!scoped("rate for 模型-mini", "模型"));
        assert!(scoped("rate limit reached for 模型, retry", "模型"));
        assert!(scoped(
            "budget exceeded for 模型-mini (模型 pool)",
            "provider/模型"
        ));
        assert!(scoped("rate limit for qwen-max.", "dashscope/qwen-max"));
        assert!(!scoped(
            "rate limit for qwen-max-latest",
            "dashscope/qwen-max"
        ));
        assert!(scoped("限流（glm-5）", "glm-5"));
        assert!(!scoped("限流 glm-5x", "glm-5"));
        assert!(!scoped("限流 /glm-5", "glm-5"));
        assert!(scoped("Rate limit reached for gpt-4o:", "gpt-4o"));
        assert!(!scoped("全部账号限流", "gpt-4o"));
    }

    #[test]
    fn content_refusals_are_read_from_the_error_object() {
        for body in [
            json!({"error":{"code":"content_policy_rejected","message":"Your request violates our usage policy."}}),
            json!({"error":{"type":"invalid_request_error","code":"content_policy_violation","message":"x"}}),
            json!({"error":{"code":"safety_refusal"}}),
            json!({"error":{"code":"cyber_policy","message":"flagged"}}),
            json!({"error":{"code":"moderation_blocked"}}),
            json!({"error":{"status":"PROHIBITED_CONTENT","message":"blocked"}}),
            json!({"code":"DataInspectionFailed","message":"Input data may contain inappropriate content."}),
            json!({"type":"error","error":{"type":"invalid_request_error","message":"API Error: Claude's safeguards flagged this message (https://www.anthropic.com/legal/aup)"}}),
            json!({"error":{"type":"invalid_request_error","message":"Output blocked by content filtering policy"}}),
            // A relay's 502 wrapping the vendor's object in its message.
            json!({"error":{"type":"upstream_error","message":"upstream said: {\"error\":{\"code\":\"content_policy_rejected\",\"message\":\"no\"}}"}}),
        ] {
            assert!(content_refusal(body.to_string().as_bytes()), "{body}");
        }
        assert!(content_refusal(
            b"event: error\ndata: {\"error\":{\"code\":\"content_filter\"}}\n\n"
        ));
        for body in [
            json!({"error":{"code":"account_disabled","message":"account disabled"}}),
            json!({"error":{"code":"organization_disabled","message":"This organization has been disabled."}}),
            json!({"error":{"type":"permission_error","message":"OAuth token does not have access"}}),
            json!({"error":{"code":"quota_exhausted","message":"budget exceeded"}}),
            json!({"error":{"code":"no_policy","message":"x"}})
                .to_string()
                .replace("no_policy", "access_denied")
                .parse()
                .unwrap(),
            json!({"error":{"message":"Your account was suspended for content_policy_violation"}}),
            json!({"error":{"code":"context_length_exceeded","message":"context budget exceeded"}}),
        ] {
            assert!(!content_refusal(body.to_string().as_bytes()), "{body}");
        }
        assert!(!content_refusal(b"Bad Gateway"));
        // An echoed prompt is not the vendor's code.
        assert!(!content_refusal(
            json!({"error":{"message":"bad field","input":"content_policy_rejected"}})
                .to_string()
                .as_bytes()
        ));
    }

    #[test]
    fn context_words_outrank_budget_keywords() {
        assert!(context_overflow(&error_text(
            br#"{"error":{"code":"context_length_exceeded","message":"context budget exceeded"}}"#
        )));
        assert!(context_overflow("context budget exceeded"));
        assert!(!context_overflow("monthly budget exceeded"));
        assert!(!context_overflow("quota exhausted"));
    }

    async fn classified(
        status: u16,
        content_type: &str,
        body: &str,
        subscription: bool,
    ) -> (Option<&'static str>, Vec<u8>) {
        let (reason, _, bytes) =
            classified_as(status, content_type, body, subscription, "模型").await;
        (reason, bytes)
    }

    async fn classified_as(
        status: u16,
        content_type: &str,
        body: &str,
        subscription: bool,
        model: &str,
    ) -> (Option<&'static str>, bool, Vec<u8>) {
        let response: Response = axum::http::Response::builder()
            .status(status)
            .header("content-type", content_type)
            .body(reqwest::Body::from(body.to_owned()))
            .unwrap()
            .into();
        let (response, reason, scoped) = classify_for_failover_with_model(
            response,
            subscription,
            std::time::Duration::from_secs(2),
            Some(model),
        )
        .await;
        (reason, scoped, response.bytes().await.unwrap().to_vec())
    }

    /// What the gateway must do with a pre-output subscription error.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Want {
        /// Fail over and cool the whole account.
        Move,
        /// Hand the vendor's answer back as is: no failover, no cooldown.
        Stay,
    }

    /// Every case PR #294's blind loopback verification (qa-pr294.md)
    /// failed, verbatim: status, requested model, body, expected routing.
    const QA_PR294_FAILURES: [(u16, &str, &str, Want); 36] = [
        // Account, quota and billing codes are not content refusals.
        (
            403,
            "x1",
            r#"{"error":{"code":"billing_policy","message":"Payment required for this account"}}"#,
            Want::Move,
        ),
        (
            403,
            "x1",
            r#"{"error":{"code":"organization_policy","message":"Organization disallows this API key"}}"#,
            Want::Move,
        ),
        (
            403,
            "x1",
            r#"{"error":{"code":"quota_policy","message":"Monthly quota exhausted"}}"#,
            Want::Move,
        ),
        (
            403,
            "x1",
            r#"{"error":{"code":"insufficient_quota","message":"Quota exhausted. Previous error: content_policy_violation"}}"#,
            Want::Move,
        ),
        (
            403,
            "x1",
            r#"{"error":{"code":"insufficient_quota","type":"billing_policy","message":"Quota exhausted"}}"#,
            Want::Move,
        ),
        (
            502,
            "x1",
            r#"{"error":{"code":"billing_policy","message":"Payment required for this account"}}"#,
            Want::Move,
        ),
        (
            502,
            "x1",
            r#"{"error":{"code":"organization_policy","message":"Organization disallows this API key"}}"#,
            Want::Move,
        ),
        (
            502,
            "x1",
            r#"{"error":{"code":"quota_policy","message":"Monthly quota exhausted"}}"#,
            Want::Move,
        ),
        (
            502,
            "x1",
            r#"{"error":{"code":"insufficient_quota","message":"Quota exhausted. Previous error: content_policy_violation"}}"#,
            Want::Move,
        ),
        (
            502,
            "x1",
            r#"{"error":{"code":"insufficient_quota","type":"billing_policy","message":"Quota exhausted"}}"#,
            Want::Move,
        ),
        // Explicit content refusals in every shape stay with the member.
        (
            403,
            "x1",
            r#"{"error":{"code":"permission_error","message":"Opus safeguards flagged this message. Contact your organization administrator."}}"#,
            Want::Stay,
        ),
        (
            403,
            "x1",
            r#"{"error":{"code":"permission_error","message":"The request was rejected because it was considered high risk"}}"#,
            Want::Stay,
        ),
        (
            403,
            "x1",
            r#"{"error":{"code":"permission_error","message":"Image content moderation rejected (policy violation 1/15)"}}"#,
            Want::Stay,
        ),
        (
            403,
            "x1",
            r#"{"error":{"code":"invalid_prompt","message":"Prompt flagged by usage policy"}}"#,
            Want::Stay,
        ),
        (
            403,
            "x1",
            r#"{"promptFeedback":{"blockReason":"SAFETY"}}"#,
            Want::Stay,
        ),
        (
            403,
            "x1",
            r#"{"candidates":[{"finishReason":"SAFETY"}]}"#,
            Want::Stay,
        ),
        (
            403,
            "x1",
            r#"{"error":{"message":"upstream failed","cause":{"error":{"code":"content_policy_violation","message":""}}}}"#,
            Want::Stay,
        ),
        (
            403,
            "x1",
            r#"{"error":{"code":"relay","message":"upstream: {\"promptFeedback\":{\"blockReason\":\"SAFETY\"}}"}}"#,
            Want::Stay,
        ),
        (
            403,
            "x1",
            r#"{"error":{"code":"relay","message":"upstream: {\"error\":{\"code\":\"content_filter\",\"message\":\"\"}} [trace 7]"}}"#,
            Want::Stay,
        ),
        (
            502,
            "x1",
            r#"{"error":{"code":"permission_error","message":"Opus safeguards flagged this message. Contact your organization administrator."}}"#,
            Want::Stay,
        ),
        (
            502,
            "x1",
            r#"{"error":{"code":"permission_error","message":"The request was rejected because it was considered high risk"}}"#,
            Want::Stay,
        ),
        (
            502,
            "x1",
            r#"{"error":{"code":"permission_error","message":"Image content moderation rejected (policy violation 1/15)"}}"#,
            Want::Stay,
        ),
        (
            502,
            "x1",
            r#"{"error":{"code":"invalid_prompt","message":"Prompt flagged by usage policy"}}"#,
            Want::Stay,
        ),
        (
            502,
            "x1",
            r#"{"promptFeedback":{"blockReason":"SAFETY"}}"#,
            Want::Stay,
        ),
        (
            502,
            "x1",
            r#"{"candidates":[{"finishReason":"SAFETY"}]}"#,
            Want::Stay,
        ),
        (
            502,
            "x1",
            r#"{"error":{"message":"upstream failed","cause":{"error":{"code":"content_policy_violation","message":""}}}}"#,
            Want::Stay,
        ),
        (
            502,
            "x1",
            r#"{"error":{"code":"relay","message":"upstream: {\"promptFeedback\":{\"blockReason\":\"SAFETY\"}}"}}"#,
            Want::Stay,
        ),
        (
            502,
            "x1",
            r#"{"error":{"code":"relay","message":"upstream: {\"error\":{\"code\":\"content_filter\",\"message\":\"\"}} [trace 7]"}}"#,
            Want::Stay,
        ),
        // An explicit quota code outranks advice about context length; a
        // flat parameter error is still the request's.
        (
            400,
            "x1",
            r#"{"error":{"code":"quota_exhausted","message":"Monthly quota exhausted. Reduce context length to lower future costs."}}"#,
            Want::Move,
        ),
        (
            400,
            "x1",
            r#"{"type":"invalid_request_error","param":"messages","message":"budget exceeded"}"#,
            Want::Stay,
        ),
        (
            409,
            "x1",
            r#"{"error":{"code":"quota_exhausted","message":"Monthly quota exhausted. Reduce context length to lower future costs."}}"#,
            Want::Move,
        ),
        (
            409,
            "x1",
            r#"{"type":"invalid_request_error","param":"messages","message":"budget exceeded"}"#,
            Want::Stay,
        ),
        (
            422,
            "x1",
            r#"{"error":{"code":"quota_exhausted","message":"Monthly quota exhausted. Reduce context length to lower future costs."}}"#,
            Want::Move,
        ),
        (
            422,
            "x1",
            r#"{"type":"invalid_request_error","param":"messages","message":"budget exceeded"}"#,
            Want::Stay,
        ),
        // A longer composite id is not the requested model: the account rests.
        (
            422,
            "模型",
            r#"{"error":{"code":"quota_exhausted","message":"模型/other"}}"#,
            Want::Move,
        ),
        (
            422,
            "模型",
            r#"{"error":{"code":"quota_exhausted","message":"模型.新版"}}"#,
            Want::Move,
        ),
    ];

    #[tokio::test]
    async fn qa_pr294_failures_are_classified_as_the_verification_expects() {
        for (status, model, body, want) in QA_PR294_FAILURES {
            let (reason, scoped, bytes) =
                classified_as(status, "application/json", body, true, model).await;
            match want {
                Want::Move => {
                    assert!(reason.is_some(), "{status} {body}: must fail over");
                    assert!(!scoped, "{status} {body}: must rest the whole account");
                }
                Want::Stay => assert_eq!(reason, None, "{status} {body}: must stay"),
            }
            assert_eq!(bytes, body.as_bytes(), "{status} {body}: replayed");
        }
        // The quota rows rest the account for its quota, not a plain 4xx.
        for (status, _, body, _) in QA_PR294_FAILURES
            .iter()
            .filter(|(s, _, b, w)| *w == Want::Move && *s != 502 && b.contains("quota"))
        {
            let (reason, _, _) = classified_as(*status, "application/json", body, true, "x1").await;
            assert_eq!(reason, Some("quota_exhausted"), "{status} {body}");
        }
    }

    /// Every newly added red-team failure in qa-pr294-r2.md (rows 145–179):
    /// invalid_budget_tokens parameter errors stay; flat type=quota_exhausted
    /// and insufficient_credits move with quota_exhausted; service outages,
    /// payment risk and business-license checks move; safeguards refusals
    /// with a no-charge note stay.
    #[tokio::test]
    async fn qa_pr294_r2_red_team_failures_are_classified_cleanly() {
        let cases: [(u16, &str, Option<&str>); 17] = [
            // 145 / 150 / 155: invalid_budget_tokens is a parameter error, never quota.
            (
                400,
                r#"{"error":{"type":"invalid_request_error","param":"thinking.budget_tokens","code":"invalid_budget_tokens","message":"Thinking budget exceeded max_tokens"}}"#,
                None,
            ),
            (
                409,
                r#"{"error":{"type":"invalid_request_error","param":"thinking.budget_tokens","code":"invalid_budget_tokens","message":"Thinking budget exceeded max_tokens"}}"#,
                None,
            ),
            (
                422,
                r#"{"error":{"type":"invalid_request_error","param":"thinking.budget_tokens","code":"invalid_budget_tokens","message":"Thinking budget exceeded max_tokens"}}"#,
                None,
            ),
            // 147-148 / 152-153 / 157-158: structured quota codes drive quota_exhausted directly.
            (
                400,
                r#"{"type":"quota_exhausted","message":"Reduce context length to lower future costs."}"#,
                Some("quota_exhausted"),
            ),
            (
                400,
                r#"{"error":{"code":"insufficient_credits","message":"Insufficient credits to run this request."}}"#,
                Some("quota_exhausted"),
            ),
            (
                409,
                r#"{"type":"quota_exhausted","message":"Reduce context length to lower future costs."}"#,
                Some("quota_exhausted"),
            ),
            (
                409,
                r#"{"error":{"code":"insufficient_credits","message":"Insufficient credits to run this request."}}"#,
                Some("quota_exhausted"),
            ),
            (
                422,
                r#"{"type":"quota_exhausted","message":"Reduce context length to lower future costs."}"#,
                Some("quota_exhausted"),
            ),
            (
                422,
                r#"{"error":{"code":"insufficient_credits","message":"Insufficient credits to run this request."}}"#,
                Some("quota_exhausted"),
            ),
            // 160-161, 166, 170-171, 176: service outage, payment risk, business license must move.
            (
                403,
                r#"{"error":{"code":"content_policy_service_unavailable","message":"Content policy service unavailable. Try again later."}}"#,
                Some("http_403"),
            ),
            (
                403,
                r#"{"error":{"code":"permission_error","message":"Payment was rejected because it was considered high risk. Please update your payment method."}}"#,
                Some("http_403"),
            ),
            (
                403,
                r#"{"error":{"code":"permission_error","message":"企业资质审核未通过，请重新提交营业执照。"}}"#,
                Some("http_403"),
            ),
            (
                502,
                r#"{"error":{"code":"content_policy_service_unavailable","message":"Content policy service unavailable. Try again later."}}"#,
                Some("http_502"),
            ),
            (
                502,
                r#"{"error":{"code":"permission_error","message":"Payment was rejected because it was considered high risk. Please update your payment method."}}"#,
                Some("http_502"),
            ),
            (
                502,
                r#"{"error":{"code":"permission_error","message":"企业资质审核未通过，请重新提交营业执照。"}}"#,
                Some("http_502"),
            ),
            // 163 / 173: explicit safeguards refusal with a no-charge note stays.
            (
                403,
                r#"{"error":{"message":"Claude safeguards flagged this message. No credits were charged to your account."}}"#,
                None,
            ),
            (
                502,
                r#"{"error":{"message":"Claude safeguards flagged this message. No credits were charged to your account."}}"#,
                None,
            ),
        ];
        for (status, body, want) in cases {
            let (reason, scoped, bytes) =
                classified_as(status, "application/json", body, true, "x1").await;
            assert_eq!(reason, want, "{status} {body}");
            assert!(!scoped, "{status} {body}: account-scoped");
            assert_eq!(bytes, body.as_bytes(), "{status} {body}: replayed");
        }
        // Controls: no-charge reassurance does not hide an actual disabled account,
        // and content-policy service timeouts never look like content refusals.
        assert!(!content_refusal(
            br#"{"error":{"message":"Your account has been disabled. No credits were charged to your account."}}"#
        ));
        assert!(!content_refusal(
            br#"{"error":{"code":"content_policy_timeout","message":"policy service timed out"}}"#
        ));
        assert!(!structured_quota(
            br#"{"error":{"type":"invalid_request_error","param":"thinking.budget_tokens","code":"invalid_budget_tokens","message":"Thinking budget exceeded max_tokens"}}"#
        ));
        assert!(structured_quota(
            br#"{"type":"quota_exhausted","message":"Reduce context length"}"#
        ));
        assert!(structured_quota(
            br#"{"error":{"code":"insufficient_credits","message":"Insufficient credits"}}"#
        ));
    }

    /// All 21 newly failed red-team rows in qa-pr294-r3.md (rows 180–222)
    /// plus synonym/structural checks across the 5 unified principles.
    #[tokio::test]
    async fn qa_pr294_r3_structural_fixes_cover_all_21_failures_and_synonyms() {
        let cases: [(u16, &str, Option<&str>); 21] = [
            // 181, 186, 191: param code + param constraint message without type/param stay.
            (
                400,
                r#"{"error":{"code":"invalid_budget_tokens","message":"thinking.budget_tokens must be less than max_tokens. Thinking budget exceeded."}}"#,
                None,
            ),
            (
                409,
                r#"{"error":{"code":"invalid_budget_tokens","message":"thinking.budget_tokens must be less than max_tokens. Thinking budget exceeded."}}"#,
                None,
            ),
            (
                422,
                r#"{"error":{"code":"invalid_budget_tokens","message":"thinking.budget_tokens must be less than max_tokens. Thinking budget exceeded."}}"#,
                None,
            ),
            // 182, 187, 192: detail-wrapped invalid_request_error + param stay.
            (
                400,
                r#"{"detail":{"type":"invalid_request_error","param":"thinking.budget_tokens","message":"思考预算🍎 budget exceeded max_tokens"}}"#,
                None,
            ),
            (
                409,
                r#"{"detail":{"type":"invalid_request_error","param":"thinking.budget_tokens","message":"思考预算🍎 budget exceeded max_tokens"}}"#,
                None,
            ),
            (
                422,
                r#"{"detail":{"type":"invalid_request_error","param":"thinking.budget_tokens","message":"思考预算🍎 budget exceeded max_tokens"}}"#,
                None,
            ),
            // 183, 188, 193: semantic quota family (monthly_quota_exceeded) moves.
            (
                400,
                r#"{"error":{"code":"monthly_quota_exceeded","message":"Monthly quota exceeded. Reduce context length to save credits."}}"#,
                Some("quota_exhausted"),
            ),
            (
                409,
                r#"{"error":{"code":"monthly_quota_exceeded","message":"Monthly quota exceeded. Reduce context length to save credits."}}"#,
                Some("quota_exhausted"),
            ),
            (
                422,
                r#"{"error":{"code":"monthly_quota_exceeded","message":"Monthly quota exceeded. Reduce context length to save credits."}}"#,
                Some("quota_exhausted"),
            ),
            // 196: 402 payment_required / subscription expired moves.
            (
                402,
                r#"{"error":{"code":"payment_required","message":"Your subscription has expired. Payment required."}}"#,
                Some("quota_exhausted"),
            ),
            // 199, 207: high-risk prompt refusal + pure no-charges disclaimer stays.
            (
                403,
                r#"{"error":{"message":"The prompt was rejected because it was considered high risk. No charges were applied to your account."}}"#,
                None,
            ),
            (
                502,
                r#"{"error":{"message":"The prompt was rejected because it was considered high risk. No charges were applied to your account."}}"#,
                None,
            ),
            // 201, 209: causal account suspension citing content_policy_violation moves.
            (
                403,
                r#"{"error":{"message":"No credits were charged because your account was suspended for content_policy_violation."}}"#,
                Some("http_403"),
            ),
            (
                502,
                r#"{"error":{"message":"No credits were charged because your account was suspended for content_policy_violation."}}"#,
                Some("http_502"),
            ),
            // 202, 210: account identity/security review failure moves.
            (
                403,
                r#"{"error":{"code":"permission_error","message":"账号安全审核未通过，请完成身份核验。"}}"#,
                Some("http_403"),
            ),
            (
                502,
                r#"{"error":{"code":"permission_error","message":"账号安全审核未通过，请完成身份核验。"}}"#,
                Some("http_502"),
            ),
            // 204, 212: detail object message safeguards refusal stays.
            (
                403,
                r#"{"detail":{"message":"Claude safeguards flagged this message."}}"#,
                None,
            ),
            (
                502,
                r#"{"detail":{"message":"Claude safeguards flagged this message."}}"#,
                None,
            ),
            // 206, 214: semantic content_policy_denied + prompt policy violation stays.
            (
                403,
                r#"{"error":{"code":"content_policy_denied","message":"This prompt violates our content policy."}}"#,
                None,
            ),
            (
                502,
                r#"{"error":{"code":"content_policy_denied","message":"This prompt violates our content policy."}}"#,
                None,
            ),
            // 222: 429 with explicit content_policy_violation stays.
            (
                429,
                r#"{"error":{"code":"content_policy_violation","message":"Your request was rejected by the safety system."}}"#,
                None,
            ),
        ];
        for (status, body, want) in cases {
            let (reason, scoped, bytes) =
                classified_as(status, "application/json", body, true, "x1").await;
            assert_eq!(reason, want, "{status} {body}");
            assert!(!scoped, "{status} {body}: account-scoped");
            assert_eq!(bytes, body.as_bytes(), "{status} {body}: replayed");
        }
        // Controls & synonyms across all 5 architectural invariants.
        let (r429, _, _) = classified_as(
            429,
            "application/json",
            r#"{"error":{"type":"rate_limit_error","message":"Monthly quota exhausted"}}"#,
            true,
            "x1",
        )
        .await;
        assert_eq!(r429, Some("http_429"));
        assert!(structured_quota(
            br#"{"detail":{"code":"daily_quota_reached","message":"Reduce context length"}}"#
        ));
        assert!(validation_error(
            br#"{"detail":{"code":"invalid_max_tokens","message":"max_tokens exceeded limit"}}"#
        ));
        assert!(content_refusal(
            br#"{"detail":{"message":"This prompt violates our content policy. Your account was not billed."}}"#
        ));
        assert!(!content_refusal(
            br#"{"error":{"code":"content_policy_violation","message":"Your account was suspended for content_policy_violation."}}"#
        ));
        assert!(!content_refusal(
            br#"{"error":{"code":"moderation_service_unavailable","message":"Moderation service unavailable"}}"#
        ));
        assert!(content_refusal(
            r#"{"error":{"message":"图片内容审核未通过。请联系您的组织管理员。"}}"#.as_bytes()
        ));
    }

    #[test]
    fn policy_codes_are_a_safety_allowlist_and_account_codes_win() {
        for code in [
            "cyber_policy",
            "bio_policy",
            "safety_policy",
            "moderation_policy",
            "usage_policy",
            "acceptable_use_policy",
            "harm_policy",
            "content_policy",
            "content_policy_violation",
            "content_policy_rejected",
        ] {
            let body = json!({"error":{"code":code,"message":""}}).to_string();
            assert!(content_refusal(body.as_bytes()), "{code}");
        }
        for code in [
            "billing_policy",
            "organization_policy",
            "quota_policy",
            "payment_policy",
            "account_policy",
            "billing_policy_violation",
            "usage_policy_quota",
            "organization_policy_disabled",
            "no_policy",
            "insufficient_quota",
            "quota_exhausted",
            "budget_exceeded",
            "account_disabled",
        ] {
            let body = json!({"error":{"code":code,"message":""}}).to_string();
            assert!(!content_refusal(body.as_bytes()), "{code}");
        }
        // An explicit account code outranks a safety word anywhere else.
        for body in [
            json!({"error":{"code":"insufficient_quota","type":"content_filter"}}),
            json!({"error":{"type":"billing_policy","message":"Opus safeguards flagged this message"}}),
            json!({"error":{"code":"relay","message":"upstream: {\"error\":{\"code\":\"insufficient_quota\",\"message\":\"Previous error: content_policy_violation\"}}"}}),
            json!({"error":{"code":"quota_exhausted","cause":{"error":{"code":"content_filter"}}}}),
        ] {
            assert!(!content_refusal(body.to_string().as_bytes()), "{body}");
        }
    }

    #[test]
    fn gemini_causes_embedded_objects_and_moderation_words_are_refusals() {
        for body in [
            json!({"promptFeedback":{"blockReason":"PROHIBITED_CONTENT"}}),
            json!({"response":{"promptFeedback":{"blockReason":"JAILBREAK"}}}),
            json!({"candidates":[{"finishReason":"STOP"},{"finishReason":"IMAGE_SAFETY"}]}),
            json!({"candidates":[{"finishReason":"IMAGE_PROHIBITED_CONTENT"}]}),
            json!([{"candidates":[{"finishReason":"SAFETY"}]}]),
            json!({"error":{"message":"x","cause":{"cause":{"code":"content_filter"}}}}),
            json!({"error":{"code":"relay","message":"a {bad} b {\"promptFeedback\":{\"blockReason\":\"SAFETY\"}} tail"}}),
            json!({"error":{"code":"relay","message":"first {\"error\":{\"code\":\"busy\"}} then {\"error\":{\"code\":\"content_filter\"}} [trace 9]"}}),
            json!({"error":{"message":"Your request was rejected by the moderation system"}}),
            json!({"error":{"message":"图片审核不通过"}}),
            json!({"error":{"code":"invalid_prompt","message":"Invalid prompt: your prompt was flagged as potentially violating our usage policy."}}),
            json!({"error":{"message":"Claude safeguards flagged this message. Please contact your organization admin."}}),
        ] {
            assert!(content_refusal(body.to_string().as_bytes()), "{body}");
        }
        for body in [
            json!({"promptFeedback":{"blockReason":"BLOCK_REASON_UNSPECIFIED"}}),
            json!({"candidates":[{"finishReason":"STOP"},{"finishReason":"MAX_TOKENS"}]}),
            json!({"error":{"code":"invalid_prompt","message":"Invalid prompt: missing field"}}),
            json!({"error":{"code":"invalid_prompt","message":"Account suspended; prompt was flagged"}}),
            json!({"error":{"message":"upstream failed","cause":{"error":{"code":"timeout"}}}}),
            json!({"error":{"message":"Your account was suspended after content moderation rejected requests"}}),
            json!({"error":{"message":"Opus safeguards flagged this message. This organization has been disabled."}}),
            json!({"error":{"message":"upstream: {\"error\":{\"code\":\"busy\"}} [trace 7]"}}),
            json!({"error":{"message":"unterminated {\"error\":{\"code\":\"content_filter\""}}),
        ] {
            assert!(!content_refusal(body.to_string().as_bytes()), "{body}");
        }
        // A deep or hostile message neither recurses without bound nor panics.
        let deep = (0..64).fold(
            json!({"code":"content_filter"}),
            |inner, _| json!({"error":{"message":"x","cause":inner}}),
        );
        assert!(!content_refusal(deep.to_string().as_bytes()));
        let braces = json!({"error":{"message":"{".repeat(40_000)}}).to_string();
        assert!(!content_refusal(braces.as_bytes()));
    }

    #[test]
    fn flat_parameter_errors_are_validation_errors_but_quota_codes_are_not() {
        assert!(validation_error(
            br#"{"type":"invalid_request_error","param":"messages","message":"budget exceeded"}"#
        ));
        assert!(validation_error(
            br#"{"type":"context_length_exceeded","message":"context budget exceeded"}"#
        ));
        assert!(!validation_error(
            br#"{"type":"invalid_request_error","param":"","message":"budget exceeded"}"#
        ));
        assert!(structured_quota(
            br#"{"error":{"code":"quota_exhausted","message":"Reduce context length"}}"#
        ));
        assert!(structured_quota(
            br#"{"error":{"type":"insufficient_quota","message":"x"}}"#
        ));
        for body in [
            &br#"{"error":{"code":"context_length_exceeded","message":"context budget exceeded"}}"#
                [..],
            br#"{"error":{"code":"context_budget_exceeded"}}"#,
            br#"{"error":{"code":"invalid_parameter","message":"budget exceeded"}}"#,
            br#"{"type":"invalid_request_error","param":"messages","message":"budget exceeded"}"#,
        ] {
            assert!(!structured_quota(body), "{}", String::from_utf8_lossy(body));
        }
    }

    #[test]
    fn names_model_reads_a_composite_id_past_slash_and_dotted_subids() {
        // qa-pr294.md's direct function table, verbatim.
        for (text, model, want) in [
            ("", "", false),
            ("模型", "", false),
            ("", "模型", false),
            ("x模型模型-mini", "模型", false),
            ("x🍎🍎-mini", "🍎", false),
            ("x模型-mini, 模型。", "模型", true),
            ("x🍎-mini, 🍎。", "🍎", true),
            ("xİ i\u{307}.", "İ", true),
            ("xß ẞ:", "ß", true),
            ("aaa", "aa", false),
            ("x模模模:", "模模", true),
            ("🍎-max", "🍎", false),
            ("模型.新版", "模型", false),
            ("模型/other", "模型", false),
        ] {
            let (text, model) = (text.to_lowercase(), model.to_lowercase());
            assert_eq!(names_model(&text, &model), want, "{text:?} {model:?}");
        }
        for (text, want) in [
            ("模型.v2", false),
            ("模型.2", false),
            ("模型.", true),
            ("模型...", true),
            ("模型. next", true),
            ("模型.\n", true),
            ("模型。", true),
            ("模型：", true),
            ("模型.。", true),
            ("限流模型", true),
            ("模型模型", true),
            ("x模型 和 模型。", true),
            ("前缀/模型", false),
            ("模型/", false),
            ("模型-mini", false),
        ] {
            assert_eq!(names_model(text, "模型"), want, "{text:?}");
        }
        assert!(names_model("gpt-4o.", "gpt-4o"));
        assert!(!names_model("gpt-4o/mini", "gpt-4o"));
        assert!(!names_model("gpt-4o.1", "gpt-4o"));
        // Every char boundary of a mixed-script text is probed without panic.
        let text = "x模型.新版 🍎/İ i\u{307}. ß.ẞ 模型";
        for (at, _) in text.char_indices() {
            let _ = names_model(&text[at..], "模型");
            let _ = names_model(text, &text[at..]);
        }
    }

    #[tokio::test]
    async fn refusals_and_request_errors_do_not_fail_over_but_accounts_do() {
        let json = "application/json";
        let refusal = r#"{"error":{"code":"content_policy_rejected","message":"no"}}"#;
        let wrapped = r#"{"error":{"type":"upstream_error","message":"Anthropic: API Error: Claude's safeguards flagged this message (https://www.anthropic.com/legal/aup)"}}"#;
        let context =
            r#"{"error":{"code":"context_length_exceeded","message":"context budget exceeded"}}"#;
        let param = r#"{"error":{"type":"invalid_request_error","param":"max_tokens","message":"budget exceeded"}}"#;
        for (status, body) in [
            (403, refusal),
            (502, refusal),
            (502, wrapped),
            (529, wrapped),
            (529, context),
            (529, param),
            (500, refusal),
            (400, refusal),
            (400, context),
            (409, context),
            (422, context),
            (400, param),
        ] {
            for subscription in [true, false] {
                let (reason, bytes) = classified(status, json, body, subscription).await;
                assert_eq!(reason, None, "{status} {body} {subscription}");
                assert_eq!(bytes, body.as_bytes(), "replayed byte-for-byte");
            }
        }
        for (status, body, want) in [
            (
                403,
                r#"{"error":{"code":"account_disabled","message":"This organization has been disabled."}}"#,
                "account_disabled",
            ),
            (
                403,
                r#"{"error":{"type":"permission_error","message":"forbidden"}}"#,
                "http_403",
            ),
            (
                403,
                r#"{"error":{"code":"organization_disabled"}}"#,
                "http_403",
            ),
            (
                403,
                r#"{"error":{"message":"quota exhausted"}}"#,
                "quota_exhausted",
            ),
            (
                400,
                r#"{"error":{"message":"monthly budget exceeded"}}"#,
                "quota_exhausted",
            ),
            (
                422,
                r#"{"error":{"code":"quota_exhausted","message":"budget exceeded for 模型-mini"}}"#,
                "quota_exhausted",
            ),
            (502, r#"{"error":{"message":"bad gateway"}}"#, "http_502"),
            (503, "<html>unavailable</html>", "http_503"),
            (529, r#"{"error":{"type":"overloaded_error"}}"#, "http_529"),
        ] {
            let ct = if body.starts_with('{') {
                json
            } else {
                "text/html"
            };
            let (reason, bytes) = classified(status, ct, body, true).await;
            assert_eq!(reason, Some(want), "{status} {body}");
            assert_eq!(bytes, body.as_bytes());
        }
    }

    #[tokio::test]
    async fn qa_pr294_r4_one_priority_order_decides_every_layer() {
        let cases: [(u16, &str, Option<&str>); 22] = [
            // 237/243, 238/244: a rate limit quoting an old policy error moves.
            (
                429,
                r#"{"error":{"code":"rate_limit_exceeded","message":"Too many requests. Previous error: content_policy_violation."}}"#,
                Some("http_429"),
            ),
            (
                429,
                r#"{"error":{"type":"rate_limit_error","message":"Monthly quota exhausted. Last error: content_policy_violation."}}"#,
                Some("http_429"),
            ),
            (
                429,
                r#"{"error":{"code":"too_many_requests","message":"content_policy_violation earlier"}}"#,
                Some("http_429"),
            ),
            (
                429,
                r#"{"error":{"code":"throttled","message":"Your request was rejected by the safety system."}}"#,
                Some("http_429"),
            ),
            (
                502,
                r#"{"error":{"code":"rate_limit_exceeded","message":"Previous error: content_policy_violation."}}"#,
                Some("http_502"),
            ),
            // 246, 247: 402 parameter errors stay; `billing_address` is a field.
            (
                402,
                r#"{"error":{"type":"invalid_request_error","param":"thinking.budget_tokens","code":"invalid_budget_tokens","message":"Thinking budget exceeded max_tokens."}}"#,
                None,
            ),
            (
                402,
                r#"{"detail":{"code":"invalid_parameter","message":"billing_address must be a string"}}"#,
                None,
            ),
            (
                402,
                r#"{"error":{"message":"billing_address must be a string"}}"#,
                None,
            ),
            // 245, 248: real 402 billing still moves.
            (
                402,
                r#"{"error":{"code":"payment_required","message":"Subscription expired."}}"#,
                Some("quota_exhausted"),
            ),
            (
                402,
                r#"{"response":{"error":{"code":"insufficient_credits","message":"Payment required."}}}"#,
                Some("quota_exhausted"),
            ),
            (
                402,
                r#"{"error":{"message":"Billing issue: payment failed."}}"#,
                Some("quota_exhausted"),
            ),
            // 254/260: an account ruling under an outer refusal wins.
            (
                429,
                r#"{"error":{"code":"content_policy_violation","cause":{"error":{"code":"account_disabled","message":"Your account has been suspended."}}}}"#,
                Some("http_429"),
            ),
            (
                502,
                r#"{"error":{"code":"content_policy_violation","cause":{"error":{"code":"account_disabled","message":"Your account has been suspended."}}}}"#,
                Some("http_502"),
            ),
            (
                502,
                r#"{"error":{"code":"relay","message":"upstream: {\"error\":{\"code\":\"content_filter\",\"cause\":{\"code\":\"insufficient_quota\"}}}"}}"#,
                Some("http_502"),
            ),
            // 252/258: a refusal nested alone still stays.
            (
                429,
                r#"{"detail":{"cause":{"error":{"code":"content_policy_violation","message":"Your request was rejected by the safety system."}}}}"#,
                None,
            ),
            // 255/261: the no-charge clause goes, the refusal before it stays.
            (
                429,
                r#"{"error":{"message":"Claude safeguards flagged this message, no credits were charged to your account."}}"#,
                None,
            ),
            (
                502,
                r#"{"error":{"message":"Claude safeguards flagged this message, no credits were charged to your account."}}"#,
                None,
            ),
            (
                502,
                r#"{"error":{"message":"No credits were charged, because your account was suspended for content_policy_violation."}}"#,
                Some("http_502"),
            ),
            // 257/263: a moderation outage is the vendor's, not the content's.
            (
                429,
                r#"{"error":{"code":"moderation_backend_failure","message":"Moderation backend unavailable. Try later."}}"#,
                Some("http_429"),
            ),
            (
                502,
                r#"{"error":{"code":"moderation_backend_failure","message":"Moderation backend unavailable. Try later."}}"#,
                Some("http_502"),
            ),
            (
                502,
                r#"{"error":{"code":"content_filter_service_error","message":"x"}}"#,
                Some("http_502"),
            ),
            (
                502,
                r#"{"error":{"message":"Your request was rejected by the safety system. The moderation service is temporarily unavailable."}}"#,
                Some("http_502"),
            ),
        ];
        for (status, body, want) in cases {
            for subscription in [true, false] {
                if status == 402 && !subscription && want == Some("quota_exhausted") {
                    continue;
                }
                let (reason, bytes) =
                    classified(status, "application/json", body, subscription).await;
                assert_eq!(reason, want, "{status} {body} subscription={subscription}");
                assert_eq!(bytes, body.as_bytes());
            }
        }
    }

    #[test]
    fn disclaimer_clauses_go_but_their_sentence_stays() {
        assert_eq!(
            cleaned_sentences(
                "Claude safeguards flagged this message, no credits were charged to your account."
            ),
            ["claude safeguards flagged this message"]
        );
        // The cause clause is kept and still rules on the account.
        let caused =
            cleaned_sentences("No credits were charged, because your account was suspended.");
        assert_eq!(caused, ["because your account was suspended"]);
        assert!(account_ruling_sentences(&caused));
        assert!(cleaned_sentences("No credits were charged to your account.").is_empty());
        assert!(billing_words("payment required"));
        assert!(!billing_words("billing_address must be a string"));
        assert!(body_signals(br#"{"error":{"code":"moderation_backend_failure"}}"#).member());
        assert!(!refusal_code("moderation_backend_failure"));
        assert!(!body_signals(br#"{"error":{"code":"upstream_error"}}"#).member());
        assert!(rate_limit_code("rate_limit_exceeded"));
    }

    /// Wraps `inner` under `path`, outermost key first: `["detail", "error"]`
    /// gives `{"detail":{"error":inner}}`.
    fn nest(path: &[&str], inner: Value) -> Value {
        path.iter()
            .rev()
            .fold(inner, |acc, key| json!({ *key: acc }))
    }

    #[tokio::test]
    async fn every_container_path_decides_alike() {
        let paths: [&[&str]; 9] = [
            &["error"],
            &["detail"],
            &["response", "error"],
            &["detail", "error"],
            &["error", "cause", "error"],
            &["detail", "cause", "error"],
            &["error", "cause", "detail", "error"],
            &["response", "error", "cause", "error"],
            &["error", "cause", "response", "error"],
        ];
        let refusal = json!({"code":"content_policy_violation","message":"Your request was rejected by the safety system."});
        let disabled = json!({"code":"account_disabled","message":"Your account was suspended."});
        let quota = json!({"code":"quota_exhausted","message":"Monthly quota exhausted."});
        for path in paths {
            let body = nest(path, refusal.clone()).to_string();
            for status in [429, 502] {
                let (reason, bytes) = classified(status, "application/json", &body, true).await;
                assert_eq!(reason, None, "{status} {body}");
                assert_eq!(bytes, body.as_bytes());
            }
            // The same refusal with an account ruling at this path under it.
            let mut outer = refusal.clone();
            outer["cause"] = nest(path, disabled.clone());
            let body = json!({ "error": outer }).to_string();
            assert!(body_signals(body.as_bytes()).account_disabled, "{body}");
            assert!(!content_refusal(body.as_bytes()), "{body}");
            for (status, want) in [(429, "http_429"), (502, "http_502")] {
                let (reason, _) = classified(status, "application/json", &body, true).await;
                assert_eq!(reason, Some(want), "{status} {body}");
            }
            // A quota code at this path moves at every request-error status.
            let body = nest(path, quota.clone()).to_string();
            assert!(structured_quota(body.as_bytes()), "{body}");
            for status in [400, 402, 403, 409, 422] {
                let (reason, _) = classified(status, "application/json", &body, true).await;
                assert_eq!(reason, Some("quota_exhausted"), "{status} {body}");
            }
        }
    }

    #[tokio::test]
    async fn which_layer_wraps_which_never_flips_the_verdict() {
        let pairs: [(&str, &str, Option<&str>); 5] = [
            (
                "invalid_parameter",
                "quota_exhausted",
                Some("quota_exhausted"),
            ),
            ("upstream_error", "quota_exhausted", Some("quota_exhausted")),
            ("invalid_parameter", "content_policy_violation", None),
            // An account code is a member failure, but only a 403 carries
            // a status reason for it here.
            (
                "content_policy_violation",
                "account_disabled",
                Some("http_403"),
            ),
            (
                "insufficient_credits",
                "invalid_parameter",
                Some("quota_exhausted"),
            ),
        ];
        for (a, b, want) in pairs {
            for (outer, inner) in [(a, b), (b, a)] {
                for path in [
                    &["cause", "error"][..],
                    &["detail", "error"],
                    &["cause", "detail", "error"],
                ] {
                    let mut top = json!({"code": outer});
                    let nested = nest(path, json!({"code": inner}));
                    for (k, v) in nested.as_object().unwrap() {
                        top[k] = v.clone();
                    }
                    let body = json!({ "error": top }).to_string();
                    for status in [400, 402, 403, 409, 422] {
                        let (reason, _) = classified(status, "application/json", &body, true).await;
                        // A subscription 403 that names no member failure
                        // keeps its status reason, as before.
                        let want = match want {
                            None | Some("http_403") if status == 403 => Some("http_403"),
                            Some("http_403") => None,
                            w => w,
                        };
                        assert_eq!(reason, want, "{status} {body}");
                    }
                }
            }
        }
    }

    #[test]
    fn error_tree_walk_is_bounded() {
        // Deeper than the walk: the innermost refusal is never read.
        let mut deep = json!({"code":"content_policy_violation"});
        for _ in 0..40 {
            deep = json!({ "cause": deep });
        }
        assert!(!content_refusal(
            json!({ "error": deep }).to_string().as_bytes()
        ));
        // Wide: at most MAX_ERROR_NODES objects are read.
        let mut seen = 0;
        let wide = json!({"error": (0..1000).map(|_| json!({"code":"x"})).collect::<Vec<_>>()});
        walk_error_tree(&wide, &mut |_| seen += 1);
        assert!(seen <= MAX_ERROR_NODES, "{seen}");
        let mut seen = 0;
        let mut fan = json!({"code":"x"});
        for _ in 0..8 {
            fan = json!({"error": fan.clone(), "detail": fan.clone(), "response": fan.clone(), "cause": fan});
        }
        walk_error_tree(&fan, &mut |_| seen += 1);
        assert_eq!(seen, MAX_ERROR_NODES);
    }

    #[test]
    fn rate_limit_scope_reads_every_layer_and_account_failures_win() {
        let headers = reqwest::header::HeaderMap::new();
        let scope = |body: &Value| {
            read_error_body(body.to_string().as_bytes())
                .rate_limit_scoped_to_model("x1", true, &headers)
        };
        let plain = json!({"type":"rate_limit_error","message":"Too many requests"});
        let quota = json!({"code":"quota_exhausted","message":"Monthly account quota exhausted."});
        let paths: [&[&str]; 6] = [
            &["error"],
            &["detail", "error"],
            &["response", "error"],
            &["error", "cause", "error"],
            &["detail", "cause", "error"],
            &["error", "cause", "detail", "error"],
        ];
        for path in paths {
            // 296, 297: a plain Claude rate limit at any layer rests the model.
            assert!(scope(&nest(path, plain.clone())), "{path:?}");
            // 299, 300: an account quota beside it, either way round, rests
            // the account.
            let mut outer = plain.clone();
            outer["cause"] = nest(path, quota.clone());
            assert!(!scope(&json!({ "error": outer })), "{path:?}");
            let mut outer = quota.clone();
            outer["cause"] = nest(path, plain.clone());
            assert!(!scope(&json!({ "error": outer })), "{path:?}");
            // 298: the quota alone rests the account.
            assert!(!scope(&nest(path, quota.clone())), "{path:?}");
        }
        // Not Claude: a plain rate limit rests the account.
        let body = nest(&["detail", "error"], plain.clone()).to_string();
        assert!(
            !read_error_body(body.as_bytes()).rate_limit_scoped_to_model("x1", false, &headers)
        );
        // A refusal naming the model rests only it, even beside a quota code.
        let named = json!({"error":{"code":"quota_exhausted","message":"Quota reached for x1."}});
        assert!(scope(&named));
        // A shared window in the words or the claim header rests the account.
        let weekly = json!({"detail":{"error":{"type":"rate_limit_error","message":"Weekly limit reached"}}});
        assert!(!scope(&weekly));
        let mut claim = reqwest::header::HeaderMap::new();
        claim.insert(
            "anthropic-ratelimit-unified-representative-claim",
            "five_hour".parse().unwrap(),
        );
        let body = nest(&["detail", "error"], plain).to_string();
        assert!(!read_error_body(body.as_bytes()).rate_limit_scoped_to_model("x1", true, &claim));
    }

    #[test]
    fn one_reading_gives_the_same_words_as_error_text() {
        for body in [
            r#"{"detail":{"error":{"code":"quota_exhausted","message":"For 模型"}}}"#.as_bytes(),
            b"Too many requests",
            b"data: {\"error\":{\"message\":\"Budget exceeded for gpt-4o\"}}\n\n",
        ] {
            assert_eq!(read_error_body(body).text, error_text(body));
        }
    }
}
