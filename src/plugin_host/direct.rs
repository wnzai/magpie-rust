//! In-process gateway transport. Only model discovery and admitted requests
//! start Bun. Nothing here creates a listener, gateway key or registry file.
use super::super::{qualified, safe_name};
use super::provider::{Capacity, Protocol, ProviderCall, busy, login_required};
use super::supervisor::{FAILED, PluginSupervisor};
use super::{Registration, Result, load, oauth, registration, state_path, valid_name};
use axum::{
    body::Bytes,
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Mutex, time::Duration};
use tokio::time::{Instant, timeout};

#[derive(Default)]
pub(crate) struct Direct {
    supervisor: PluginSupervisor,
    capacities: Mutex<BTreeMap<String, (String, Capacity)>>,
}

fn enabled() -> impl Iterator<Item = (String, Registration)> {
    state_path()
        .and_then(|p| load(&p))
        .unwrap_or_default()
        .into_iter()
        .filter(|(name, r)| {
            valid_name(name)
                && r.enabled
                && !r.approval.strategies_only
                && !r.approval.middleware_entry
        })
}

pub(crate) fn available() -> bool {
    enabled().next().is_some()
}

struct Target<'a> {
    name: &'a str,
    provider: &'a str,
    model: &'a str,
    slot: Option<&'a str>,
}

impl<'a> Target<'a> {
    fn parse(id: &'a str) -> Option<Self> {
        let (base, slot) = id
            .rsplit_once('@')
            .map_or((id, None), |(m, s)| (m, Some(s)));
        let (name, rest) = base.split_once('/')?;
        let (provider, model) = rest.split_once('/')?;
        (valid_name(name) && qualified(rest) && slot.is_none_or(|s| oauth::valid_slot(provider, s)))
            .then_some(Self {
                name,
                provider,
                model,
                slot,
            })
    }
}

pub(crate) fn direct_id(id: &str) -> bool {
    Target::parse(id).is_some()
}

// A legacy bridge model may itself contain several slashes. After its
// route is removed, preserve the existing rejection unless a local plugin
// actually owns this prefix. Disabled registrations still return a 404.
pub(in crate::plugin) fn registered(id: &str) -> bool {
    Target::parse(id).is_some_and(|target| {
        state_path()
            .and_then(|p| load(&p))
            .is_ok_and(|entries| entries.contains_key(target.name))
    })
}

impl Direct {
    fn checked(&self, name: &str) -> Result<(Registration, Capacity)> {
        let check = || {
            let current = registration(name)?;
            if current.approval.middleware_entry {
                return Err(FAILED);
            }
            let (report, manifest) = super::source::review(&current.approval.path, false)?;
            if report["sha256"] != current.approval.sha256
                || report["entry"] != json!(current.approval.entry)
            {
                return Err(FAILED);
            }
            let mut capacities = self.capacities.lock().unwrap();
            let digest = &current.approval.sha256;
            let entry = capacities.entry(name.into()).or_default();
            if entry.0 != *digest {
                *entry = (digest.clone(), Capacity::from_manifest(&manifest));
            }
            Ok((current, entry.1.clone()))
        };
        check().inspect_err(|_| self.supervisor.invalidate(name))
    }

    async fn providers(
        &self,
        name: &str,
        current: &Registration,
        request: &Value,
    ) -> Result<Value> {
        let data = self
            .supervisor
            .call(name, current, "providers", request)
            .await?
            .receive()
            .await?;
        if data["loginRequired"] == true {
            return Err(oauth::LOGIN);
        }
        oauth::update(request, &data["updatedAuth"])?;
        Ok(data)
    }

    async fn discover(&self, name: &str) -> Result<Vec<String>> {
        let (current, capacity) = self.checked(name)?;
        let _permit = capacity.acquire().map_err(|_| FAILED)?;
        let ids = self
            .providers(name, &current, &json!({"discover":true}))
            .await?;
        let mut models = Vec::new();
        let mut renewal_error = None;
        for provider in ids["providers"]
            .as_array()
            .ok_or(FAILED)?
            .iter()
            .filter_map(Value::as_str)
            .filter(|p| safe_name(p))
        {
            let mut request = json!({"provider":provider});
            if oauth::attach(
                &mut request,
                name,
                provider,
                None,
                &current.approval.sha256,
                false,
            )
            .is_err()
            {
                continue;
            }
            if let Err(reason) =
                oauth::renew(&self.supervisor, name, &current, &mut request, false).await
            {
                renewal_error = Some(if reason == oauth::LOGIN {
                    reason
                } else {
                    "refresh unavailable"
                });
                continue;
            }
            let Ok(data) = self.providers(name, &current, &request).await else {
                continue;
            };
            for row in data["models"].as_array().into_iter().flatten() {
                if let Some(id) = row["id"].as_str() {
                    let model = format!("{name}/{provider}/{id}");
                    if qualified(&model) {
                        models.push(model)
                    }
                }
            }
        }
        if models.is_empty()
            && let Some(error) = renewal_error
        {
            return Err(error);
        }
        Ok(models)
    }

    // Keep healthy providers visible. If renewal blocked the only catalog,
    // return the same redacted status as the generation path.
    pub(crate) async fn models(&self) -> std::result::Result<Vec<String>, Response> {
        use futures_util::{StreamExt, stream};
        let mut catalogs =
            stream::iter(enabled())
                .map(|(name, _)| async move {
                    timeout(Duration::from_secs(30), self.discover(&name)).await
                })
                .buffered(4);
        let mut models = Vec::new();
        let mut failure = None;
        while let Some(result) = catalogs.next().await {
            match result {
                Ok(Ok(rows)) => models.extend(rows),
                Ok(Err(oauth::LOGIN)) => {
                    failure.get_or_insert_with(login_required);
                }
                Ok(Err("refresh unavailable")) | Err(_) => {
                    failure = Some(StatusCode::BAD_GATEWAY.into_response())
                }
                _ => {}
            }
        }
        if models.is_empty()
            && let Some(response) = failure
        {
            return Err(response);
        }
        Ok(models)
    }

    async fn generate(
        &self,
        id: &str,
        path: &str,
        headers: &HeaderMap,
        bytes: Bytes,
        seconds: u64,
    ) -> Result<Response> {
        let target = Target::parse(id).ok_or(FAILED)?;
        let (current, capacity) = self.checked(target.name).map_err(|_| "disabled")?;
        let permit = match capacity.acquire() {
            Ok(p) => p,
            Err(s) => return Ok(busy(s)),
        };
        let mut body: Value = serde_json::from_slice(&bytes).map_err(|_| FAILED)?;
        let protocol = match path {
            "/v1/chat/completions" => Protocol::Chat,
            "/v1/responses" => Protocol::Responses,
            "/v1/messages" => Protocol::Messages,
            _ => return Err(FAILED),
        };
        let valid = match protocol {
            Protocol::Chat | Protocol::Messages => body["messages"].is_array(),
            Protocol::Responses => body["input"].is_array() || body["input"].is_string(),
        };
        if !valid || body.get("stream").is_some_and(|s| !s.is_boolean()) {
            return Ok(StatusCode::BAD_REQUEST.into_response());
        }
        let stream = body["stream"] == true;
        body["model"] = json!(target.model);
        let mut request = json!({"provider":target.provider,"timeout":seconds});
        oauth::attach(
            &mut request,
            target.name,
            target.provider,
            target.slot,
            &current.approval.sha256,
            false,
        )?;
        let call = ProviderCall {
            supervisor: &self.supervisor,
            name: target.name,
            current: &current,
            permit,
            deadline: Instant::now() + Duration::from_secs(seconds),
        };
        Ok(call
            .generate(request, headers, body, protocol, stream)
            .await)
    }

    pub(crate) async fn send(
        &self,
        id: &str,
        path: &str,
        headers: &HeaderMap,
        bytes: Bytes,
        seconds: u64,
    ) -> reqwest::Response {
        let response = match self.generate(id, path, headers, bytes, seconds).await {
            Ok(response) => response,
            Err(oauth::LOGIN) => login_required(),
            Err("disabled") => StatusCode::NOT_FOUND.into_response(),
            Err(_) => StatusCode::BAD_GATEWAY.into_response(),
        };
        response
            .map(|body| reqwest::Body::wrap_stream(body.into_data_stream()))
            .into()
    }
}
