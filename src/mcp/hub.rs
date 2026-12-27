use super::{MAX_FRAME, Result, VERSIONS, config, error, notification, response, router, valid_id};
use axum::{
    Json, Router,
    body::to_bytes,
    extract::{Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    response::{
        IntoResponse, Response, Sse,
        sse::{Event, KeepAlive},
    },
    routing::any,
};
use futures_util::future::{AbortHandle, Abortable};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::sync::{mpsc, watch};

const SESSION_IDLE: Duration = Duration::from_secs(1800);
const MAX_SESSIONS: usize = 64;
const SESSION: &str = "mcp-session-id";
const VERSION: &str = "mcp-protocol-version";
type Status = StatusCode;
type HttpResult<T> = std::result::Result<T, Status>;

struct Hub {
    on_demand: bool,
    shutdown: watch::Receiver<bool>,
    host: String,
    path: PathBuf,
    tokens: Vec<(String, String)>,
    shared: Arc<router::Shared>,
    lifetime: mpsc::Sender<()>,
    sessions: Mutex<HashMap<String, Session>>,
}

struct Session {
    changes: watch::Sender<u64>,
    listed: watch::Sender<u64>,
    client: String,
    version: String,
    ready: bool,
    last_used: Instant,
    router: Arc<Mutex<router::State>>,
    pending: HashMap<Value, AbortHandle>,
}

impl Session {
    fn publish(&self) -> u64 {
        let state = self.router.lock().unwrap();
        let revision = state.revision();
        self.listed.send_if_modified(|current| {
            if *current == state.listed_revision {
                return false;
            }
            *current = state.listed_revision;
            true
        });
        self.changes.send_if_modified(|current| {
            if *current == revision {
                return false;
            }
            *current = revision;
            true
        });
        revision
    }

    fn stream(&self, headers: &HeaderMap) -> HttpResult<Response> {
        if !accepts(headers, "text/event-stream") {
            return Err(Status::NOT_ACCEPTABLE);
        }
        if self.changes.receiver_count() != 0 {
            return Err(Status::CONFLICT);
        }
        let mut changes = self.changes.subscribe();
        let events = async_stream::stream! {
            // A late subscriber or reconnect must refresh any previously changed catalog.
            // Only the latest revision is retained, never a request or a result.
            yield Ok::<_, std::convert::Infallible>(Event::default().comment("connected"));
            loop {
                if *changes.borrow_and_update() != 0 {
                    let message = notification("notifications/tools/list_changed", json!({}));
                    yield Ok(Event::default().event("message").data(message.to_string()));
                }
                if changes.changed().await.is_err() {
                    break;
                }
            }
        };
        Ok(Sse::new(events)
            .keep_alive(KeepAlive::default())
            .into_response())
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        for handle in self.pending.values() {
            handle.abort();
        }
    }
}

struct Pending {
    hub: Arc<Hub>,
    session: String,
    id: Value,
}

impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(session) = self.hub.sessions.lock().unwrap().get_mut(&self.session) {
            session.pending.remove(&self.id);
            session.last_used = Instant::now();
        }
    }
}

fn tokens(path: &Path, clients: Vec<String>) -> Result<Vec<(String, String)>> {
    let mut tokens = Vec::new();
    for client in clients {
        config::check_client(&client)?;
        let file = path.with_file_name(format!("mcp-hub-{client}.token"));
        let meta = file
            .symlink_metadata()
            .map_err(|_| "missing MCP hub token file")?;
        if !meta.is_file() {
            return Err("expected a regular MCP hub token file");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            // SAFETY: geteuid takes no arguments and has no memory side effects.
            if meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
                return Err("MCP hub token file must be private to its owner");
            }
        }
        let mut token = String::new();
        std::fs::File::open(file)
            .and_then(|file| file.take(67).read_to_string(&mut token))
            .map_err(|_| "cannot read MCP hub token")?;
        let token = token.trim_end_matches(['\r', '\n']);
        if token.len() != 64 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("expected a 32-byte hex MCP hub token");
        }
        let token = token.to_ascii_lowercase();
        if tokens
            .iter()
            .any(|(name, key)| name == &client || key == &token)
        {
            return Err("duplicate MCP hub client or token");
        }
        tokens.push((client, token));
    }
    Ok(tokens)
}

fn session_id() -> HttpResult<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| Status::INTERNAL_SERVER_ERROR)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> HttpResult<Option<&'a str>> {
    let mut values = headers.get_all(name).iter();
    let value = values
        .next()
        .map(|v| v.to_str().map_err(|_| Status::BAD_REQUEST))
        .transpose()?;
    if values.next().is_some() {
        return Err(Status::BAD_REQUEST);
    }
    Ok(value)
}

fn authorize<'a>(hub: &'a Hub, headers: &HeaderMap) -> HttpResult<&'a str> {
    if header(headers, "host")? != Some(&hub.host) || headers.contains_key("origin") {
        return Err(Status::FORBIDDEN);
    }
    let auth = header(headers, "authorization")?.ok_or(Status::UNAUTHORIZED)?;
    let (scheme, token) = auth.split_once(' ').ok_or(Status::UNAUTHORIZED)?;
    if !scheme.eq_ignore_ascii_case("bearer") || token.len() != 64 {
        return Err(Status::UNAUTHORIZED);
    }
    let token = token.to_ascii_lowercase();
    hub.tokens
        .iter()
        .find(|(_, key)| bool::from(key.as_bytes().ct_eq(token.as_bytes())))
        .map(|(client, _)| client.as_str())
        .ok_or(Status::UNAUTHORIZED)
}

fn accepts(headers: &HeaderMap, required: &str) -> bool {
    headers
        .get_all(header::ACCEPT)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|part| {
            part.split(';')
                .next()
                .unwrap_or_default()
                .trim()
                .eq_ignore_ascii_case(required)
        })
}

fn check_post(headers: &HeaderMap) -> HttpResult<()> {
    let mime = header(headers, "content-type")?.unwrap_or_default();
    if !mime
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .eq_ignore_ascii_case("application/json")
    {
        return Err(Status::UNSUPPORTED_MEDIA_TYPE);
    }
    for required in ["application/json", "text/event-stream"] {
        if !accepts(headers, required) {
            return Err(Status::NOT_ACCEPTABLE);
        }
    }
    Ok(())
}

fn initialize(hub: &Hub, client: &str, id: Value, params: &Value) -> HttpResult<Response> {
    if !valid_id(&id)
        || !params["capabilities"].is_object()
        || !params["clientInfo"]["name"].is_string()
        || !params["clientInfo"]["version"].is_string()
        || !params["protocolVersion"].is_string()
    {
        return Err(Status::BAD_REQUEST);
    }
    let reply = router::initialize(id, params, hub.on_demand);
    let version = reply["result"]["protocolVersion"].as_str().unwrap();
    if version == "2024-11-05" {
        return Err(Status::BAD_REQUEST);
    }
    let key = session_id()?;
    let mut sessions = hub.sessions.lock().unwrap();
    if sessions.len() >= MAX_SESSIONS || sessions.contains_key(&key) {
        return Err(Status::SERVICE_UNAVAILABLE);
    }
    let state = router::State::new(
        hub.path.clone(),
        client.into(),
        hub.lifetime.clone(),
        Some(hub.shared.clone()),
        hub.on_demand,
    );
    sessions.insert(
        key.clone(),
        Session {
            changes: watch::channel(0).0,
            listed: watch::channel(0).0,
            client: client.into(),
            version: version.into(),
            ready: false,
            last_used: Instant::now(),
            router: Arc::new(Mutex::new(state)),
            pending: HashMap::new(),
        },
    );
    Ok(([(SESSION, key)], Json(reply)).into_response())
}

async fn handle(State(hub): State<Arc<Hub>>, request: Request) -> Response {
    let mut shutdown = hub.shutdown.clone();
    let result = tokio::select! {
        biased;
        _ = shutdown.wait_for(|closed| *closed) => Err(Status::SERVICE_UNAVAILABLE),
        result = handle_request(&hub, request) => result,
    };
    match result {
        Ok(reply) => reply,
        Err(Status::UNAUTHORIZED) => {
            (Status::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, "Bearer")]).into_response()
        }
        Err(status) => status.into_response(),
    }
}

async fn handle_request(hub: &Arc<Hub>, request: Request) -> HttpResult<Response> {
    let (parts, body) = request.into_parts();
    let headers = &parts.headers;
    let client = authorize(hub, headers)?;
    if parts.uri.query().is_some() || parts.uri.authority().is_some() {
        return Err(Status::BAD_REQUEST);
    }
    if parts.method == Method::GET && !hub.on_demand {
        return Ok((
            Status::METHOD_NOT_ALLOWED,
            [(header::ALLOW, "POST, DELETE")],
        )
            .into_response());
    }
    let key = header(headers, SESSION)?;
    let version = header(headers, VERSION)?;
    if version.is_some_and(|v| !VERSIONS.contains(&v)) {
        return Err(Status::BAD_REQUEST);
    }
    let mut message = if parts.method == Method::POST {
        check_post(headers)?;
        let bytes = tokio::time::timeout(Duration::from_secs(15), to_bytes(body, MAX_FRAME))
            .await
            .map_err(|_| Status::REQUEST_TIMEOUT)?
            .map_err(|_| Status::PAYLOAD_TOO_LARGE)?;
        serde_json::from_slice::<Value>(&bytes).map_err(|_| Status::BAD_REQUEST)?
    } else if matches!(parts.method, Method::DELETE | Method::GET) {
        Value::Null
    } else {
        return Err(Status::METHOD_NOT_ALLOWED);
    };

    if parts.method == Method::POST && !message.is_object() {
        return Err(Status::BAD_REQUEST);
    }
    let id = message["id"].clone();
    let params = message["params"].take();
    let method = message["method"].as_str().unwrap_or_default();
    if parts.method == Method::POST
        && (message["jsonrpc"] != "2.0"
            || method.is_empty()
            || (!params.is_object() && !params.is_null())
            || message.get("result").is_some()
            || message.get("error").is_some())
    {
        return Err(Status::BAD_REQUEST);
    }
    if method == "initialize" {
        if key.is_some() {
            return Err(Status::BAD_REQUEST);
        }
        return initialize(hub, client, id, &params);
    }
    let key = key.ok_or(Status::BAD_REQUEST)?;
    let (state, registration) = {
        let mut sessions = hub.sessions.lock().unwrap();
        let session = sessions
            .get_mut(key)
            .filter(|s| s.client == client)
            .ok_or(Status::NOT_FOUND)?;
        if version.unwrap_or("2025-03-26") != session.version {
            return Err(Status::BAD_REQUEST);
        }
        if parts.method == Method::DELETE {
            sessions.remove(key);
            return Ok(Status::NO_CONTENT.into_response());
        }
        session.last_used = Instant::now();
        if parts.method == Method::GET {
            return session.stream(headers);
        }
        if message.get("id").is_none() {
            match method {
                "notifications/initialized" if !session.ready => session.ready = true,
                "notifications/cancelled" if session.ready && valid_id(&params["requestId"]) => {
                    if let Some(handle) = session.pending.get(&params["requestId"]) {
                        handle.abort();
                    }
                }
                _ if session.ready && method.starts_with("notifications/") => {}
                _ => return Err(Status::BAD_REQUEST),
            }
            return Ok(Status::ACCEPTED.into_response());
        }
        if !valid_id(&id) || session.pending.contains_key(&id) {
            return Err(Status::BAD_REQUEST);
        }
        if method == "ping" {
            return Ok(Json(response(id, json!({}))).into_response());
        }
        if !session.ready {
            return Ok(Json(error(id, -32002, "MCP server not initialized")).into_response());
        }
        if session.pending.len() >= 64 {
            return Err(Status::TOO_MANY_REQUESTS);
        }
        let (handle, registration) = AbortHandle::new_pair();
        session.pending.insert(id.clone(), handle);
        (session.router.clone(), registration)
    };
    let _pending = Pending {
        hub: hub.clone(),
        session: key.into(),
        id: id.clone(),
    };
    let task = async {
        let search = method == "tools/call" && params["name"] == super::demand::FIND;
        let reply = router::dispatch(&state, id.clone(), method.into(), params).await;
        if hub.on_demand {
            let refresh = {
                let sessions = hub.sessions.lock().unwrap();
                let session = sessions.get(key).ok_or(Status::NOT_FOUND)?;
                let revision = session.publish();
                (search && reply.get("result").is_some() && session.changes.receiver_count() > 0)
                    .then(|| (session.listed.subscribe(), revision))
            };
            if let Some((mut listed, revision)) = refresh {
                // Give notification-driven hosts time to refresh before the next model turn.
                // Clients that refresh only after the search result must never deadlock.
                let _ = tokio::time::timeout(
                    Duration::from_millis(250),
                    listed.wait_for(|current| *current >= revision),
                )
                .await;
            }
        }
        Ok::<_, Status>(reply)
    };
    let reply = Abortable::new(task, registration)
        .await
        .unwrap_or_else(|_| Ok(error(id, -32800, "MCP request cancelled")))?;
    Ok(Json(reply).into_response())
}

async fn maintain(hub: &Hub, idle: Duration) {
    let mut timer = tokio::time::interval(Duration::from_secs(1));
    loop {
        timer.tick().await;
        let states = {
            let mut sessions = hub.sessions.lock().unwrap();
            sessions.retain(|_, s| !s.pending.is_empty() || s.last_used.elapsed() < SESSION_IDLE);
            sessions
                .values()
                .map(|s| s.router.clone())
                .collect::<Vec<_>>()
        };
        for state in states {
            state.lock().unwrap().maintain(idle);
        }
        if hub.on_demand {
            for session in hub.sessions.lock().unwrap().values() {
                session.publish();
            }
        }
    }
}

pub(super) async fn serve(
    path: PathBuf,
    clients: Vec<String>,
    port: u16,
    idle: u64,
    on_demand: bool,
) -> Result<()> {
    let tokens = tokens(&path, clients)?;
    config::load(&path)?;
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))
        .await
        .map_err(|_| "cannot bind MCP hub")?;
    let host = listener
        .local_addr()
        .map_err(|_| "cannot read MCP hub address")?
        .to_string();
    let (lifetime, mut closed) = mpsc::channel(1);
    let (stop, stopped) = watch::channel(false);
    let hub = Arc::new(Hub {
        on_demand,
        shutdown: stopped.clone(),
        host,
        path,
        tokens,
        shared: Arc::default(),
        lifetime,
        sessions: Mutex::default(),
    });
    let app = Router::new()
        .route("/mcp", any(handle))
        .with_state(hub.clone());
    let server = axum::serve(listener, app).with_graceful_shutdown(async move {
        let _ = stopped.clone().wait_for(|closed| *closed).await;
    });
    let mut server = std::pin::pin!(std::future::IntoFuture::into_future(server));
    println!("http://{}/mcp", hub.host);
    tokio::select! {
        _ = router::shutdown() => {},
        _ = maintain(&hub, Duration::from_secs(idle)) => {},
        _ = &mut server => return Err("MCP hub stopped unexpectedly"),
    }
    let _ = stop.send(true);
    hub.sessions.lock().unwrap().clear();
    let _ = tokio::time::timeout(Duration::from_secs(1), server).await;
    drop(hub);
    let _ = tokio::time::timeout(Duration::from_secs(2), closed.recv()).await;
    Ok(())
}
