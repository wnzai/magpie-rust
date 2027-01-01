use super::{
    Named, Registration, Result, registration,
    supervisor::{Call, FAILED, PluginSupervisor},
    worker,
};
use crate::share::{constant_time_eq, hash_key};
use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use clap::Args;
use serde_json::{Value, json};
use std::{io, net::SocketAddr, sync::Arc, time::Duration};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore},
    time::{Instant, timeout_at},
};

#[derive(Args)]
pub(in crate::plugin) struct Options {
    #[command(flatten)]
    plugin: Named,
    /// Provider ID declared by the plugin.
    #[arg(long)]
    provider: String,
    /// Explicit loopback address, e.g. 127.0.0.1:3430.
    #[arg(long)]
    listen: SocketAddr,
    /// Dedicated gateway key variable, as used by plugin add --key-env.
    #[arg(long)]
    gateway_key_env: Option<String>,
    /// Explicit upstream API key variable. Requires a separate gateway key.
    #[arg(long, requires = "gateway_key_env")]
    api_key_env: Option<String>,
    /// Use this approved plugin's saved OAuth account.
    #[arg(long, conflicts_with = "api_key_env", requires = "gateway_key_env")]
    oauth: bool,
    /// Total seconds per request, including streaming.
    #[arg(long, default_value_t=60, value_parser=clap::value_parser!(u64).range(1..=600))]
    timeout: u64,
}

#[derive(Default, Clone)]
pub(super) struct Capacity(Option<Arc<Semaphore>>);

impl Capacity {
    pub(super) fn from_manifest(manifest: &Value) -> Self {
        let slots = manifest["magpie"]["maxConcurrency"]
            .as_f64()
            .filter(|n| *n > 0.0 && n.fract() == 0.0)
            .map(|n| Arc::new(Semaphore::new(n.min(1000.0) as usize)));
        Self(slots)
    }

    pub(super) fn acquire(&self) -> std::result::Result<Option<OwnedSemaphorePermit>, StatusCode> {
        self.0
            .as_ref()
            .map(|slots| slots.clone().try_acquire_owned())
            .transpose()
            .map_err(|_| StatusCode::TOO_MANY_REQUESTS)
    }
}

pub(super) fn busy(status: StatusCode) -> Response {
    (status, [(header::RETRY_AFTER, "1")], Json(json!({"error":{"message":"Provider busy, retry later","code":"provider_busy","retryable":true}}))).into_response()
}

const INVALIDATED: &str = "plugin approval invalidated";

struct Host {
    supervisor: PluginSupervisor,
    capacity: Capacity,
    options: Options,
    registration: Registration,
    gateway_hash: [u8; 32],
    api_key: Option<String>,
}

impl Host {
    fn authorized(&self, headers: &HeaderMap) -> bool {
        headers
            .get(header::AUTHORIZATION)
            .and_then(|h| h.to_str().ok())
            .and_then(|s| s.strip_prefix("Bearer "))
            .is_some_and(|key| constant_time_eq(&hash_key(key), &self.gateway_hash))
    }

    fn validate(&self) -> Result<Registration> {
        let mut current = registration(&self.options.plugin.name)?;
        // Only provider options may change without a new approval or restart.
        let options = std::mem::take(&mut current.provider_options);
        if current != self.registration {
            return Err("plugin approval changed, restart the provider host");
        }
        current.approval.check(None)?;
        current.provider_options = options;
        Ok(current)
    }

    fn request(&self) -> Result<(Registration, Value)> {
        let current = self.validate().map_err(|_| {
            self.supervisor.invalidate(&self.options.plugin.name);
            INVALIDATED
        })?;
        let mut request = json!({"provider":self.options.provider,"timeout":self.options.timeout,"key":self.api_key});
        if self.options.oauth {
            super::oauth::attach(
                &mut request,
                &self.options.plugin.name,
                &self.options.provider,
                None,
                &current.approval.sha256,
                true,
            )?;
        }
        Ok((current, request))
    }

    async fn catalog(&self) -> Result<Value> {
        let (current, mut request) = self.request()?;
        let deadline = Instant::now() + Duration::from_secs(self.options.timeout);
        let data = timeout_at(deadline, async {
            super::oauth::renew(
                &self.supervisor,
                &self.options.plugin.name,
                &current,
                &mut request,
                false,
            )
            .await?;
            self.supervisor
                .call(&self.options.plugin.name, &current, "providers", &request)
                .await?
                .receive()
                .await
        })
        .await
        .map_err(|_| "Bun plugin timed out")??;
        if data["loginRequired"] == true {
            return Err(super::oauth::LOGIN);
        }
        super::oauth::update(&request, &data["updatedAuth"])?;
        let models = data["models"].as_array().ok_or("invalid provider models")?;
        let unsupported = data["unsupported"]
            .as_u64()
            .ok_or("invalid provider models")?;
        if models.is_empty() && unsupported > 0 {
            return Err(
                "no compatible Chat or Responses models, expected @ai-sdk/openai or @ai-sdk/openai-compatible",
            );
        }
        if models.is_empty() {
            return Err("provider returned no models");
        }
        let mut rows = Vec::new();
        for entry in models {
            let protocol = match entry["protocol"].as_str() {
                Some(p @ ("chat" | "responses" | "messages")) => p,
                _ => return Err("invalid provider protocol"),
            };
            let id = entry["id"].as_str().ok_or("invalid provider model")?;
            let model = format!("{}/{id}", self.options.provider);
            if !super::super::qualified(&model) {
                return Err("invalid provider model");
            }
            let mut row = json!({"object":"model","id":model,"owned_by":self.options.provider,"magpie_label":id,"magpie_protocol":protocol});
            if let Some(caps) = crate::model_caps::ModelCaps::from_row(entry) {
                caps.publish(&mut row);
            }
            rows.push(row);
        }
        let mut catalog = json!({"object":"list","data":rows,"has_more":false});
        if unsupported > 0 {
            catalog["diagnostic"] = json!(format!(
                "Excluded {unsupported} model(s) with unsupported SDKs. Expected a Chat or Responses model."
            ));
        }
        Ok(catalog)
    }
}

pub(super) fn login_required(name: &str, provider: &str, messages: bool) -> Response {
    let mut message = format!(
        "Plugin '{name}' requires sign-in. Run: magpie-rust plugin host login --name {name}"
    );
    if !provider.is_empty() {
        message.push_str(&format!(" --provider {provider}"));
    }
    plugin_error(
        StatusCode::UNAUTHORIZED,
        messages,
        "plugin_login_required",
        &message,
    )
}

fn plugin_error(status: StatusCode, messages: bool, code: &str, message: &str) -> Response {
    let kind = if messages {
        crate::bridge::messages_kind(status)
    } else {
        crate::bridge::openai_kind(status)
    };
    let mut body = json!({"error":{"message":message,"code":code,"type":kind}});
    if messages {
        body["type"] = json!("error");
    }
    (status, Json(body)).into_response()
}

fn workbuddy_queue_response() -> Response {
    (
        StatusCode::TOO_MANY_REQUESTS,
        Json(crate::plugin::workbuddy_queue_error()),
    )
        .into_response()
}

fn trusted_workbuddy_provider(request: &Value) -> bool {
    matches!(
        request["provider"].as_str(),
        Some("workbuddy") | Some("workbuddy-ai")
    )
}

async fn models(State(host): State<Arc<Host>>, headers: HeaderMap) -> Response {
    if !host.authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let _permit = match host.capacity.acquire() {
        Ok(permit) => permit,
        Err(status) => return busy(status),
    };
    match host.catalog().await {
        Err(INVALIDATED) => StatusCode::SERVICE_UNAVAILABLE.into_response(),
        Ok(data) => Json(data).into_response(),
        Err(super::oauth::LOGIN) => {
            login_required(&host.options.plugin.name, &host.options.provider, false)
        }
        Err(_) => StatusCode::BAD_GATEWAY.into_response(),
    }
}

#[derive(Clone, Copy)]
pub(super) enum Protocol {
    Chat,
    Responses,
    Messages,
}

async fn chat(
    State(host): State<Arc<Host>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    generate(host, headers, body, Protocol::Chat).await
}
async fn responses(
    State(host): State<Arc<Host>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    generate(host, headers, body, Protocol::Responses).await
}
async fn messages(
    State(host): State<Arc<Host>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    generate(host, headers, body, Protocol::Messages).await
}
async fn generate(
    host: Arc<Host>,
    headers: HeaderMap,
    mut body: Value,
    protocol: Protocol,
) -> Response {
    if !host.authorized(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some((provider, id)) = body["model"]
        .as_str()
        .filter(|m| super::super::qualified(m))
        .and_then(|model| model.split_once('/'))
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let valid_input = match protocol {
        Protocol::Chat | Protocol::Messages => body["messages"].is_array(),
        Protocol::Responses => body["input"].is_array() || body["input"].is_string(),
    };
    if provider != host.options.provider
        || !valid_input
        || (body.get("stream").is_some() && !body["stream"].is_boolean())
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    body["model"] = json!(id);
    let permit = match host.capacity.acquire() {
        Ok(permit) => permit,
        Err(status) => return busy(status),
    };
    let stream = body["stream"] == true;
    let (current, mut request) = match host.request() {
        Ok(request) => request,
        Err(super::oauth::LOGIN) => {
            return login_required(
                &host.options.plugin.name,
                &host.options.provider,
                matches!(protocol, Protocol::Messages),
            );
        }
        Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    let call = ProviderCall {
        messages: matches!(protocol, Protocol::Messages),
        supervisor: &host.supervisor,
        name: &host.options.plugin.name,
        current: &current,
        permit,
        deadline: Instant::now() + Duration::from_secs(host.options.timeout),
    };
    let refreshed = match call.renew(&mut request).await {
        Ok(done) => done,
        Err(super::oauth::LOGIN) => {
            return login_required(
                &host.options.plugin.name,
                &host.options.provider,
                matches!(protocol, Protocol::Messages),
            );
        }
        Err(_) => return StatusCode::BAD_GATEWAY.into_response(),
    };
    call.generate(request, &headers, body, protocol, stream, refreshed)
        .await
}

pub(super) struct ProviderCall<'a> {
    pub(super) messages: bool,
    pub(super) supervisor: &'a PluginSupervisor,
    pub(super) name: &'a str,
    pub(super) current: &'a Registration,
    pub(super) permit: Option<OwnedSemaphorePermit>,
    pub(super) deadline: Instant,
}

impl ProviderCall<'_> {
    pub(super) async fn generate(
        self,
        mut request: Value,
        headers: &HeaderMap,
        body: Value,
        protocol: Protocol,
        stream: bool,
        refreshed: bool,
    ) -> Response {
        // Forward only caller metadata. Gateway credentials, cookies, forwarding
        // headers and client API keys must never reach a plugin or its upstream.
        let mut caller = serde_json::Map::new();
        for key in [
            "x-magpie-session-id",
            "x-magpie-caller-agent",
            "x-magpie-caller-name",
            "x-magpie-caller-via",
            "x-request-id",
            match protocol {
                Protocol::Messages => "anthropic-beta",
                Protocol::Chat | Protocol::Responses => "openai-beta",
            },
        ] {
            if let Some(value) = headers.get(key).and_then(|v| v.to_str().ok()) {
                caller.insert(key.into(), json!(value));
            }
        }
        request["headers"] = Value::Object(caller);
        request[match protocol {
            Protocol::Chat => "chat",
            Protocol::Responses => "responses",
            Protocol::Messages => "messages",
        }] = body;
        let name = self.name;
        let messages = self.messages;
        let provider = request["provider"].as_str().unwrap_or_default().to_owned();
        match self.forward(request, stream, protocol, refreshed).await {
            Ok(response) => response,
            Err(super::oauth::LOGIN) => login_required(name, &provider, messages),
            Err("Bun plugin timed out") => StatusCode::GATEWAY_TIMEOUT.into_response(),
            Err(_) => StatusCode::BAD_GATEWAY.into_response(),
        }
    }

    pub(super) async fn renew(&self, request: &mut Value) -> Result<bool> {
        timeout_at(
            self.deadline - Duration::from_millis(50),
            super::oauth::renew(self.supervisor, self.name, self.current, request, false),
        )
        .await
        .map_err(|_| FAILED)?
    }

    async fn fetch(&self, request: &mut Value, refreshed: bool) -> Result<(Call, Value, u64)> {
        let Self {
            supervisor,
            name,
            current,
            ..
        } = self;
        // Return a redacted 502 for a stalled renewal before the outer
        // gateway header deadline turns the entire attempt into a 504.
        let renew_deadline = self.deadline - Duration::from_millis(50);
        loop {
            let mut call = supervisor.call(name, current, "fetch", request).await?;
            let mut reply = call.receive().await?;
            if reply["loginRequired"] == true {
                return Err(super::oauth::LOGIN);
            }
            let head = reply["head"].take();
            let status = head["status"].as_u64().ok_or(FAILED)?;
            super::oauth::update(request, &head["updatedAuth"])?;
            if status != 401 {
                return Ok((call, head, status));
            }
            if !request["session"].is_object()
                || request["retried"] == true
                || refreshed
                || registration(name)? != **current
            {
                return Err(super::oauth::LOGIN);
            }
            drop(call);
            // A loader may have already rotated credentials for this attempt.
            if !head["updatedAuth"].is_null() {
                request["session"]["auth"] = head["updatedAuth"].clone();
            }
            timeout_at(
                renew_deadline,
                super::oauth::renew(supervisor, name, current, request, true),
            )
            .await
            .map_err(|_| FAILED)??;
            request["retried"] = json!(true);
        }
    }

    async fn forward(
        self,
        mut request: Value,
        stream: bool,
        protocol: Protocol,
        refreshed: bool,
    ) -> Result<Response> {
        let deadline = self.deadline;
        timeout_at(deadline, async {
            let (mut call, head, status) = self.fetch(&mut request, refreshed).await?;
            let permit = self.permit;
            let request = &request;
            if (400..=599).contains(&status) {
                if status == 429
                    && head["queueWaiting"] == true
                    && trusted_workbuddy_provider(request)
                {
                    return Ok(workbuddy_queue_response());
                }
                let status = StatusCode::from_u16(status as u16).map_err(|_| FAILED)?;
                let message =
                    crate::plugin::safe_host_message(head["message"].as_str().unwrap_or_default());
                let mut response =
                    plugin_error(status, self.messages, "plugin_upstream_error", &message);
                if let Some(raw) = head["retryAfter"].as_str()
                    && raw.len() <= 64
                    && (raw.parse::<u64>().is_ok()
                        || crate::observability::parse_retry_after_ms(raw, 0, u64::MAX).is_some())
                    && let Ok(value) = raw.parse()
                {
                    response.headers_mut().insert(header::RETRY_AFTER, value);
                }
                return Ok(response);
            }
            let mime = if stream {
                "text/event-stream"
            } else {
                "application/json"
            };
            if status != 200 || head["type"] != mime {
                return Err(FAILED);
            }
            if !stream {
                let mut data = Vec::new();
                while let Some(chunk) = call.chunk().await? {
                    if data.len() + chunk.len() > super::super::LIMIT {
                        return Err(FAILED);
                    }
                    data.extend(chunk);
                }
                let value: Value = serde_json::from_slice(&data).map_err(|_| FAILED)?;
                let valid = match protocol {
                    Protocol::Chat => value["choices"].is_array(),
                    Protocol::Responses => value["object"] == "response",
                    Protocol::Messages => value["type"] == "message" && value["content"].is_array(),
                };
                if !valid {
                    return Err(FAILED);
                }
                return Ok(Json(value).into_response());
            }
            Ok(stream_response(call, deadline, permit))
        })
        .await
        .map_err(|_| "Bun plugin timed out")?
    }
}

fn stream_response(
    mut call: Call,
    deadline: Instant,
    permit: Option<OwnedSemaphorePermit>,
) -> Response {
    let chunks = async_stream::stream! {
        let _permit = permit;
        loop {
            match timeout_at(deadline,call.chunk()).await {
                Ok(Ok(None)) => break,
                Ok(Ok(Some(chunk))) => yield Ok(Bytes::from(chunk)),
                _ => { drop(call); drop(_permit); yield Err(io::Error::other(FAILED)); return; }
            }
        }
    };
    (
        [(header::CONTENT_TYPE, "text/event-stream")],
        Body::from_stream(chunks),
    )
        .into_response()
}

fn upstream_key(options: &Options) -> Result<Option<String>> {
    let Some(name) = options.api_key_env.as_deref() else {
        return Ok(None);
    };
    let error = "expected a separate MAGPIE_PLUGIN_*_KEY upstream environment variable";
    if options.gateway_key_env.as_deref() == Some(name)
        || !name.starts_with("MAGPIE_PLUGIN_")
        || !name.ends_with("_KEY")
        || !name
            .bytes()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
    {
        return Err(error);
    }
    let key = std::env::var(name).map_err(|_| error)?;
    if key.is_empty() || key.len() > 4096 || !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(error);
    }
    Ok(Some(key))
}

pub(super) async fn auth_methods(plugin: Named) -> Result<Value> {
    let registered = registration(&plugin.name)?;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
    let mut child = worker::start(
        &registered.approval,
        Some(&registered.runtime),
        json!({"authMethods":true,"providerOptions":registered.provider_options}),
        deadline,
    )
    .await?;
    worker::finish(&mut child, deadline).await
}

pub(super) async fn serve(options: Options) -> Result<Value> {
    if !options.listen.ip().is_loopback() || !super::super::safe_name(&options.provider) {
        return Err("expected a loopback listener and a valid provider ID");
    }
    let mut registration = registration(&options.plugin.name)?;
    registration.provider_options.clear();
    let gateway = super::super::bearer(options.gateway_key_env.as_deref())?;
    let api_key = upstream_key(&options)?;
    if api_key.as_deref() == Some(&gateway) {
        return Err("use separate upstream and gateway keys");
    }
    let approval = &registration.approval;
    let (report, manifest) = super::source::review(&approval.path, approval.middleware_entry)?;
    if report["sha256"] != approval.sha256 {
        return Err("plugin source changed, review it again");
    }
    super::snapshots::recover()?;
    let host = Arc::new(Host {
        supervisor: PluginSupervisor::default(),
        capacity: Capacity::from_manifest(&manifest),
        options,
        registration,
        gateway_hash: hash_key(&gateway),
        api_key,
    });
    let listener = tokio::net::TcpListener::bind(host.options.listen)
        .await
        .map_err(|_| "cannot bind provider host")?;
    let addr = listener
        .local_addr()
        .map_err(|_| "cannot read local provider address")?;
    // Authentication and request validation must precede the first Bun launch.
    let app = Router::new()
        .route("/v1/models", get(models))
        .route("/v1/chat/completions", post(chat))
        .route("/v1/responses", post(responses))
        .route("/v1/messages", post(messages))
        .layer(DefaultBodyLimit::max(super::super::LIMIT))
        .with_state(host);
    crate::paths::write_stderr_line(json!({"gateway":format!("http://{addr}")}));
    crate::http_server::serve(listener, app, crate::background::shutdown())
        .await
        .map_err(|_| "provider host failed")?;
    Ok(json!({"stopped":true}))
}

#[cfg(test)]
mod concurrency_tests {
    use super::*;

    #[test]
    fn manifest_bounds_and_default() {
        assert!(Capacity::from_manifest(&json!({})).0.is_none());
        for value in [
            json!(null),
            json!(true),
            json!("1"),
            json!(0),
            json!(-1),
            json!(1.5),
        ] {
            assert!(
                Capacity::from_manifest(&json!({"magpie":{"maxConcurrency":value}}))
                    .0
                    .is_none()
            );
        }
        for (value, expected) in [
            (json!(2.0), 2),
            (json!(1000), 1000),
            (json!(1001), 1000),
            (json!(u64::MAX), 1000),
        ] {
            let capacity = Capacity::from_manifest(&json!({"magpie":{"maxConcurrency":value}}));
            assert_eq!(capacity.0.unwrap().available_permits(), expected);
        }
    }

    #[test]
    fn workbuddy_queue_response_is_stable_and_redacted() {
        let response = workbuddy_queue_response();
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        assert!(!response.headers().contains_key("retry-after"));
        assert!(trusted_workbuddy_provider(
            &json!({"provider":"workbuddy-ai"})
        ));
        assert!(!trusted_workbuddy_provider(&json!({"provider":"other"})));
    }

    #[tokio::test]
    async fn shared_slots_release_on_completion_error_and_cancellation() {
        let capacity = Capacity::from_manifest(&json!({"magpie":{"maxConcurrency":1}}));
        for cancel in [true, false] {
            let permit = capacity.acquire().unwrap();
            let chunks = async_stream::stream! {
                let _permit = permit;
                yield Ok::<_,io::Error>(Bytes::from_static(b"data: hello\n\n"));
            };
            let mut body = Body::from_stream(chunks).into_data_stream();
            use futures_util::StreamExt;
            assert!(body.next().await.unwrap().is_ok());
            let response = busy(capacity.acquire().unwrap_err());
            assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
            assert_eq!(response.headers()[header::RETRY_AFTER], "1");
            if cancel {
                drop(body);
            } else {
                assert!(body.next().await.is_none());
            }
            assert!(capacity.acquire().is_ok());
        }
        let failed = || -> Result<()> {
            let _permit = capacity.acquire().unwrap();
            Err(FAILED)
        };
        assert!(failed().is_err());
        assert!(capacity.acquire().is_ok());
    }
}
