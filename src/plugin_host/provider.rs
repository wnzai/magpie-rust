use super::{Approval, Named, Registration, Result, registration, worker};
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
    io::{AsyncBufReadExt, AsyncReadExt, BufReader},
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

#[derive(Default)]
struct Capacity(Option<Arc<Semaphore>>);

impl Capacity {
    fn from_manifest(manifest: &Value) -> Self {
        let slots = manifest["magpie"]["maxConcurrency"]
            .as_f64()
            .filter(|n| *n > 0.0 && n.fract() == 0.0)
            .map(|n| Arc::new(Semaphore::new(n.min(1000.0) as usize)));
        Self(slots)
    }

    fn acquire(&self) -> std::result::Result<Option<OwnedSemaphorePermit>, StatusCode> {
        self.0
            .as_ref()
            .map(|slots| slots.clone().try_acquire_owned())
            .transpose()
            .map_err(|_| StatusCode::TOO_MANY_REQUESTS)
    }
}

fn busy(status: StatusCode) -> Response {
    (status, [(header::RETRY_AFTER, "1")], Json(json!({"error":{"message":"Provider busy, retry later","code":"provider_busy","retryable":true}}))).into_response()
}

struct Host {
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

    fn request(&self) -> Result<Value> {
        if registration(&self.options.plugin.name)? != self.registration {
            return Err("plugin approval changed, restart the provider host");
        }
        let mut request = json!({"provider":self.options.provider,"timeout":self.options.timeout,"key":self.api_key});
        if self.options.oauth {
            request["alias"] = json!(self.options.plugin.name);
            request["session"] = super::oauth::credentials(
                &self.options.plugin.name,
                &self.options.provider,
                &self.registration.approval.sha256,
            )?;
        }
        Ok(request)
    }

    async fn catalog(&self) -> Result<Value> {
        let request = self.request()?;
        let data = worker::invoke(
            &self.registration.approval,
            request.clone(),
            self.options.timeout,
        )
        .await?;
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

fn login_required() -> Response {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({"error":{"message":super::oauth::LOGIN}})),
    )
        .into_response()
}

fn workbuddy_queue_response() -> Response {
    (
        StatusCode::TOO_MANY_REQUESTS,
        Json(json!({
            "error": {
                "type": "rate_limit_error",
                "code": "workbuddy_queue_waiting",
                "message": "provider queue is busy; retry later"
            }
        })),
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
        Ok(data) => Json(data).into_response(),
        Err(super::oauth::LOGIN) => login_required(),
        Err(_) => StatusCode::BAD_GATEWAY.into_response(),
    }
}

#[derive(Clone, Copy)]
enum Protocol {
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
    let mut request = match host.request() {
        Ok(request) => request,
        Err(super::oauth::LOGIN) => return login_required(),
        Err(_) => return StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    request[match protocol {
        Protocol::Chat => "chat",
        Protocol::Responses => "responses",
        Protocol::Messages => "messages",
    }] = body;
    let deadline = Instant::now() + Duration::from_secs(host.options.timeout);
    match forward(
        &host.registration.approval,
        request,
        stream,
        protocol,
        permit,
        deadline,
    )
    .await
    {
        Ok(response) => response,
        Err(super::oauth::LOGIN) => login_required(),
        Err("Bun plugin timed out") => StatusCode::GATEWAY_TIMEOUT.into_response(),
        Err(_) => StatusCode::BAD_GATEWAY.into_response(),
    }
}

const FAILED: &str = "provider worker failed";

async fn forward(
    approval: &Approval,
    mut request: Value,
    stream: bool,
    protocol: Protocol,
    permit: Option<OwnedSemaphorePermit>,
    deadline: Instant,
) -> Result<Response> {
    // Bun and native dependencies may write directly to stdout. Use a
    // single-use authenticated channel instead of mixing logs with HTTP bytes.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|_| FAILED)?;
    let token = crate::share::generate_caller_key().map_err(|_| FAILED)?;
    request["port"] = json!(listener.local_addr().map_err(|_| FAILED)?.port());
    request["token"] = json!(token);
    let mut worker = worker::start(approval, request.clone(), deadline).await?;
    let result = timeout_at(
        deadline,
        read_response(&mut worker, listener, &token, stream, protocol, &request),
    )
    .await;
    match result {
        Ok(Ok(Reply::Stream(reader))) => Ok(stream_response(worker, reader, deadline, permit)),
        Ok(Ok(Reply::Complete(response))) => {
            worker.stop().await;
            Ok(response)
        }
        Ok(Err(error)) => {
            worker.stop().await;
            Err(error)
        }
        Err(_) => {
            worker.stop().await;
            Err("Bun plugin timed out")
        }
    }
}

type Reader = BufReader<tokio::net::TcpStream>;
enum Reply {
    Complete(Response),
    Stream(Reader),
}

async fn read_response(
    worker: &mut worker::Worker,
    listener: tokio::net::TcpListener,
    token: &str,
    stream: bool,
    protocol: Protocol,
    request: &Value,
) -> Result<Reply> {
    let socket = tokio::select! {
        biased;
        connection = listener.accept() => connection.map_err(|_|FAILED)?.0,
        _ = worker.wait() => return Err(FAILED),
    };
    drop(listener);
    let mut reader = BufReader::new(socket);
    let mut presented = vec![0; token.len() + 1];
    reader
        .read_exact(&mut presented)
        .await
        .map_err(|_| FAILED)?;
    if presented.pop() != Some(b'\n')
        || !constant_time_eq(
            &hash_key(token),
            &hash_key(std::str::from_utf8(&presented).map_err(|_| FAILED)?),
        )
    {
        return Err(FAILED);
    }
    let mut line = Vec::new();
    (&mut reader)
        .take(if request["session"].is_object() {
            1024 * 1024
        } else {
            1024
        })
        .read_until(b'\n', &mut line)
        .await
        .map_err(|_| FAILED)?;
    let head: Value = serde_json::from_slice(&line).map_err(|_| FAILED)?;
    super::oauth::update(request, &head["updatedAuth"])?;
    let status = head["status"].as_u64().ok_or(FAILED)?;
    if status == 401 && request["session"].is_object() {
        return Err(super::oauth::LOGIN);
    }
    if (400..=599).contains(&status) {
        if status == 429 && head["queueWaiting"] == true && trusted_workbuddy_provider(request) {
            return Ok(Reply::Complete(workbuddy_queue_response()));
        }
        return Ok(Reply::Complete(
            StatusCode::from_u16(status as u16)
                .map_err(|_| FAILED)?
                .into_response(),
        ));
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
        reader
            .take(super::super::LIMIT as u64 + 1)
            .read_to_end(&mut data)
            .await
            .map_err(|_| FAILED)?;
        if data.len() > super::super::LIMIT || !worker.wait().await?.0.success() {
            return Err(FAILED);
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
        return Ok(Reply::Complete(Json(value).into_response()));
    }
    Ok(Reply::Stream(reader))
}

fn stream_response(
    mut worker: worker::Worker,
    mut reader: Reader,
    deadline: Instant,
    permit: Option<OwnedSemaphorePermit>,
) -> Response {
    // Dropping the body on disconnect signals the supervising task.
    let chunks = async_stream::stream! {
        let _permit = permit;
        let mut buffer = vec![0;16*1024];
        loop {
            match timeout_at(deadline,reader.read(&mut buffer)).await {
                Ok(Ok(0)) => break,
                Ok(Ok(count)) => yield Ok(Bytes::copy_from_slice(&buffer[..count])),
                _ => { worker.stop().await; drop(_permit); yield Err(io::Error::other(FAILED)); return; }
            }
        }
        if !matches!(timeout_at(deadline,worker.wait()).await,Ok(Ok((status,_))) if status.success()) {
            worker.stop().await;
            drop(_permit);
            yield Err(io::Error::other(FAILED));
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
    worker::invoke(&registered.approval, json!({"authMethods":true}), 30).await
}

pub(super) async fn serve(options: Options) -> Result<Value> {
    if !options.listen.ip().is_loopback() || !super::super::safe_name(&options.provider) {
        return Err("expected a loopback listener and a valid provider ID");
    }
    let registration = registration(&options.plugin.name)?;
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
    let host = Arc::new(Host {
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
    host.catalog().await?;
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
