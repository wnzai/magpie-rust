use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    body::Bytes,
    http::{HeaderMap, HeaderValue, StatusCode, header},
};
use clap::{Args as ClapArgs, Parser};
use serde_json::{Value, json};

use crate::{
    Cli, Command, GATEWAY_UA, Gateway, block_patterns, decompress, is_json_media_type, ledger,
    prepare_candidate_with_key, pricing, provider_user_agent, read_validated_json_body,
    registry::{self, AuthMode, Protocol, QuotaReset},
    response_media_type, sessions, share,
    upstream_proxy::UpstreamProxy,
    usage::Tokens,
};

const INPUT: &str = "Say OK.";
const OUTPUT_LIMIT: u64 = 16;
const RESPONSE_BYTES: usize = 64 * 1024;

mod online;
pub(crate) use online::{PATH, handler};

fn default_key_slot() -> u32 {
    1
}

#[derive(ClapArgs, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Args {
    /// Exact provider ID (aliases and routing groups are not accepted).
    provider: String,
    /// Model ID to test (defaults to the provider's first configured or preset model).
    #[arg(long)]
    #[serde(default)]
    model: Option<String>,
    /// One-based slot in the provider's saved, deduplicated key list (default 1).
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..))]
    #[serde(default = "default_key_slot")]
    key_slot: u32,
    /// Explicitly use the authenticated local gateway for this profile.
    #[arg(long)]
    #[serde(skip)]
    online: bool,
    /// Emit machine-readable JSON output (always printed on stdout; accepted for CLI clarity).
    #[arg(long)]
    #[serde(skip)]
    json: bool,
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Report {
    ok: bool,
    status: u16,
    #[serde(default)]
    latency_ms: u64,
    error: Option<String>,
    attempts: u8,
    connected: bool,
    completed: bool,
    provider: String,
    model: String,
    key_slot: usize,
    model_status: String,
    model_verified: bool,
    verified_model: Option<String>,
    ledger_persisted: bool,
    input_tokens: u64,
    output_tokens: u64,
    cache_read_tokens: u64,
    cache_write_tokens: u64,
    cost_usd: Option<f64>,
    priced: bool,
    usage_reported: bool,
    usage_complete: bool,
    reported_total_tokens: Option<u64>,
    usage_estimated: bool,
}

pub(crate) fn run(args: Args) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "cannot initialize connection test")?;
    let report = if args.online {
        runtime
            .block_on(online::request(args))
            .map_err(str::to_owned)
    } else {
        runtime.block_on(probe(args, None))
    }?;
    println!("{}", json!(report));
    if !report.ledger_persisted {
        return Err("connection test ledger persistence failed".into());
    }
    if !report.ok {
        return Err("provider connection test failed".into());
    }
    Ok(())
}

async fn probe(args: Args, gateway: Option<Arc<Gateway>>) -> Result<Report, String> {
    let offline_config;
    let config = if let Some(state) = &gateway {
        &state.config
    } else {
        offline_config = match Cli::try_parse_from(["magpie-rust", "serve"]) {
            Ok(Cli {
                command: Command::Serve(config),
                ..
            }) => config,
            _ => return Err("cannot load connection test limits".into()),
        };
        &offline_config
    };
    // Read the saved registry in the gateway process, failing closed on a broken
    // reload instead of silently probing a cached, superseded key.
    let registry = tokio::task::spawn_blocking(registry::load)
        .await
        .map_err(|_| "cannot load provider registry")?
        .map_err(|_| "cannot load provider registry")?;
    if config.require_key_local || registry.share.require_key_local {
        return Err("connection test is unavailable when local caller keys are required".into());
    }
    let (provider, model) = registry.authorize_probe(&args.provider, args.model.as_deref())?;
    if provider.auth != AuthMode::ApiKey || provider.oauth.is_some() {
        return Err("connection test requires unambiguous saved API key slots".into());
    }
    let has_env_ref = provider.api_key_env.is_some()
        || provider
            .api_key
            .iter()
            .chain(&provider.api_keys)
            .any(|key| {
                let key = key.trim();
                key.starts_with("env:") || key.starts_with('$')
            });
    // Multi-key pools containing env references can shift slot indices when an
    // env var is unset or changes; a single unambiguous env key is safe to probe.
    if has_env_ref && provider.configured_key_count() > 1 {
        return Err("connection test requires unambiguous saved API key slots".into());
    }
    let keys = provider.resolve_api_keys();
    let total = keys.len();
    let slot = args.key_slot as usize;
    let slot_idx = slot.checked_sub(1).ok_or("invalid API key slot")?;
    let key = if total == 0
        && provider.is_loopback()
        && provider.configured_key_count() == 0
        && slot == 1
    {
        None
    } else if let Some(found) = keys.into_iter().nth(slot_idx) {
        Some(found)
    } else {
        if slot == 1 {
            let missing_env = provider
                .api_key_env
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    provider.api_key.as_deref().and_then(|raw| {
                        let trimmed = raw.trim();
                        trimmed
                            .strip_prefix("env:")
                            .or_else(|| trimmed.strip_prefix('$'))
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                    })
                });
            if let Some(env_name) = missing_env {
                return Err(format!("environment variable {env_name} is not set"));
            }
        }
        return Err("requested API key slot is not configured".into());
    };

    let (route, payload) = request(provider.protocol, &model);
    let body = Bytes::from(payload.to_string());
    let mut payload = Some(payload);
    let sessions = sessions::SessionStore::open(sessions::SessionConfig::default());
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    let offline_guard;
    let guard = if let Some(state) = &gateway {
        state.guard.as_ref()
    } else {
        offline_guard = block_patterns::load().map_err(|_| "cannot load request guard")?;
        offline_guard.as_ref()
    };
    if let Some(guard) = guard
        && guard
            .reject(route, &headers, &body, &mut payload, false, &sessions)
            .is_some()
    {
        return Err("connection test input rejected by the request guard".into());
    }
    if let Some(agent) =
        provider_user_agent(provider, None).map_err(|_| "cannot prepare provider request")?
    {
        headers.insert(header::USER_AGENT, agent);
    }
    let slot_label = if total > 1 { Some((slot, total)) } else { None };
    let candidate = registry::Candidate {
        provider: provider.clone(),
        model: model.clone(),
        group: None,
    };
    let mut prepared = prepare_candidate_with_key(
        route,
        route,
        &body,
        payload.as_mut(),
        None,
        &headers,
        None,
        &candidate,
        &mut sessions.reader(),
        key,
        slot_label,
        None,
    )
    .map_err(|_| "cannot prepare provider request")?;
    for name in ["authorization", "x-api-key"] {
        if let Some(value) = prepared.headers.get_mut(name) {
            value.set_sensitive(true);
        }
    }
    let input_bytes = prepared.body.len() as u64;
    if input_bytes > config.max_request_bytes || input_bytes > config.max_task_input_bytes {
        return Err("connection test exceeds the configured request size limit".into());
    }
    let timeout = Duration::from_secs(config.upstream_timeout_secs.min(30));
    let _profile;
    let (client, ledger) = if let Some(state) = &gateway {
        (state.client.clone(), Arc::clone(&state.usage_ledger))
    } else {
        let proxy = UpstreamProxy::load_effective().map_err(|_| "cannot load upstream proxy")?;
        let client = proxy
            .apply_to_builder(
                reqwest::Client::builder()
                    .user_agent(GATEWAY_UA)
                    .redirect(reqwest::redirect::Policy::none())
                    .retry(reqwest::retry::never())
                    .connect_timeout(Duration::from_secs(10))
                    .timeout(timeout),
            )
            .build()
            .map_err(|_| "cannot initialize upstream client")?;

        let dir =
            ledger::ledger_dir().ok_or("connection test requires a persistent usage ledger")?;
        _profile = ledger::lock_probe_profile(Some(&dir), true)
            .map_err(|_| "connection test needs an inactive gateway and exclusive profile access")?
            .ok_or("connection test requires a persistent usage ledger")?;
        let ledger =
            ledger::UsageLedger::try_open(Some(dir)).map_err(|_| "cannot open the usage ledger")?;
        (client, Arc::new(ledger))
    };
    if !flush(&ledger).await {
        return Err("cannot verify usage ledger persistence".into());
    }
    if let Some(limit) = provider.quota_limit.filter(|limit| *limit > 0) {
        let (start, _) = provider
            .quota_reset
            .unwrap_or(QuotaReset::Daily)
            .window(share::now_unix_ms());
        let projected = ledger
            .provider_window_usage(&provider.name, start)
            .saturating_add(ledger::estimate_tokens(input_bytes))
            .saturating_add(OUTPUT_LIMIT);
        if projected > limit {
            return Err("connection test exceeds the configured provider budget".into());
        }
    }

    let mut ctx = ledger::RecordContext {
        provider: args.provider,
        group: None,
        agent: "generic".into(),
        client: "Provider Test".into(),
        caller: None,
        price: None,
        model: None,
        request_model: Some(model),
        account: slot_label.map(|(slot, total)| format!("key{slot}/{total}")),
        route: route.into(),
        input_bytes,
        ttfb_ms: None,
    };
    let _in_flight = if let Some(state) = &gateway {
        online::admit(state, &registry, &ctx, prepared.credential)?;
        Some(state.in_flight.enter(&ctx.provider, &ctx.client))
    } else {
        None
    };
    let start = Instant::now();
    let result = client
        .post(registry::join_upstream_url(
            &prepared.target,
            &prepared.path,
        ))
        .headers(prepared.headers)
        .body(prepared.body)
        .timeout(timeout)
        .send();
    let result = if let Some(state) = &gateway {
        online::send(state, result).await
    } else {
        Some(result.await)
    };
    let observation = match result {
        None => Observation::transport(503, "gateway_blocked"),
        Some(Ok(response)) => {
            if let Some(state) = &gateway {
                online::observe_limits(state, &ctx, prepared.credential, &response);
            }
            observe(response, provider.protocol, timeout).await
        }
        Some(Err(error)) if error.is_timeout() => Observation::transport(504, "upstream_timeout"),
        Some(Err(_)) => Observation::transport(502, "upstream_transport_error"),
    };
    let requested = ctx.request_model.as_deref().unwrap_or_default();
    let (model_status, verified_model) = identify_model(
        &registry,
        &ctx.provider,
        provider.protocol,
        requested,
        observation.model.as_deref(),
    );
    let verified = verified_model.is_some();
    let tokens = observation.tokens;
    let usage_reported = !tokens.is_empty();
    let usage_complete = tokens.input().is_some() && tokens.output().is_some();
    ctx.model = verified_model;
    if usage_complete {
        ctx.price = pricing::resolve_price(
            &registry.pricing_overrides,
            &ctx.provider,
            ctx.model.as_deref(),
        );
    }
    let over_limit = tokens.output().is_some_and(|count| count > OUTPUT_LIMIT);
    let error = observation
        .error
        .or((!verified).then_some(if model_status == "mismatch" {
            "upstream_model_mismatch"
        } else {
            "upstream_model_unconfirmed"
        }))
        .or(over_limit.then_some("upstream_output_limit_exceeded"));
    let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    let latency_ms = elapsed_ms.round().clamp(0.0, u64::MAX as f64) as u64;
    let usage = ledger.record_reported_completion(
        &ctx,
        observation.status,
        error.is_some(),
        observation.bytes,
        tokens,
        elapsed_ms,
    );
    let persisted = flush(&ledger).await;
    let priced = usage_complete && usage.priced && ctx.price.is_some();
    let cost = (priced || (!usage_reported && !(200..300).contains(&observation.status)))
        .then_some(usage.cost_usd);
    Ok(Report {
        ok: error.is_none() && persisted,
        status: observation.status,
        latency_ms,
        error: error.map(str::to_owned),
        attempts: 1,
        connected: observation.connected,
        completed: observation.completed,
        provider: ctx.provider,
        model: ctx.request_model.unwrap_or_default(),
        key_slot: slot,
        model_status: model_status.to_owned(),
        model_verified: verified,
        verified_model: ctx.model,
        ledger_persisted: persisted,
        input_tokens: usage.input_tokens,
        output_tokens: usage.output_tokens,
        cache_read_tokens: usage.cache_read_tokens,
        cache_write_tokens: usage.cache_write_tokens,
        cost_usd: cost,
        priced,
        usage_reported,
        usage_complete,
        reported_total_tokens: tokens.total(),
        usage_estimated: false,
    })
}

async fn flush(ledger: &Arc<ledger::UsageLedger>) -> bool {
    let ledger = Arc::clone(ledger);
    tokio::task::spawn_blocking(move || ledger.flush().is_persisted())
        .await
        .unwrap_or(false)
}

fn request(protocol: Protocol, model: &str) -> (&'static str, Value) {
    match protocol {
        Protocol::Anthropic => (
            "/v1/messages",
            json!({
                "model": model, "messages": [{"role": "user", "content": INPUT}],
                "max_tokens": OUTPUT_LIMIT, "stream": false,
            }),
        ),
        Protocol::Openai => (
            "/v1/chat/completions",
            json!({
                "model": model, "messages": [{"role": "user", "content": INPUT}],
                "max_completion_tokens": OUTPUT_LIMIT, "stream": false,
            }),
        ),
        Protocol::OpenaiResponses => (
            "/v1/responses",
            json!({
                "model": model, "input": INPUT, "max_output_tokens": OUTPUT_LIMIT,
                "stream": false, "store": false,
            }),
        ),
    }
}

struct Observation {
    status: u16,
    connected: bool,
    completed: bool,
    error: Option<&'static str>,
    bytes: u64,
    tokens: Tokens,
    model: Option<String>,
}

impl Observation {
    fn transport(status: u16, error: &'static str) -> Self {
        Self {
            status,
            connected: false,
            completed: false,
            error: Some(error),
            bytes: 0,
            tokens: Tokens::default(),
            model: None,
        }
    }
}

async fn observe(
    response: reqwest::Response,
    protocol: Protocol,
    timeout: Duration,
) -> Observation {
    let status = response.status();
    let mut observed = Observation::transport(status.as_u16(), "invalid_upstream_response");
    observed.connected = true;
    if !status.is_success() {
        observed.error = Some(if status == StatusCode::TOO_MANY_REQUESTS {
            "rate_limited"
        } else {
            "upstream_http_error"
        });
        return observed;
    }
    if !is_json_media_type(&response_media_type(response.headers())) {
        return observed;
    }
    let Ok(decoding) = decompress::prepare(&mut response.headers().clone(), false, false) else {
        return observed;
    };
    let Ok((bytes, value)) =
        read_validated_json_body(response, decoding, RESPONSE_BYTES, timeout).await
    else {
        return observed;
    };
    observed.bytes = bytes.len() as u64;
    observed.tokens = Tokens::from_json(&value);
    observed.model = value["model"]
        .as_str()
        .filter(|model| !model.trim().is_empty())
        .map(str::to_owned);
    observed.error = completion_error(&value, protocol);
    observed.completed = observed.error.is_none();
    observed
}

fn completion_error(value: &Value, protocol: Protocol) -> Option<&'static str> {
    if !value.is_object() || !value["error"].is_null() {
        return Some("invalid_upstream_response");
    }
    if !value["status"].is_null() && value["status"] != "completed" {
        return Some("upstream_not_completed");
    }
    let present = match protocol {
        Protocol::Anthropic => {
            if !matches!(
                value["stop_reason"].as_str(),
                Some("end_turn" | "stop_sequence")
            ) {
                return Some("upstream_not_completed");
            }
            value["type"] == "message"
                && value["role"] == "assistant"
                && has_text_part(&value["content"], "text")
        }
        Protocol::Openai => {
            let Some(choice) = value["choices"]
                .as_array()
                .and_then(|choices| choices.first())
            else {
                return Some("empty_upstream_output");
            };
            if choice["finish_reason"] != "stop" {
                return Some("upstream_not_completed");
            }
            let message = &choice["message"];
            message["role"] == "assistant"
                && message["refusal"].is_null()
                && (nonblank_text(&message["content"])
                    || has_text_part(&message["content"], "text"))
        }
        Protocol::OpenaiResponses => {
            if value["status"] != "completed" || !value["incomplete_details"].is_null() {
                return Some("upstream_not_completed");
            }
            value["output"].as_array().is_some_and(|items| {
                items.iter().any(|item| {
                    item["type"] == "message"
                        && item["role"] == "assistant"
                        && (item["status"].is_null() || item["status"] == "completed")
                        && has_text_part(&item["content"], "output_text")
                })
            })
        }
    };
    (!present).then_some("empty_upstream_output")
}

fn nonblank_text(value: &Value) -> bool {
    value.as_str().is_some_and(|text| !text.trim().is_empty())
}

fn has_text_part(value: &Value, kind: &str) -> bool {
    value.as_array().is_some_and(|parts| {
        parts
            .iter()
            .any(|part| part["type"] == kind && nonblank_text(&part["text"]))
    })
}

fn identify_model(
    registry: &registry::Registry,
    provider: &str,
    protocol: Protocol,
    requested: &str,
    returned: Option<&str>,
) -> (&'static str, Option<String>) {
    let Some(returned) = returned else {
        return ("missing", None);
    };
    if requested == returned {
        return ("exact", Some(requested.to_owned()));
    }
    // A known provider qualifier describes the same route, and is not part of
    // the model name used in the provider's native request and pricing table.
    let normalized = returned
        .split_once('/')
        .filter(|(prefix, _)| {
            *prefix == provider
                || (!registry.providers.contains_key(*prefix)
                    && registry
                        .provider_aliases
                        .get(*prefix)
                        .is_some_and(|name| name == provider))
        })
        .map_or(returned, |(_, model)| model);
    if normalized == requested || dated_snapshot(protocol, requested, normalized) {
        return ("recognized_alias", Some(normalized.to_owned()));
    }
    // A remote error or response may echo arbitrary data in its model field.
    // Only verified identifiers are printed or assigned to a ledger model.
    ("mismatch", None)
}

fn dated_snapshot(protocol: Protocol, requested: &str, returned: &str) -> bool {
    let Some(date) = returned
        .strip_prefix(requested)
        .and_then(|suffix| suffix.strip_prefix('-'))
    else {
        return false;
    };
    let (year, month, day) = match (protocol, date.as_bytes()) {
        (Protocol::Anthropic, [year @ .., m1, m2, d1, d2])
            if requested.starts_with("claude-") && year.len() == 4 =>
        {
            (year, [*m1, *m2], [*d1, *d2])
        }
        (Protocol::Openai | Protocol::OpenaiResponses, [year @ .., b'-', m1, m2, b'-', d1, d2])
            if requested.starts_with("gpt-") && year.len() == 4 =>
        {
            (year, [*m1, *m2], [*d1, *d2])
        }
        _ => return false,
    };
    let number = |bytes: &[u8]| {
        bytes.iter().try_fold(0, |n, byte| {
            byte.is_ascii_digit()
                .then(|| n * 10 + u32::from(byte - b'0'))
        })
    };
    let (Some(year), Some(month), Some(day)) = (number(year), number(&month), number(&day)) else {
        return false;
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    year >= 2020 && (1..=max_day).contains(&day)
}
