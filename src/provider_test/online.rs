use std::{future::Future, net::SocketAddr, sync::Arc, time::Duration};

use axum::{
    Json,
    body::to_bytes,
    extract::{ConnectInfo, Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::json;

use super::{Args, Report, probe};
use crate::{Gateway, ledger, observability, registry, status};

pub(crate) const PATH: &str = "/api/provider/test";
const MAX_BYTES: usize = 4096;
const MISSING_API_KEY_ENV_CODE: &str = "missing_api_key_env";
const UNSUPPORTED: &str =
    "online connection test unsupported: requires one compatible, protected local gateway";

#[cfg(not(unix))]
pub(super) async fn request(_: Args) -> Result<Report, String> {
    Err(UNSUPPORTED.to_owned())
}

#[cfg(unix)]
pub(super) async fn request(args: Args) -> Result<Report, String> {
    // Never send a POST to an older gateway: its fallback could proxy the POST.
    let (address, token) = ledger::online_test_endpoint().ok_or(UNSUPPORTED)?;
    let mut token = axum::http::HeaderValue::from_str(&token).map_err(|_| UNSUPPORTED)?;
    token.set_sensitive(true);
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(70))
        .build()
        .map_err(|_| UNSUPPORTED)?;
    let body = serde_json::to_vec(&args).map_err(|_| "invalid connection test request")?;
    if body.len() > MAX_BYTES {
        return Err("connection test request too large".into());
    }
    let response = client
        .post(format!("http://{address}{PATH}"))
        .header(ledger::LOCAL_CONTROL_TOKEN_HEADER, token)
        .header(header::CONTENT_TYPE, "application/json")
        .body(body)
        .send()
        .await
        .map_err(|_| "online connection test unavailable; check the ledger before retrying")?;
    if matches!(
        response.status(),
        StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED
    ) {
        return Err(UNSUPPORTED.to_owned());
    }
    if response.status() == StatusCode::CONFLICT {
        if let Ok(decoding) =
            crate::decompress::prepare(&mut response.headers().clone(), false, false)
            && let Ok((_, value)) = crate::read_validated_json_body(
                response,
                decoding,
                MAX_BYTES,
                Duration::from_secs(3),
            )
            .await
            && value.get("code").and_then(serde_json::Value::as_str)
                == Some(MISSING_API_KEY_ENV_CODE)
        {
            let env_name = tokio::task::spawn_blocking({
                let provider_name = args.provider.clone();
                move || {
                    registry::load().ok().and_then(|reg| {
                        reg.providers
                            .get(&provider_name)
                            .and_then(super::missing_env_var_name)
                            .map(str::to_owned)
                    })
                }
            })
            .await
            .ok()
            .flatten();
            return match env_name {
                Some(name) => Err(format!("environment variable {name} is not set")),
                None => Err("API key environment variable is not set".into()),
            };
        }
        return Err("online connection test refused by the local gateway".into());
    }
    if response.status() != StatusCode::OK {
        return Err("online connection test refused by the local gateway".into());
    }
    let decoding = crate::decompress::prepare(&mut response.headers().clone(), false, false)
        .map_err(|_| "invalid local gateway response")?;
    let (_, value) =
        crate::read_validated_json_body(response, decoding, MAX_BYTES, Duration::from_secs(3))
            .await
            .map_err(|_| "invalid local gateway response")?;
    // A stale listener must never turn the CLI into a raw response printer.
    let report: Report =
        serde_json::from_value(value).map_err(|_| "invalid local gateway response")?;
    if report.attempts != 1
        || report.provider != args.provider
        || report.model.is_empty()
        || args.model.as_deref().is_some_and(|m| report.model != m)
        || report.key_slot != args.key_slot as usize
        || !matches!(
            report.model_status.as_str(),
            "exact" | "recognized_alias" | "missing" | "mismatch"
        )
        || report.verified_model.as_deref().is_some_and(|model| {
            model != report.model
                && ![registry::Protocol::Anthropic, registry::Protocol::Openai]
                    .iter()
                    .any(|protocol| super::dated_snapshot(*protocol, &report.model, model))
        })
        || !matches!(
            report.error.as_deref(),
            None | Some(
                "gateway_blocked"
                    | "upstream_timeout"
                    | "upstream_transport_error"
                    | "rate_limited"
                    | "upstream_http_error"
                    | "invalid_upstream_response"
                    | "upstream_not_completed"
                    | "empty_upstream_output"
                    | "upstream_model_mismatch"
                    | "upstream_model_unconfirmed"
                    | "upstream_output_limit_exceeded"
            )
        )
    {
        return Err("invalid local gateway response".into());
    }
    Ok(report)
}

pub(crate) async fn handler(
    State(state): State<Arc<Gateway>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    request: Request,
) -> Response {
    let headers = request.headers();
    if !state.listen.ip().is_loopback()
        || !status::authorized_local_control(&state, peer, headers)
        || headers
            .get_all(ledger::LOCAL_CONTROL_TOKEN_HEADER)
            .iter()
            .count()
            != 1
        || headers.get_all(header::HOST).iter().count() != 1
        || headers.contains_key(header::ORIGIN)
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    if request.uri().query().is_some()
        || request.uri().authority().is_some()
        || headers
            .get(header::CONTENT_TYPE)
            .is_none_or(|v| v != "application/json")
        || headers.get_all(header::CONTENT_TYPE).iter().count() != 1
        || headers.contains_key(header::CONTENT_ENCODING)
        || headers.contains_key(header::AUTHORIZATION)
        || headers.contains_key(header::COOKIE)
        || headers.contains_key("x-api-key")
        || headers.contains_key("x-magpie-key")
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let Ok(Ok(bytes)) = tokio::time::timeout(
        Duration::from_secs(3),
        to_bytes(request.into_body(), MAX_BYTES),
    )
    .await
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    // Serde also accepts positional arrays for structs. Only the named object
    // is part of this protocol.
    if bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let Ok(args) = serde_json::from_slice::<Args>(&bytes) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    // Keep admission and accounting alive even if the CLI disconnects after dispatch.
    let task = tokio::spawn(async move {
        let _guard = state
            .provider_test_lock
            .try_lock()
            .map_err(|_| "connection test already active".to_owned())?;
        // Recheck the live registration after admission. A second gateway has
        // independent cooldowns and in-memory usage, so its profile is ambiguous.
        let (address, token) = tokio::task::spawn_blocking(ledger::online_test_endpoint)
            .await
            .ok()
            .flatten()
            .ok_or_else(|| UNSUPPORTED.to_owned())?;
        if address != state.listen
            || !crate::share::constant_time_eq(
                &crate::share::hash_key(&token),
                &state.local_control_token_hash,
            )
        {
            return Err(UNSUPPORTED.to_owned());
        }
        probe(args, Some(Arc::clone(&state))).await
    });
    match task.await {
        Ok(Ok(report)) => Json(report).into_response(),
        Ok(Err(reason)) => {
            let body =
                if reason.starts_with("environment variable ") && reason.ends_with(" is not set") {
                    json!({"error": reason, "code": MISSING_API_KEY_ENV_CODE})
                } else {
                    json!({"error": reason})
                };
            (StatusCode::CONFLICT, Json(body)).into_response()
        }
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

pub(super) fn admit(
    state: &Gateway,
    registry: &registry::Registry,
    ctx: &ledger::RecordContext,
    credential: Option<observability::CredentialId>,
) -> Result<(), &'static str> {
    if state.shutdown.is_cancelled()
        || state
            .gate
            .as_ref()
            .is_some_and(|gate| gate.borrow().mode != "active")
        || state.middleware.is_some()
        || state.privacy_enabled(registry)
        || state.share_enabled(registry)
    {
        return Err("online connection test unavailable under the current gateway policy");
    }
    let provider = &ctx.provider;
    // Normal requests have no declared output budget to reserve. Avoid a
    // speculative test against a finite quota while usage is still pending.
    if registry.providers[provider]
        .quota_limit
        .is_some_and(|limit| limit > 0)
        && state.in_flight.snapshot().0 != 0
    {
        return Err("connection test cannot verify the provider budget during active traffic");
    }
    let model = ctx
        .request_model
        .as_deref()
        .ok_or("missing connection test model")?;
    let account = observability::cooldown_key(provider, credential);
    let model_key = observability::model_cooldown_key(provider, model, credential);
    if state.cooldowns.remaining_ms(&account).is_some()
        || state.cooldowns.remaining_ms(&model_key).is_some()
        || state.slow.is_benched(&format!("{provider}/{model}"))
        || state
            .rate_limits
            .snapshot()
            .iter()
            .any(|window| window.provider == *provider && window.remaining == Some(0.0))
    {
        return Err("connection test target is cooling down or rate limited");
    }
    Ok(())
}

pub(super) async fn send(
    state: &Gateway,
    send: impl Future<Output = Result<reqwest::Response, reqwest::Error>>,
) -> Option<Result<reqwest::Response, reqwest::Error>> {
    let mut gate = state.gate.clone();
    let trip = async {
        if let Some(gate) = &mut gate {
            let active = *gate.borrow_and_update();
            let _ = gate
                .wait_for(|current| current.mode != "active" || *current != active)
                .await;
        } else {
            std::future::pending::<()>().await;
        }
    };
    tokio::select! {
        biased;
        _ = state.shutdown.cancelled() => None,
        _ = trip => None,
        result = send => Some(result),
    }
}

pub(super) fn observe_limits(
    state: &Gateway,
    ctx: &ledger::RecordContext,
    credential: Option<observability::CredentialId>,
    response: &reqwest::Response,
) {
    state
        .rate_limits
        .observe_headers(&ctx.provider, response.headers());
    if response.status() == StatusCode::TOO_MANY_REQUESTS {
        state.cooldowns.record_429(
            &observability::cooldown_key(&ctx.provider, credential),
            &ctx.provider,
            ctx.account.as_deref(),
            None,
            None,
            response.headers(),
        );
    }
}
