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
            self.diagnostic_upstream()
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
    // A relay may wrap the vendor's content refusal in a 5xx JSON error
    // (yetone/magpie#10216). Read that bounded body only to keep such a
    // refusal off every other member; any other 5xx keeps its reason.
    if status >= 500 && is_json {
        let (response, peeked) = peek_error_body(response, idle_timeout).await;
        if peeked.as_deref().is_some_and(content_refusal) {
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
    let text = peeked.as_deref().map(error_text);
    // The vendor's account ruling is about the member, never the content.
    if subscription && text.as_deref().is_some_and(account_disabled) {
        return (response, Some("account_disabled"), false);
    }
    // The vendor's safety filter refused what the request says: every
    // member would be refused it alike, so nobody fails over or rests.
    if peeked.as_deref().is_some_and(content_refusal) {
        return (response, None, false);
    }
    // A validation message may mention an exceeded context budget. An
    // explicit parameter or context-window error takes precedence over
    // allowance keywords at any request-error status.
    if matches!(status, 400 | 409 | 422)
        && (peeked.as_deref().is_some_and(validation_error)
            || text.as_deref().is_some_and(context_overflow))
    {
        return (response, None, false);
    }
    let quota = text.as_deref().is_some_and(|text| {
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
    });
    let result = if quota || subscription && text.as_deref().is_some_and(plan_exhausted) {
        Some("quota_exhausted")
    } else if subscription && status == 403 {
        Some("http_403")
    } else {
        None
    };
    let model_scoped = result == Some("quota_exhausted")
        && model
            .is_some_and(|name| model_scoped_limit(peeked.as_deref().unwrap_or_default(), name));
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

fn parameter_error(value: &Value) -> bool {
    let error = &value["error"];
    if error["type"] == "invalid_request_error"
        && error["param"]
            .as_str()
            .is_some_and(|param| !param.trim().is_empty())
    {
        return true;
    }
    [
        &value["error"]["code"],
        &value["error"]["type"],
        &value["detail"]["code"],
        &value["code"],
    ]
    .iter()
    .any(|field| {
        matches!(
            field.as_str(),
            Some("invalid_parameter" | "unsupported_parameter" | "context_length_exceeded")
        )
    })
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

// Only inspect a completed, bounded probe. Do not consume the replay stream.
fn validation_error(body: &[u8]) -> bool {
    error_values(body).iter().any(parameter_error)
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
const REFUSAL_CODES: [&str; 22] = [
    "refusal",
    "safety_refusal",
    "safeguards",
    "content_filter",
    "content-filter",
    "content_filtered",
    "content_policy_violation",
    "content_policy_rejected",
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
    "RECITATION",
    "responsible_ai_policy_violation",
];

fn refusal_code(code: &str) -> bool {
    let code = code.trim();
    if REFUSAL_CODES.contains(&code) || code.ends_with("SensitiveContentDetected") {
        return true;
    }
    // OpenAI's `cyber_policy`, `bio_policy`: a single lowercase word and
    // `_policy`, as yetone/magpie's `policyCode`.
    code.strip_suffix("_policy")
        .is_some_and(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_lowercase()))
}

/// Anthropic's safeguards/AUP refusal and content filtering, and OpenAI's
/// "rejected by the safety system", read only from the error's own message.
fn refusal_message(message: &str) -> bool {
    let m = message.trim().to_lowercase();
    if m.contains("account") || m.contains("organization") || m.contains("api key") {
        return false;
    }
    m.contains("safeguards flagged this message")
        || m.contains("anthropic.com/legal/aup")
        || m.contains("request was refused by anthropic")
        || m.trim_end_matches('.')
            .ends_with("output blocked by content filtering policy")
        || m.contains("rejected by the safety system")
        || m.contains("rejected as a result of our safety system")
        || m.contains("content_policy_violation")
        || m.contains("content_policy_rejected")
}

fn refusal_value(value: &Value, depth: u8) -> bool {
    let error = match &value["error"] {
        Value::Object(_) => &value["error"],
        _ => value,
    };
    let codes = [
        &error["code"],
        &error["type"],
        &error["status"],
        &value["code"],
        &value["type"],
        &value["detail"]["code"],
    ];
    if codes.iter().filter_map(|v| v.as_str()).any(refusal_code) {
        return true;
    }
    let Some(message) = error["message"]
        .as_str()
        .or(value["message"].as_str())
        .or(value["error"].as_str())
        .or(value["detail"].as_str())
    else {
        return false;
    };
    // A relay may carry the vendor's error object as its message's text.
    if depth < 2
        && let Some(inner) = message.find('{').and_then(|at| {
            serde_json::from_str::<Value>(&message[at..])
                .ok()
                .filter(Value::is_object)
        })
        && refusal_value(&inner, depth + 1)
    {
        return true;
    }
    refusal_message(message)
}

/// The vendor's safety filter refused the request's content, read from a
/// bounded error object's code, type or own message (yetone/magpie
/// `policyRefusal`): not the account at fault, so no member fails over or
/// rests for it, and the client gets the vendor's answer as is.
pub fn content_refusal(body: &[u8]) -> bool {
    error_values(body).iter().any(|v| refusal_value(v, 0))
}

/// Lowercased error words of a small JSON (or plain-text) error body.
pub fn error_text(buf: &[u8]) -> String {
    serde_json::from_slice::<Value>(buf)
        .ok()
        .as_ref()
        .map(|v| {
            [
                &v["error"]["code"],
                &v["error"]["message"],
                &v["error"]["type"],
                &v["error"],
                &v["message"],
                &v["error"]["status"],
                &v["detail"],
                &v["detail"]["code"],
                &v["detail"]["message"],
                &v["code"],
            ]
            .into_iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(" ")
        })
        .unwrap_or_else(|| String::from_utf8_lossy(buf).into_owned())
        .to_lowercase()
}

pub(crate) const MAX_ERROR_PEEK_BYTES: usize = 64 * 1024;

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
    // only refines cooldown scope. Bound that extra wait independently of
    // the idle timeout on a body we may still have to forward intact.
    let idle_timeout = if rate_limited {
        idle_timeout.min(std::time::Duration::from_millis(250))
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

/// Claude subscriptions can return a plain rate_limit_error for a single
/// model. Shared usage windows and balance failures still affect the account.
/// This inference does not apply to API keys or other OAuth providers.
pub(crate) fn claude_model_rate(body: &[u8], headers: &reqwest::header::HeaderMap) -> bool {
    static SHARED: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"5.?hour|five.?hour|session|weekly|7.?day|seven.?day|usage limit|your limit",
            r"|organization|overage|extra usage|credit|balance|budget|billing|quota",
            r"|account|monthly|daily|spend|usage_limit|insufficient|[57] ?(?:小时|天)",
        ))
        .expect("static regex")
    });
    if let Some(claim) = headers.get("anthropic-ratelimit-unified-representative-claim")
        && ["five_hour", "seven_day", "overage", "session", "weekly"]
            .iter()
            .any(|v| claim.as_bytes().eq_ignore_ascii_case(v.as_bytes()))
    {
        return false;
    }
    let Ok(value) = serde_json::from_slice::<Value>(body) else {
        return false;
    };
    let error = &value["error"];
    error["type"] == "rate_limit_error"
        && error["code"].is_null()
        && error["message"]
            .as_str()
            .is_some_and(|v| !v.trim().is_empty() && !SHARED.is_match(&v.to_lowercase()))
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
pub fn model_scoped_limit(body: &[u8], model: &str) -> bool {
    static POOL: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(concat!(
            r"\b(?:individual|third-party) quota reached\b",
            r"|\bexhausted your capacity on this model\b",
            r"|\bantigravity quota (?:or rate limit )?reached\b",
            r"|\bantigravity rate limited\b",
        ))
        .expect("static regex")
    });
    let text = error_text(body);
    if POOL.is_match(&text) {
        return true;
    }
    let model = model.trim().to_lowercase();
    if model.is_empty() {
        return false;
    }
    names_model(&text, &model)
        || model
            .rsplit_once('/')
            .is_some_and(|(_, bare)| !bare.is_empty() && names_model(&text, bare))
}

/// `name` appears in `text` as a whole model id: not as the prefix of a longer
/// id (`gpt-4o` in `gpt-4o-mini`) and not as a suffix. A sentence-ending `.`
/// or `:` still ends the id.
fn names_model(text: &str, name: &str) -> bool {
    let id_byte = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.');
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
        if let Some(&b) = bytes.get(end)
            && id_byte(b)
            && !(b == b'.' && bytes.get(end + 1).is_none_or(|n| !id_byte(*n)))
        {
            continue;
        }
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let response: Response = axum::http::Response::builder()
            .status(status)
            .header("content-type", content_type)
            .body(reqwest::Body::from(body.to_owned()))
            .unwrap()
            .into();
        let (response, reason, _) = classify_for_failover_with_model(
            response,
            subscription,
            std::time::Duration::from_secs(2),
            Some("模型"),
        )
        .await;
        (reason, response.bytes().await.unwrap().to_vec())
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
}
