use super::{
    MAX_FRAME, Result, VERSIONS, backend::Backend, config, demand, error, notification, response,
    valid_id,
};
use futures_util::{
    StreamExt,
    future::{AbortHandle, Abortable, join_all},
    stream::FuturesUnordered,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::{BufRead, Read},
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
    time::Duration,
};
use tokio::{io::AsyncWriteExt, sync::mpsc};

const PAGE_SIZE: usize = 100;
type Pool = BTreeMap<String, Arc<Backend>>;
type Calls = Arc<Mutex<BTreeMap<String, u64>>>;

#[derive(Default)]
pub(super) struct Shared {
    pool: Mutex<BTreeMap<String, Weak<Backend>>>,
    calls: Mutex<HashMap<String, Calls>>,
}

pub(super) struct State {
    path: PathBuf,
    client: String,
    lifetime: mpsc::Sender<()>,
    pool: Pool,
    shared: Option<Arc<Shared>>,
    calls: Calls,
    catalog: Option<demand::Catalog>,
    pub listed_revision: u64,
    pages: HashMap<String, Page>,
    next_cursor: u64,
}

struct Page {
    kind: String,
    items: Vec<Value>,
    servers: Pool,
}

impl State {
    pub fn revision(&self) -> u64 {
        self.catalog.as_ref().map_or(0, |catalog| catalog.revision)
    }

    pub fn new(
        path: PathBuf,
        client: String,
        lifetime: mpsc::Sender<()>,
        shared: Option<Arc<Shared>>,
        on_demand: bool,
    ) -> Self {
        let calls = shared
            .as_ref()
            .map(|hub| {
                hub.calls
                    .lock()
                    .unwrap()
                    .entry(client.clone())
                    .or_default()
                    .clone()
            })
            .unwrap_or_default();
        Self {
            path,
            client,
            lifetime,
            shared,
            calls,
            catalog: on_demand.then(demand::Catalog::default),
            listed_revision: 0,
            pool: Pool::new(),
            pages: HashMap::new(),
            next_cursor: 0,
        }
    }

    pub fn maintain(&mut self, idle: Duration) {
        if self.refresh().is_err() {
            self.pool.clear();
            self.pages.clear();
            if let Some(catalog) = &mut self.catalog {
                catalog.retain(|_| false);
            }
        }
        for backend in self.pool.values() {
            backend.reap(idle);
        }
    }

    fn refresh(&mut self) -> Result<()> {
        // Serialize registry reads with shared pool replacement, including rechecks.
        let mut shared = self.shared.as_ref().map(|hub| hub.pool.lock().unwrap());
        let mut servers = config::load(&self.path).inspect_err(|_| {
            if let Some(pool) = &mut shared {
                pool.clear();
            }
        })?;
        if let Some(pool) = &mut shared {
            pool.retain(|name, entry| {
                entry.upgrade().is_some_and(|backend| {
                    backend.server.enabled && servers.get(name) == Some(&backend.server)
                })
            });
        }
        servers.retain(|_, s| s.visible(&self.client));
        if let Some(catalog) = &mut self.catalog {
            catalog.retain(|name| {
                self.pool
                    .get(name)
                    .is_some_and(|backend| servers.get(name) == Some(&backend.server))
            });
        }
        self.pool
            .retain(|name, backend| servers.get(name) == Some(&backend.server));
        for (name, server) in servers {
            if let Some(pool) = &mut shared
                && server.share_stateless
            {
                let backend = pool
                    .get(&name)
                    .and_then(Weak::upgrade)
                    .unwrap_or_else(|| Arc::new(Backend::hub(server, self.lifetime.clone())));
                pool.insert(name.clone(), Arc::downgrade(&backend));
                self.pool.insert(name, backend);
            } else {
                self.pool.entry(name).or_insert_with(|| {
                    let backend = if self.shared.is_some() {
                        Backend::hub(server, self.lifetime.clone())
                    } else {
                        Backend::new(server, self.lifetime.clone())
                    };
                    Arc::new(backend)
                });
            }
        }
        self.pages
            .retain(|_, page| same_pool(&self.pool, &page.servers));
        Ok(())
    }

    fn page(&mut self, mut page: Page) -> Value {
        let rest = if page.items.len() > PAGE_SIZE {
            page.items.split_off(PAGE_SIZE)
        } else {
            Vec::new()
        };
        let mut result = json!({page.kind.clone():page.items});
        if !rest.is_empty() {
            self.next_cursor += 1;
            let cursor = self.next_cursor.to_string();
            result["nextCursor"] = json!(cursor);
            page.items = rest;
            if self.pages.len() >= 8 {
                self.pages.clear();
            }
            self.pages.insert(cursor, page);
        }
        result
    }

    fn next(&mut self, kind: &str, cursor: &str) -> Result<Value> {
        let page = self.pages.remove(cursor).ok_or("invalid MCP cursor")?;
        if page.kind != kind || !same_pool(&self.pool, &page.servers) {
            return Err("stale MCP cursor");
        }
        Ok(self.page(page))
    }

    fn reserve(&mut self, name: &str, tool: &str) -> Result<()> {
        let server = &self.pool[name].server;
        if !server.allowed(&self.client, tool) {
            return Err("tool denied by MCP policy");
        }
        let mut calls = self.calls.lock().unwrap();
        let count = calls.entry(name.into()).or_default();
        if let Some(limit) = server.policies.get(&self.client).and_then(|p| p.limit)
            && *count >= limit
        {
            return Err("MCP call limit reached");
        }
        *count = count.saturating_add(1);
        Ok(())
    }
}

fn same_pool(a: &Pool, b: &Pool) -> bool {
    a.len() == b.len()
        && a.iter()
            .all(|(name, server)| b.get(name).is_some_and(|other| Arc::ptr_eq(server, other)))
}

fn resource_uri(server: &str, uri: &str) -> String {
    let mut url = reqwest::Url::parse("magpie://resource").unwrap();
    url.query_pairs_mut()
        .append_pair("server", server)
        .append_pair("uri", uri);
    url.into()
}

fn parse_uri(uri: &str) -> Result<(String, String)> {
    let url = reqwest::Url::parse(uri).map_err(|_| "invalid MCP resource URI")?;
    let mut pairs = url.query_pairs();
    if let (Some((s, server)), Some((u, original))) = (pairs.next(), pairs.next())
        && s == "server"
        && u == "uri"
        && resource_uri(&server, &original) == uri
    {
        return Ok((server.into_owned(), original.into_owned()));
    }
    Err("invalid MCP resource URI")
}

async fn list(state: &Mutex<State>, kind: &str, params: &Value) -> Result<Value> {
    let (pool, client) = {
        let mut state = state.lock().unwrap();
        state.refresh()?;
        if let Some(cursor) = params.get("cursor") {
            return state.next(kind, cursor.as_str().ok_or("invalid MCP cursor")?);
        }
        if kind == "tools"
            && let Some(catalog) = &state.catalog
        {
            // Record exactly the revision represented by this page under the same lock.
            let revision = catalog.revision;
            let page = Page {
                kind: kind.into(),
                items: catalog.tools(),
                servers: state.pool.clone(),
            };
            state.listed_revision = revision;
            return Ok(state.page(page));
        }
        (state.pool.clone(), state.client.clone())
    };
    let batches = join_all(pool.iter().map(|(name, backend)| async move {
        let result = tokio::time::timeout(
            Duration::from_secs(backend.server.timeout),
            backend.list(kind),
        )
        .await;
        match result {
            Ok(Ok(items)) => items,
            _ => {
                crate::paths::write_stderr_line(format_args!("MCP {name} {kind}/list unavailable"));
                Vec::new()
            }
        }
    }))
    .await;
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    for ((name, backend), batch) in pool.iter().zip(batches) {
        for mut item in batch {
            let key = if kind == "resources" { "uri" } else { "name" };
            let Some(original) = item[key].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            if kind == "tools"
                && (!item["inputSchema"].is_object() || !backend.server.allowed(&client, original))
            {
                continue;
            }
            let public = if kind == "resources" {
                resource_uri(name, original)
            } else {
                format!("{name}__{original}")
            };
            if seen.insert(public.clone()) {
                item[key] = json!(public);
                items.push(item);
            }
        }
    }
    let mut state = state.lock().unwrap();
    state.refresh()?;
    if !same_pool(&state.pool, &pool) {
        return Err("MCP configuration changed during discovery");
    }
    Ok(state.page(Page {
        kind: kind.into(),
        items,
        servers: pool,
    }))
}

async fn find(state: &Mutex<State>, args: &Value) -> Result<Value> {
    let (query, backend, client, revision) = {
        let mut state = state.lock().unwrap();
        state.refresh()?;
        let Some(query) = demand::Query::parse(args)? else {
            return Ok(demand::summary(
                json!({"servers": state.pool.keys().collect::<Vec<_>>()}),
            ));
        };
        let backend = state
            .pool
            .get(query.server)
            .ok_or("unknown or disabled MCP server")?;
        (
            query,
            backend.clone(),
            state.client.clone(),
            state.catalog.as_ref().unwrap().revision,
        )
    };
    let items = tokio::time::timeout(
        Duration::from_secs(backend.server.timeout),
        backend.list("tools"),
    )
    .await
    .map_err(|_| "MCP discovery timed out")??;
    let selected = query.select(items, &backend.server, &client)?;
    let mut state = state.lock().unwrap();
    state.refresh()?;
    if !state
        .pool
        .get(query.server)
        .is_some_and(|current| Arc::ptr_eq(current, &backend))
        || state.catalog.as_ref().unwrap().revision != revision
    {
        return Err("MCP catalog changed during search, try again");
    }
    let result = state
        .catalog
        .as_mut()
        .unwrap()
        .replace(query.server, selected);
    if state.catalog.as_ref().unwrap().revision != revision {
        state.pages.retain(|_, page| page.kind != "tools");
    }
    Ok(result)
}

async fn call(state: &Mutex<State>, method: &str, mut params: Value) -> Result<Value> {
    let key = if method == "resources/read" {
        "uri"
    } else {
        "name"
    };
    let public = params[key]
        .as_str()
        .ok_or("missing MCP name or URI")?
        .to_owned();
    if method == "tools/call" && public == demand::FIND && state.lock().unwrap().catalog.is_some() {
        return find(state, &params["arguments"]).await;
    }
    let (name, original) = if key == "uri" {
        parse_uri(&public)?
    } else {
        let (server, tool) = public
            .split_once("__")
            .filter(|(_, s)| !s.is_empty())
            .ok_or("expected namespaced MCP name")?;
        (server.to_owned(), tool.to_owned())
    };
    let (backend, exposed) = {
        let mut state = state.lock().unwrap();
        state.refresh()?;
        let backend = state
            .pool
            .get(&name)
            .ok_or("unknown or disabled MCP server")?
            .clone();
        let mut exposed = None;
        if method == "tools/call" {
            if params.get("arguments").is_some_and(|v| !v.is_object()) {
                return Err("invalid MCP arguments");
            }
            if let Some(catalog) = &state.catalog {
                exposed = Some(catalog.get(&public)?.clone());
            }
            state.reserve(&name, &original)?;
        }
        (backend, exposed)
    };
    params[key] = json!(original);
    let mut result = tokio::time::timeout(
        Duration::from_secs(backend.server.timeout),
        backend.call(method, params, exposed.as_ref(), || {
            let mut state = state.lock().unwrap();
            state.refresh()?;
            if !state
                .pool
                .get(&name)
                .is_some_and(|current| Arc::ptr_eq(current, &backend))
            {
                return Err("MCP configuration changed before call");
            }
            if let Some(expected) = &exposed
                && state.catalog.as_ref().unwrap().get(&public)? != expected
            {
                return Err("MCP tool selection changed before call");
            }
            Ok(())
        }),
    )
    .await
    .map_err(|_| "MCP request timed out")??;
    if key == "uri"
        && let Some(contents) = result["contents"].as_array_mut()
    {
        for content in contents {
            if let Some(uri) = content["uri"].as_str() {
                content["uri"] = json!(resource_uri(&name, uri));
            }
        }
    }
    Ok(result)
}

pub(super) async fn dispatch(
    state: &Mutex<State>,
    id: Value,
    method: String,
    params: Value,
) -> Value {
    let result = match method.as_str() {
        "tools/list" | "prompts/list" | "resources/list" => {
            list(state, method.split_once('/').unwrap().0, &params).await
        }
        "tools/call" | "prompts/get" | "resources/read" => call(state, &method, params).await,
        _ => return error(id, -32601, "unsupported MCP method"),
    };
    match result {
        Ok(result) => response(id, result),
        Err(message) => error(id, -32000, message),
    }
}

pub(super) fn initialize(id: Value, params: &Value, on_demand: bool) -> Value {
    let Some(version) = params["protocolVersion"].as_str() else {
        return error(id, -32602, "missing protocolVersion");
    };
    let version = if VERSIONS.contains(&version) {
        version
    } else {
        VERSIONS[0]
    };
    let mut result = response(
        id,
        json!({
            "protocolVersion":version,
            "capabilities":{"tools":{},"prompts":{},"resources":{}},
            "serverInfo":{"name":"magpie-rust","version":env!("CARGO_PKG_VERSION")}
        }),
    );
    if on_demand {
        result["result"]["instructions"] =
            json!("Use find_tools, then refresh tools/list before calling a native tool.");
        result["result"]["capabilities"]["tools"]["listChanged"] = json!(true);
    }
    result
}

fn input() -> mpsc::Receiver<Vec<u8>> {
    let (tx, rx) = mpsc::channel(32);
    // A blocking stdin read must not keep the runtime alive after SIGTERM.
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin().lock();
        loop {
            let mut line = Vec::new();
            let mut bounded = (&mut stdin).take((MAX_FRAME + 1) as u64);
            match bounded.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => break,
                Ok(size) if size > MAX_FRAME => break,
                _ => {}
            }
            if tx.blocking_send(line).is_err() {
                break;
            }
        }
    });
    rx
}

async fn send(stdout: &mut tokio::io::Stdout, message: Value) -> Result<()> {
    let mut bytes = serde_json::to_vec(&message).map_err(|_| "cannot encode MCP response")?;
    bytes.push(b'\n');
    stdout
        .write_all(&bytes)
        .await
        .map_err(|_| "cannot write MCP response")?;
    stdout
        .flush()
        .await
        .map_err(|_| "cannot flush MCP response")
}

pub(super) async fn shutdown() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! { _=term.recv()=>{},_=tokio::signal::ctrl_c()=>{} }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

async fn run(state: &Mutex<State>) -> Result<()> {
    let on_demand = state.lock().unwrap().catalog.is_some();
    let mut revision = 0;
    let mut stdin = input();
    let mut stdout = tokio::io::stdout();
    let mut initialized = false;
    let mut ready = false;
    let mut pending: HashMap<Value, AbortHandle> = HashMap::new();
    let mut requests = FuturesUnordered::new();
    let stop = shutdown();
    tokio::pin!(stop);
    loop {
        let line = tokio::select! {
            _=&mut stop=>break,
            Some((id,reply))=requests.next()=>{
                pending.remove(&id);
                if on_demand {
                    let current = state.lock().unwrap().revision();
                    if current != revision {
                        revision = current;
                        send(&mut stdout, notification("notifications/tools/list_changed", json!({}))).await?;
                    }
                }
                if let Ok(reply)=reply {send(&mut stdout,reply).await?;}
                continue;
            }
            line=stdin.recv()=>match line {Some(line)=>line,None=>break},
        };
        let Ok(mut message) = serde_json::from_slice::<Value>(&line) else {
            send(&mut stdout, error(Value::Null, -32700, "invalid JSON")).await?;
            continue;
        };
        let id = message["id"].clone();
        let Some(method) = message["method"]
            .as_str()
            .filter(|_| message["jsonrpc"] == "2.0")
        else {
            send(&mut stdout, error(Value::Null, -32600, "invalid request")).await?;
            continue;
        };
        let method = method.to_owned();
        let params = message["params"].take();
        if message.get("id").is_none() {
            match method.as_str() {
                "notifications/initialized" if initialized => ready = true,
                "notifications/cancelled" => {
                    if let Some(handle) = pending.get(&params["requestId"]) {
                        handle.abort();
                    }
                }
                _ => {}
            }
            continue;
        }
        if !valid_id(&id) || pending.contains_key(&id) {
            send(
                &mut stdout,
                error(Value::Null, -32600, "invalid or duplicate request ID"),
            )
            .await?;
        } else if method == "ping" {
            send(&mut stdout, response(id, json!({}))).await?;
        } else if method == "initialize" && !initialized {
            let reply = initialize(id, &params, on_demand);
            initialized = reply.get("result").is_some();
            send(&mut stdout, reply).await?;
        } else if !ready {
            send(&mut stdout, error(id, -32002, "MCP server not initialized")).await?;
        } else if !params.is_object() && !params.is_null() {
            send(&mut stdout, error(id, -32602, "invalid MCP params")).await?;
        } else if pending.len() >= 64 {
            send(
                &mut stdout,
                error(id, -32000, "too many concurrent requests"),
            )
            .await?;
        } else {
            let (handle, registration) = AbortHandle::new_pair();
            pending.insert(id.clone(), handle);
            let task = Abortable::new(dispatch(state, id.clone(), method, params), registration);
            requests.push(async move { (id, task.await) });
        }
    }
    Ok(())
}

pub(super) async fn serve(path: PathBuf, client: String, on_demand: bool) -> Result<()> {
    let (lifetime, mut closed) = mpsc::channel(1);
    let state = Mutex::new(State::new(path, client, lifetime, None, on_demand));
    state.lock().unwrap().refresh()?;
    let result = run(&state).await;
    drop(state);
    let _ = tokio::time::timeout(Duration::from_secs(2), closed.recv()).await;
    result
}
