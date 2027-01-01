//! In-process gateway transport. Only model discovery and admitted requests
//! start Bun. Nothing here creates a listener, gateway key or registry file.
use super::super::{qualified, safe_name};
use super::provider::{Capacity, Protocol, ProviderCall, busy, login_required};
use super::supervisor::{FAILED, PluginSupervisor};
use super::{Registration, Result, load, oauth, registration, state_path, valid_name};
use axum::{
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Mutex, time::Duration};
use tokio::time::{Instant, timeout};

#[derive(Default)]
pub(crate) struct Direct {
    supervisor: PluginSupervisor,
    protocols: Mutex<BTreeMap<String, Catalog>>,
    capacities: Mutex<BTreeMap<String, (String, Capacity)>>,
}

struct Catalog {
    digest: [u8; 32],
    models: BTreeMap<String, String>,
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
        let safe = |s: &str| {
            safe_name(s)
                && !s.starts_with('-')
                && !matches!(s, "__proto__" | "constructor" | "prototype")
        };
        (id.len() <= 512
            && !id.contains("..")
            && valid_name(name)
            && safe(name)
            && safe(provider)
            && qualified(rest)
            && !model.split('/').any(|part| part.starts_with('-'))
            && slot.is_none_or(|s| {
                s.split_once('#')
                    .map_or_else(|| safe(s), |(p, key)| p == provider && safe(key))
            }))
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

pub(crate) fn bindable(id: &str) -> bool {
    Target::parse(id).is_some_and(|t| {
        enabled().any(|(name, r)| name == t.name && r.approval.check(None).is_ok())
    })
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

    fn cache_key(name: &str, request: &Value) -> String {
        format!("{}/{}/{}", name, request["provider"], request["account"])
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
        if let Some(rows) = data["models"].as_array() {
            let models = rows
                .iter()
                .filter_map(|row| {
                    Some((
                        row["id"].as_str()?.to_owned(),
                        row["protocol"].as_str()?.to_owned(),
                    ))
                })
                .collect();
            let digest = current.worker_digest()?;
            let mut cache = self.protocols.lock().unwrap();
            let key = Self::cache_key(name, request);
            if cache.len() >= 128 && !cache.contains_key(&key) {
                cache.pop_first();
            }
            cache.insert(key, Catalog { digest, models });
        }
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
                    // Catalog entries cannot select a caller account.
                    if qualified(&model) && direct_id(&model) {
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
        let mut catalogs = stream::iter(enabled())
            .map(|(name, _)| async move {
                (
                    name.clone(),
                    timeout(Duration::from_secs(30), self.discover(&name)).await,
                )
            })
            .buffered(4);
        let mut models = Vec::new();
        let mut failure = None;
        while let Some((name, result)) = catalogs.next().await {
            match result {
                Ok(Ok(rows)) => models.extend(rows),
                Ok(Err(oauth::LOGIN)) => {
                    failure.get_or_insert_with(|| login_required(&name, "", false));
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
        candidate: &mut crate::PreparedCandidate,
        sessions: Option<&mut crate::sessions::HistoryReader<'_>>,
        headers: &HeaderMap,
        seconds: u64,
    ) -> Result<Response> {
        let target = Target::parse(&candidate.model).ok_or(FAILED)?;
        let (current, capacity) = self.checked(target.name).map_err(|_| "disabled")?;
        let permit = match capacity.acquire() {
            Ok(p) => p,
            Err(s) => return Ok(busy(s)),
        };
        let mut body: Value = serde_json::from_slice(&candidate.body).map_err(|_| FAILED)?;
        let valid = match candidate.path.as_str() {
            "/v1/chat/completions" | "/v1/messages" => body["messages"].is_array(),
            "/v1/responses" => body["input"].is_array() || body["input"].is_string(),
            _ => return Err(FAILED),
        };
        if !valid || body.get("stream").is_some_and(|s| !s.is_boolean()) {
            return Ok((StatusCode::BAD_REQUEST, axum::Json(json!({"error":{
                "type":"invalid_request_error","code":"invalid_request","message":"Invalid plugin input or stream flag"
            }}))).into_response());
        }
        let mut stream = body["stream"] == true;
        body["model"] = json!(target.model);
        let mut request = json!({"provider":target.provider,"timeout":seconds,"direct":true});
        // A short account name denotes a slot of this provider.
        let slot = target.slot.map(|s| {
            if oauth::valid_slot(target.provider, s) {
                s.to_owned()
            } else {
                format!("{}#{s}", target.provider)
            }
        });
        oauth::attach(
            &mut request,
            target.name,
            target.provider,
            slot.as_deref(),
            &current.approval.sha256,
            false,
        )?;
        let call = ProviderCall {
            messages: candidate.path == "/v1/messages",
            supervisor: &self.supervisor,
            name: target.name,
            current: &current,
            permit,
            deadline: Instant::now() + Duration::from_secs(seconds),
        };
        let refreshed = call.renew(&mut request).await?;
        // Resolve only an admitted attempt. Unused group members never start Bun.
        let key = Self::cache_key(target.name, &request);
        let digest = current.worker_digest()?;
        let cached = {
            self.protocols
                .lock()
                .unwrap()
                .get(&key)
                .filter(|c| c.digest == digest)
                .and_then(|c| c.models.get(target.model).cloned())
        };
        let native = if let Some(p) = cached {
            p
        } else {
            let data = self.providers(target.name, &current, &request).await?;
            if !data["updatedAuth"].is_null() {
                request["session"]["auth"] = data["updatedAuth"].clone();
            }
            data["models"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|row| row["id"] == target.model)
                .and_then(|row| row["protocol"].as_str())
                .ok_or("disabled")?
                .to_owned()
        };
        let translated = super::super::translate(
            &candidate.path,
            Some(&native),
            || Some(body.take()),
            None,
            sessions,
        );
        let bridge = match translated {
            Ok(Some((_, mode, bytes, streaming, usage))) => {
                body = serde_json::from_slice(&bytes).map_err(|_| FAILED)?;
                stream = streaming;
                Some((mode, usage))
            }
            Err((code, message)) => {
                if candidate.path == "/v1/responses" {
                    return Ok(crate::bridge::responses_reject(code, message));
                }
                return Ok((
                    StatusCode::BAD_REQUEST,
                    [("x-should-retry", "false")],
                    axum::Json(json!({
                        "error":{"type":"invalid_request_error","code":code,"message":message}
                    })),
                )
                    .into_response());
            }
            Ok(None) if candidate.path == "/v1/chat/completions" && native == "responses" => {
                return Ok(crate::bridge::chat_error(StatusCode::BAD_REQUEST));
            }
            Ok(None) => None,
        };
        let protocol = match native.as_str() {
            "chat" => Protocol::Chat,
            "messages" => Protocol::Messages,
            "responses" => Protocol::Responses,
            _ => return Err(FAILED),
        };
        let response = call
            .generate(request, headers, body, protocol, stream, refreshed)
            .await;
        // Leave redacted local errors (including login guidance) in their original
        // envelope. Only a successful upstream response needs bridge decoding.
        if response.status().is_success()
            && let Some((mode, usage)) = bridge
        {
            candidate.mode = Some(mode);
            candidate.streaming = stream;
            candidate.include_usage = usage;
        }
        Ok(response)
    }

    pub(crate) async fn send(
        &self,
        candidate: &mut crate::PreparedCandidate,
        sessions: Option<&mut crate::sessions::HistoryReader<'_>>,
        headers: &HeaderMap,
        seconds: u64,
    ) -> reqwest::Response {
        let response = match self.generate(candidate, sessions, headers, seconds).await {
            Ok(response) => response,
            Err(oauth::LOGIN) => {
                let target = Target::parse(&candidate.model).expect("validated plugin target");
                login_required(
                    target.name,
                    target.provider,
                    candidate.path == "/v1/messages",
                )
            }
            Err("disabled") => StatusCode::NOT_FOUND.into_response(),
            Err(_) => StatusCode::BAD_GATEWAY.into_response(),
        };
        response
            .map(|body| reqwest::Body::wrap_stream(body.into_data_stream()))
            .into()
    }
}
