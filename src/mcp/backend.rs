use super::{
    Result, VERSIONS,
    config::{Server, Target},
    http, notification, pin, request, stdio,
};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, mpsc};

pub(super) struct Backend {
    pub server: Server,
    hub: bool,
    tokens: Arc<http::Tokens>,
    session: Mutex<Option<Arc<Session>>>,
    lifetime: mpsc::Sender<()>,
    recycle: std::sync::Mutex<Option<Arc<stdio::Completion>>>,
}

enum Wire {
    Stdio(stdio::Wire),
    Http(Arc<http::Wire>),
}

struct Session {
    last_used: std::sync::Mutex<Instant>,
    wire: Wire,
    next: AtomicU64,
    version: String,
    capabilities: Value,
    tools: std::sync::Mutex<Option<HashSet<String>>>,
    lifetime: mpsc::Sender<()>,
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Wire::Http(wire) = &self.wire {
            let wire = wire.clone();
            let version = self.version.clone();
            let lifetime = self.lifetime.clone();
            tokio::spawn(async move {
                wire.close(&version).await;
                drop(lifetime);
            });
        }
    }
}

struct InFlight<'a> {
    session: &'a Session,
    id: u64,
    finished: bool,
}

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        *self.session.last_used.lock().unwrap() = Instant::now();
        if self.finished {
            return;
        }
        let msg = notification("notifications/cancelled", json!({"requestId":self.id}));
        match &self.session.wire {
            Wire::Stdio(wire) => wire.cancel(self.id, msg),
            Wire::Http(wire) => {
                let wire = wire.clone();
                let version = self.session.version.clone();
                let lifetime = self.session.lifetime.clone();
                tokio::spawn(async move {
                    let _ = tokio::time::timeout(
                        std::time::Duration::from_secs(1),
                        wire.notify(&version, msg),
                    )
                    .await;
                    drop(lifetime);
                });
            }
        }
    }
}

impl Session {
    fn closed(&self) -> bool {
        match &self.wire {
            Wire::Stdio(wire) => wire.closed(),
            Wire::Http(wire) => wire.closed(),
        }
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let msg = request(json!(id), method, params);
        let mut pending = InFlight {
            session: self,
            id,
            finished: method == "initialize",
        };
        let mut reply = match &self.wire {
            Wire::Stdio(wire) => wire.exchange(id, msg).await?,
            Wire::Http(wire) => {
                wire.exchange(
                    (method != "initialize").then_some(self.version.as_str()),
                    msg,
                )
                .await?
            }
        };
        pending.finished = true;
        if reply["jsonrpc"] != "2.0"
            || reply["id"] != id
            || reply.get("error").is_some()
            || !reply["result"].is_object()
        {
            return Err("MCP backend returned an error or invalid result");
        }
        Ok(reply["result"].take())
    }

    async fn initialize(&mut self) -> Result<()> {
        let result = self
            .request(
                "initialize",
                json!({
                    "protocolVersion":VERSIONS[0],"capabilities":{},
                    "clientInfo":{"name":"magpie-rust","version":env!("CARGO_PKG_VERSION")}
                }),
            )
            .await?;
        let version = result["protocolVersion"]
            .as_str()
            .filter(|v| VERSIONS.contains(v))
            .ok_or("unsupported MCP backend version")?;
        self.version = version.into();
        self.capabilities = result["capabilities"].clone();
        let msg = notification("notifications/initialized", json!({}));
        match &self.wire {
            Wire::Stdio(wire) => wire.send(msg),
            Wire::Http(wire) => wire.notify(&self.version, msg).await,
        }
    }
}

impl Backend {
    pub fn new(server: Server, lifetime: mpsc::Sender<()>) -> Self {
        Self {
            server,
            hub: false,
            tokens: Arc::default(),
            session: Mutex::new(None),
            lifetime,
            recycle: std::sync::Mutex::new(None),
        }
    }

    pub fn hub(server: Server, lifetime: mpsc::Sender<()>) -> Self {
        Self {
            hub: true,
            ..Self::new(server, lifetime)
        }
    }

    pub fn reap(&self, idle: Duration) {
        // A connecting or in-flight request holds the lock or a strong session reference.
        if let Ok(mut slot) = self.session.try_lock()
            && let Some(session) = slot.as_ref()
            && Arc::strong_count(session) == 1
            && (session.closed() || session.last_used.lock().unwrap().elapsed() >= idle)
        {
            *slot = None;
        }
    }

    async fn connect(&self) -> Result<Arc<Session>> {
        let mut slot = self.session.lock().await;
        if let Some(session) = slot.as_ref()
            && !session.closed()
        {
            return Ok(session.clone());
        }
        let recycle = { self.recycle.lock().unwrap().clone() };
        if let Some(completion) = recycle {
            if !stdio::wait_for_completion(completion).await {
                return Err("MCP cleanup timed out");
            }
            *self.recycle.lock().unwrap() = None;
        }
        let wire = match &self.server.target {
            Target::Stdio { argv } => {
                let wire = stdio::Wire::spawn(argv, self.lifetime.clone(), self.hub)?;
                *self.recycle.lock().unwrap() = Some(wire.completion());
                Wire::Stdio(wire)
            }
            target @ Target::Http { .. } => {
                Wire::Http(Arc::new(http::Wire::new(target, self.tokens.clone())?))
            }
        };
        let mut session = Session {
            last_used: std::sync::Mutex::new(Instant::now()),
            wire,
            next: AtomicU64::new(1),
            version: VERSIONS[0].into(),
            capabilities: Value::Null,
            tools: std::sync::Mutex::new(None),
            lifetime: self.lifetime.clone(),
        };
        if let Err(error) = session.initialize().await {
            if let Wire::Stdio(wire) = &session.wire {
                // A timed-out initialize drops the wire and asks its child
                // task to terminate. Wait for that task before another
                // connection can be attempted, preventing duplicate starts.
                if !wire.stop_and_wait().await {
                    return Err("MCP cleanup timed out");
                }
            }
            return Err(error);
        }
        let session = Arc::new(session);
        *slot = Some(session.clone());
        *self.recycle.lock().unwrap() = None;
        Ok(session)
    }

    pub async fn call(
        &self,
        method: &str,
        params: Value,
        exposed: Option<&Value>,
        recheck: impl FnOnce() -> Result<()>,
    ) -> Result<Value> {
        let session = self.connect().await?;
        let capability = method.split('/').next().unwrap_or_default();
        if !session.capabilities[capability].is_object() {
            return Err("MCP backend lacks capability");
        }
        if method == "tools/call" {
            let name = params["name"].as_str().ok_or("missing MCP tool")?;
            if self.server.pin.is_some() || exposed.is_some() {
                let mut items = Self::discover(&session, "tools").await?;
                if let Some(pin) = &self.server.pin {
                    pin::filter(pin, &mut items, !self.hub)?;
                }
                let mut matches = items.iter().filter(|item| item["name"] == name);
                let Some(item) = matches.next() else {
                    return Err(if self.server.pin.is_some() {
                        "MCP tool not in approved snapshot"
                    } else {
                        "MCP tool no longer listed, search again"
                    });
                };
                if let Some(expected) = exposed
                    && (item != expected || matches.next().is_some())
                {
                    return Err("MCP tool definition changed, search again");
                }
            } else {
                if session.tools.lock().unwrap().is_none() {
                    Self::discover(&session, "tools").await?;
                }
                if !session
                    .tools
                    .lock()
                    .unwrap()
                    .as_ref()
                    .is_some_and(|tools| tools.contains(name))
                {
                    return Err("unknown MCP tool");
                }
            }
        }
        recheck()?;
        session.request(method, params).await
    }

    pub async fn list(&self, kind: &str) -> Result<Vec<Value>> {
        let session = self.connect().await?;
        let mut items = Self::discover(&session, kind).await?;
        if kind == "tools"
            && let Some(pin) = &self.server.pin
        {
            pin::filter(pin, &mut items, !self.hub)?;
        }
        Ok(items)
    }

    pub async fn inspect(&self, version: &mut Option<String>) -> Result<Vec<Value>> {
        let session = self.connect().await?;
        *version = Some(session.version.clone());
        Self::discover(&session, "tools").await
    }

    async fn discover(session: &Session, kind: &str) -> Result<Vec<Value>> {
        if !session.capabilities[kind].is_object() {
            return Ok(Vec::new());
        }
        let method = format!("{kind}/list");
        let mut items = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut params = json!({});
        for _ in 0..128 {
            let mut page = session.request(&method, params).await?;
            let entries = page[kind].as_array_mut().ok_or("invalid MCP list")?;
            items.append(entries);
            if items.len() > 10000 {
                return Err("MCP list too large");
            }
            match page.get("nextCursor") {
                None | Some(Value::Null) => {
                    if kind == "tools" {
                        let tools = items
                            .iter()
                            .filter(|item| item["inputSchema"].is_object())
                            .filter_map(|item| item["name"].as_str().map(str::to_owned))
                            .collect();
                        *session.tools.lock().unwrap() = Some(tools);
                    }
                    return Ok(items);
                }
                Some(Value::String(cursor)) if seen.insert(cursor.clone()) => {
                    params = json!({"cursor":cursor})
                }
                _ => return Err("invalid MCP pagination"),
            }
        }
        Err("too many MCP pages")
    }
}
