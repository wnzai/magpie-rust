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
    // A few upstreams encode pre-output budget refusals as a 422 SSE frame.
    // Inspect that bounded body like a JSON 422, while preserving normal SSE
    // responses and ordinary validation errors byte-for-byte.
    if (reason.is_some() || is_event_stream) && !(status == 422 && is_event_stream) {
        let reason = reason.or((status == 403 && subscription).then_some("http_403"));
        return (response, reason, false);
    }
    let (response, peeked) = peek_error_body(response, idle_timeout).await;
    // A validation message may mention an exceeded context budget. An
    // explicit parameter error takes precedence over allowance keywords.
    if status == 422
        && let Some(body) = peeked.as_deref()
        && validation_error(body)
    {
        return (response, None, false);
    }
    let text = peeked.as_deref().map(error_text);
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
    let result = if subscription && text.as_deref().is_some_and(account_disabled) {
        Some("account_disabled")
    } else if quota || subscription && text.as_deref().is_some_and(plan_exhausted) {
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

// Only inspect a completed, bounded probe. Do not consume the replay stream.
fn validation_error(body: &[u8]) -> bool {
    if let Ok(value) = serde_json::from_slice::<Value>(body) {
        return parameter_error(&value);
    }
    let Ok(text) = std::str::from_utf8(body) else {
        return false;
    };
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    normalized.split("\n\n").any(|frame| {
        crate::bridge::extract_sse_data(frame.as_bytes())
            .and_then(|data| serde_json::from_str::<Value>(&data).ok())
            .is_some_and(|value| parameter_error(&value))
    })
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
    let bytes = text.as_bytes();
    let Some(first) = name.chars().next() else {
        return false;
    };
    let mut from = 0;
    while let Some(off) = text[from..].find(name) {
        let start = from + off;
        let end = start + name.len();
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
}
