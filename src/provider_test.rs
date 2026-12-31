use std::time::{Duration, Instant};

use axum::{
    body::Bytes,
    http::{HeaderMap, HeaderValue, StatusCode, header},
};
use clap::{Args as ClapArgs, Parser};
use serde_json::{Value, json};

use crate::{
    Cli, Command, GATEWAY_UA, block_patterns, decompress, is_json_media_type, ledger,
    prepare_candidate_with_key, pricing, provider_user_agent, read_validated_json_body,
    registry::{self, AuthMode, Protocol, QuotaReset},
    response_media_type, sessions, share,
    upstream_proxy::UpstreamProxy,
    usage::Tokens,
};

const INPUT: &str = "Say OK.";
const OUTPUT_LIMIT: u64 = 16;
const RESPONSE_BYTES: usize = 64 * 1024;

#[derive(ClapArgs)]
pub(crate) struct Args {
    /// Exact provider ID (aliases and routing groups are not accepted).
    provider: String,
    /// Exact model ID listed under this provider.
    #[arg(long)]
    model: String,
    /// One-based slot in the provider's saved, deduplicated key list.
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
    key_slot: u32,
}

pub(crate) fn run(args: Args) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "cannot initialize connection test")?;
    runtime.block_on(probe(args)).map_err(str::to_owned)
}

async fn probe(args: Args) -> Result<(), &'static str> {
    let config = match Cli::try_parse_from(["magpie-rust", "serve"]) {
        Ok(Cli {
            command: Command::Serve(config),
            ..
        }) => config,
        _ => return Err("cannot load connection test limits"),
    };
    let registry = registry::load().map_err(|_| "cannot load provider registry")?;
    if config.require_key_local || registry.share.require_key_local {
        return Err("connection test is unavailable when local caller keys are required");
    }
    let provider = registry
        .providers
        .get(&args.provider)
        .filter(|provider| provider.enabled)
        .ok_or("connection test requires an enabled provider ID")?;
    if args.model.trim().is_empty()
        || args.model.contains('*')
        || !provider.models.contains(&args.model)
    {
        return Err("connection test requires a model explicitly listed by the provider");
    }
    // An unresolved or changed env reference can shift runtime slots. Limit this
    // command to providers whose entire slot order is defined by stored values.
    if provider.auth != AuthMode::ApiKey
        || provider.oauth.is_some()
        || provider.api_key_env.is_some()
        || provider
            .api_key
            .iter()
            .chain(&provider.api_keys)
            .any(|key| {
                let key = key.trim();
                key.starts_with("env:") || key.starts_with('$')
            })
    {
        return Err("connection test requires unambiguous saved API key slots");
    }
    let keys = provider.resolve_api_keys();
    let total = keys.len();
    let slot = args.key_slot as usize;
    let key = keys
        .into_iter()
        .nth(slot - 1)
        .ok_or("requested API key slot is not configured")?;

    let (route, payload) = request(provider.protocol, &args.model);
    let body = Bytes::from(payload.to_string());
    let mut payload = Some(payload);
    let sessions = sessions::SessionStore::open(sessions::SessionConfig::default());
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    if let Some(guard) = block_patterns::load().map_err(|_| "cannot load request guard")?
        && guard
            .reject(route, &headers, &body, &mut payload, false, &sessions)
            .is_some()
    {
        return Err("connection test input rejected by the request guard");
    }
    if let Some(agent) =
        provider_user_agent(provider, None).map_err(|_| "cannot prepare provider request")?
    {
        headers.insert(header::USER_AGENT, agent);
    }
    let slot_label = if total > 1 { Some((slot, total)) } else { None };
    let candidate = registry::Candidate {
        provider: provider.clone(),
        model: args.model.clone(),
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
        &sessions,
        Some(key),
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
        return Err("connection test exceeds the configured request size limit");
    }
    let proxy = UpstreamProxy::load_effective().map_err(|_| "cannot load upstream proxy")?;
    let timeout = Duration::from_secs(config.upstream_timeout_secs.min(30));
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

    let dir = ledger::ledger_dir().ok_or("connection test requires a persistent usage ledger")?;
    let _profile = ledger::lock_probe_profile(Some(&dir), true)
        .map_err(|_| "connection test needs an inactive gateway and exclusive profile access")?
        .ok_or("connection test requires a persistent usage ledger")?;
    let ledger =
        ledger::UsageLedger::try_open(Some(dir)).map_err(|_| "cannot open the usage ledger")?;
    if !ledger.flush().is_persisted() {
        return Err("cannot verify usage ledger persistence");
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
            return Err("connection test exceeds the configured provider budget");
        }
    }

    let ctx = ledger::RecordContext {
        provider: args.provider,
        group: None,
        agent: "generic".into(),
        client: "Provider Test".into(),
        caller: None,
        price: pricing::resolve_price_for_auth(
            &registry.pricing_overrides,
            &provider.name,
            Some(&args.model),
            false,
        ),
        model: Some(args.model.clone()),
        request_model: Some(args.model),
        account: slot_label.map(|(slot, total)| format!("key{slot}/{total}")),
        route: route.into(),
        input_bytes,
        ttfb_ms: None,
    };
    let start = Instant::now();
    let result = client
        .post(format!(
            "{}{}",
            prepared.target.as_str().trim_end_matches('/'),
            prepared.path
        ))
        .headers(prepared.headers)
        .body(prepared.body)
        .send()
        .await;
    let (status, error, bytes, tokens) = match result {
        Ok(response) => observe(response, provider.protocol, timeout).await,
        Err(error) if error.is_timeout() => (504, Some("upstream_timeout"), 0, Tokens::default()),
        Err(_) => (502, Some("upstream_transport_error"), 0, Tokens::default()),
    };
    let usage = ledger.record_completion_detailed(
        &ctx,
        status,
        error.is_some(),
        bytes,
        tokens.input(),
        tokens.output(),
        tokens.cache_read(),
        tokens.cache_write(),
        Some(start.elapsed().as_secs_f64() * 1000.0),
    );
    let persisted = ledger.flush().is_persisted();
    let metered = error.is_none();
    let over_limit = metered && tokens.output().is_some_and(|tokens| tokens > OUTPUT_LIMIT);
    let error = error.or(over_limit.then_some("upstream_output_limit_exceeded"));
    println!(
        "{}",
        json!({
            "ok": error.is_none() && persisted, "status": status, "error": error, "attempts": 1,
            "provider": ctx.provider, "model": ctx.model, "key_slot": slot,
            "ledger_persisted": persisted, "input_tokens": usage.input_tokens,
            "output_tokens": usage.output_tokens, "cache_read_tokens": usage.cache_read_tokens,
            "cache_write_tokens": usage.cache_write_tokens, "cost_usd": usage.cost_usd,
            "priced": usage.priced,
            "usage_estimated": metered && (tokens.input().is_none() || tokens.output().is_none()),
        })
    );
    if !persisted {
        return Err("connection test ledger persistence failed");
    }
    error.map_or(Ok(()), |_| Err("provider connection test failed"))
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

async fn observe(
    response: reqwest::Response,
    protocol: Protocol,
    timeout: Duration,
) -> (u16, Option<&'static str>, u64, Tokens) {
    let status = response.status();
    let invalid = || {
        (
            status.as_u16(),
            Some("invalid_upstream_response"),
            0,
            Tokens::default(),
        )
    };
    if !status.is_success() {
        let reason = if status == StatusCode::TOO_MANY_REQUESTS {
            "rate_limited"
        } else {
            "upstream_http_error"
        };
        return (status.as_u16(), Some(reason), 0, Tokens::default());
    }
    if !is_json_media_type(&response_media_type(response.headers())) {
        return invalid();
    }
    let Ok(decoding) = decompress::prepare(&mut response.headers().clone(), false, false) else {
        return invalid();
    };
    let Ok((bytes, value)) =
        read_validated_json_body(response, decoding, RESPONSE_BYTES, timeout).await
    else {
        return invalid();
    };
    let output = match protocol {
        Protocol::Anthropic => &value["content"],
        Protocol::Openai => &value["choices"],
        Protocol::OpenaiResponses => &value["output"],
    };
    if !value["error"].is_null() || !output.is_array() {
        return invalid();
    }
    (
        status.as_u16(),
        None,
        bytes.len() as u64,
        Tokens::from_json(&value),
    )
}
