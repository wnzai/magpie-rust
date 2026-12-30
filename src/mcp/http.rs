use super::{MAX_FRAME, Result, error, grant::Store, response};
use futures_util::TryStreamExt;
use reqwest::{Client, Method, Response, StatusCode, header::HeaderValue};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio_util::io::StreamReader;

// Scope rotated credentials to one registered backend, including reconnects.
#[derive(Default)]
pub(super) struct Tokens {
    access: Mutex<Option<HeaderValue>>,
    refresh: tokio::sync::Mutex<()>,
}

pub(super) struct Wire {
    client: Client,
    url: String,
    sse: bool,
    endpoint: Mutex<Option<String>>,
    reader: Mutex<Option<tokio::task::JoinHandle<()>>>,
    pending: Mutex<std::collections::HashMap<u64, tokio::sync::oneshot::Sender<Value>>>,
    bearer: Option<HeaderValue>,
    tokens: Arc<Tokens>,
    store: Option<Store>,
    oauth_token_url: Option<String>,
    oauth_client_id: Option<String>,
    session: Mutex<Option<HeaderValue>>,
    expired: AtomicBool,
}

impl Wire {
    pub fn new(target: &super::config::Target, tokens: Arc<Tokens>) -> Result<Self> {
        let super::config::Target::Http {
            url,
            bearer_env,
            oauth_token_env,
            oauth_refresh_env,
            oauth_token_url,
            oauth_client_id,
            sse,
        } = target
        else {
            return Err("expected MCP HTTP target");
        };
        let proxy = crate::upstream_proxy::UpstreamProxy::load_effective().unwrap_or_default();
        let client = proxy
            .apply_to_builder(
                Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .connect_timeout(Duration::from_secs(10)),
            )
            .build()
            .map_err(|_| "cannot create MCP HTTP client")?;
        let bearer = bearer_env
            .as_deref()
            .map(|key| {
                let value = std::env::var(key).map_err(|_| "missing MCP bearer token")?;
                if value.is_empty() {
                    return Err("empty MCP bearer token");
                }
                let mut header = HeaderValue::from_str(&format!("Bearer {value}"))
                    .map_err(|_| "invalid MCP bearer token")?;
                header.set_sensitive(true);
                Ok(header)
            })
            .transpose()?;
        let oauth_token = oauth_token_env
            .as_deref()
            .map(|key| {
                let value = match std::env::var(key) {
                    Ok(value) => value,
                    Err(_) if oauth_refresh_env.is_some() => return Ok(None),
                    Err(_) => return Err("missing MCP OAuth access token"),
                };
                if value.is_empty() {
                    return Err("empty MCP OAuth access token");
                }
                let mut header = HeaderValue::from_str(&format!("Bearer {value}"))
                    .map_err(|_| "invalid MCP OAuth access token")?;
                header.set_sensitive(true);
                Ok(Some(header))
            })
            .transpose()?
            .flatten();
        let store = oauth_refresh_env
            .as_deref()
            .map(|key| Store::new(target, key))
            .transpose()?;
        let cached = store.as_ref().map(Store::read).transpose()?.flatten();
        if let Some(grant) = cached {
            *tokens.access.lock().unwrap() = Some(grant.header()?);
        } else if let Some(token) = oauth_token {
            tokens.access.lock().unwrap().get_or_insert(token);
        }
        Ok(Self {
            client,
            url: url.clone(),
            sse: *sse,
            endpoint: Mutex::new(None),
            reader: Mutex::new(None),
            pending: Mutex::default(),
            bearer,
            tokens,
            store,
            oauth_token_url: oauth_token_url.clone(),
            oauth_client_id: oauth_client_id.clone(),
            session: Mutex::new(None),
            expired: AtomicBool::new(false),
        })
    }

    pub fn closed(&self) -> bool {
        self.expired.load(Ordering::Acquire)
    }

    fn request(
        &self,
        method: Method,
        version: Option<&str>,
        sent: Option<&HeaderValue>,
    ) -> reqwest::RequestBuilder {
        let url = self
            .endpoint
            .lock()
            .unwrap()
            .clone()
            .unwrap_or_else(|| self.url.clone());
        let accept = if method == Method::GET {
            "text/event-stream"
        } else {
            "application/json, text/event-stream"
        };
        let mut req = self.client.request(method, url).header("Accept", accept);
        if let Some(bearer) = &self.bearer {
            req = req.header("Authorization", bearer);
        } else if let Some(token) = sent {
            req = req.header("Authorization", token);
        }
        if !self.sse
            && let Some(version) = version
        {
            req = req.header("MCP-Protocol-Version", version);
        }
        if let Some(session) = self.session.lock().unwrap().as_ref() {
            req = req.header("Mcp-Session-Id", session);
        }
        req
    }

    async fn post(&self, version: Option<&str>, msg: &Value) -> Result<Response> {
        if self.sse && self.closed() {
            return Err("MCP SSE disconnected");
        }
        let body = serde_json::to_vec(msg).map_err(|_| "cannot encode MCP request")?;
        let mut retried = false;
        let res = loop {
            let sent_token = self.tokens.access.lock().unwrap().clone();
            let result = self
                .request(Method::POST, version, sent_token.as_ref())
                .header("Content-Type", "application/json")
                .body(body.clone())
                .send()
                .await
                .map_err(|err| {
                    if err.is_timeout() {
                        "MCP request timed out"
                    } else if err.is_connect() {
                        "MCP HTTP connection refused"
                    } else {
                        "MCP HTTP connection failed"
                    }
                })?;
            if result.status() != StatusCode::UNAUTHORIZED || retried || self.store.is_none() {
                break result;
            }
            self.refresh_token(sent_token.as_ref()).await?;
            retried = true;
        };
        if matches!(
            res.status(),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            return Err("MCP HTTP authorization required");
        }
        if res.status() == StatusCode::NOT_FOUND
            && (self.sse || self.session.lock().unwrap().is_some())
        {
            self.expired.store(true, Ordering::Release);
            return Err("MCP HTTP session expired");
        }
        if !res.status().is_success() {
            return Err("MCP HTTP request rejected");
        }
        if !self.sse
            && version.is_none()
            && let Some(id) = res.headers().get("Mcp-Session-Id")
        {
            if id.is_empty() || !id.as_bytes().iter().all(|b| (0x21..=0x7e).contains(b)) {
                return Err("invalid MCP session ID");
            }
            *self.session.lock().unwrap() = Some(id.clone());
        }
        Ok(res)
    }

    async fn open_sse(self: &Arc<Self>) -> Result<()> {
        let mut retried = false;
        let response = loop {
            let sent = self.tokens.access.lock().unwrap().clone();
            let res = self
                .request(Method::GET, None, sent.as_ref())
                .send()
                .await
                .map_err(|_| "MCP SSE connection failed")?;
            if res.status() != StatusCode::UNAUTHORIZED || retried || self.store.is_none() {
                break res;
            }
            self.refresh_token(sent.as_ref()).await?;
            retried = true;
        };
        if !response.status().is_success()
            || !response
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| {
                    v.split(';')
                        .next()
                        .unwrap()
                        .trim()
                        .eq_ignore_ascii_case("text/event-stream")
                })
        {
            return Err("MCP SSE endpoint rejected");
        }
        let stream = response.bytes_stream().map_err(std::io::Error::other);
        let mut body = BufReader::new(StreamReader::new(stream));
        let (kind, data) = event(&mut body).await?;
        if kind != "endpoint" || data.is_empty() {
            return Err("MCP SSE endpoint event missing");
        }
        let base = reqwest::Url::parse(&self.url).map_err(|_| "invalid MCP URL")?;
        let endpoint = base
            .join(&data)
            .map_err(|_| "invalid MCP SSE message endpoint")?;
        if endpoint.origin() != base.origin()
            || !endpoint.username().is_empty()
            || endpoint.password().is_some()
            || endpoint.fragment().is_some()
        {
            return Err("MCP SSE endpoint origin mismatch");
        }
        *self.endpoint.lock().unwrap() = Some(endpoint.into());
        let weak = Arc::downgrade(self);
        *self.reader.lock().unwrap() = Some(tokio::spawn(async move {
            while let Ok((kind, data)) = event(&mut body).await {
                if kind != "message" && !kind.is_empty() {
                    continue;
                }
                let Ok(reply) = serde_json::from_str::<Value>(&data) else {
                    break;
                };
                if reply["jsonrpc"] != "2.0" {
                    break;
                }
                let Some(wire) = weak.upgrade() else { return };
                if reply.get("method").is_none()
                    && let Some(id) = reply["id"].as_u64()
                    && let Some(tx) = wire.pending.lock().unwrap().remove(&id)
                {
                    let _ = tx.send(reply);
                }
            }
            if let Some(wire) = weak.upgrade() {
                wire.expired.store(true, Ordering::Release);
                wire.pending.lock().unwrap().clear();
            }
        }));
        Ok(())
    }

    async fn refresh_token(&self, sent_token: Option<&HeaderValue>) -> Result<()> {
        let _local = self.tokens.refresh.lock().await;
        if self.tokens.access.lock().unwrap().as_ref() != sent_token {
            return Ok(());
        }
        let store = self
            .store
            .as_ref()
            .ok_or("MCP HTTP authorization required")?;
        // The request deadline bounds both lock contention and HTTP. Dropping
        // the request releases the descriptor, including on cancellation.
        let _lease = store.lease().await?;
        let before = store.read()?;
        if let Some(grant) = &before {
            let current = grant.header()?;
            if Some(&current) != sent_token {
                *self.tokens.access.lock().unwrap() = Some(current);
                return Ok(());
            }
        }
        let refresh = store.refresh(before.as_ref());
        let endpoint = self
            .oauth_token_url
            .as_deref()
            .ok_or("missing MCP OAuth token endpoint")?;
        let client_id = self
            .oauth_client_id
            .as_deref()
            .ok_or("missing MCP OAuth client ID")?;
        let response = self
            .client
            .post(endpoint)
            .form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh),
                ("client_id", client_id),
            ])
            .send()
            .await
            .map_err(|_| "MCP OAuth refresh failed")?;
        if !response.status().is_success() {
            return Err("MCP OAuth refresh rejected");
        }
        let mut bytes = Vec::new();
        let stream = response.bytes_stream().map_err(std::io::Error::other);
        StreamReader::new(stream)
            .take(65537)
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| "invalid MCP OAuth response")?;
        if bytes.len() > 65536 {
            return Err("oversized MCP OAuth response");
        }
        let body: Value =
            serde_json::from_slice(&bytes).map_err(|_| "invalid MCP OAuth response")?;
        let token = body["access_token"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("MCP OAuth response has no access token")?;
        let refresh_token = match body.get("refresh_token") {
            Some(value) => value
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or("invalid MCP OAuth refresh token")?,
            None => refresh,
        };
        let next = store.next(token, refresh_token);
        let header = next.header()?;
        store.save(before.as_ref(), &next)?;
        *self.tokens.access.lock().unwrap() = Some(header);
        Ok(())
    }

    pub async fn notify(&self, version: &str, msg: Value) -> Result<()> {
        let res = self.post(Some(version), &msg).await?;
        if res.status() != StatusCode::ACCEPTED {
            return Err("MCP notification rejected");
        }
        Ok(())
    }

    pub async fn close(&self, version: &str) {
        if !self.sse && !self.closed() && self.session.lock().unwrap().is_some() {
            let token = self.tokens.access.lock().unwrap().clone();
            let _ = self
                .request(Method::DELETE, Some(version), token.as_ref())
                .timeout(Duration::from_secs(1))
                .send()
                .await;
        }
    }

    pub async fn exchange(self: &Arc<Self>, version: Option<&str>, msg: Value) -> Result<Value> {
        if self.sse {
            if version.is_none() {
                self.open_sse().await?;
            }
            let id = msg["id"].as_u64().ok_or("invalid MCP SSE request ID")?;
            let (tx, rx) = tokio::sync::oneshot::channel();
            self.pending.lock().unwrap().insert(id, tx);
            let _pending = Pending(self, id);
            if self.closed() {
                return Err("MCP SSE disconnected");
            }
            self.notify(version.unwrap_or(super::VERSIONS[0]), msg)
                .await?;
            return rx.await.map_err(|_| "MCP SSE disconnected");
        }
        let res = self.post(version, &msg).await?;
        let mime = res
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .split(';')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let stream = res.bytes_stream().map_err(std::io::Error::other);
        let mut body = BufReader::new(StreamReader::new(stream)).take((MAX_FRAME + 1) as u64);
        let id = &msg["id"];
        if mime == "application/json" {
            let mut bytes = Vec::new();
            body.read_to_end(&mut bytes)
                .await
                .map_err(|_| "MCP HTTP response interrupted")?;
            if bytes.len() > MAX_FRAME {
                return Err("oversized MCP response");
            }
            let reply: Value =
                serde_json::from_slice(&bytes).map_err(|_| "invalid MCP HTTP response")?;
            if reply["id"] != *id {
                return Err("wrong MCP response ID");
            }
            return Ok(reply);
        }
        if mime != "text/event-stream" {
            return Err("unexpected MCP HTTP content type");
        }
        let mut data = Vec::new();
        let mut line = Vec::new();
        loop {
            line.clear();
            let n = body
                .read_until(b'\n', &mut line)
                .await
                .map_err(|_| "MCP event stream interrupted")?;
            if n == 0 || body.limit() == 0 {
                return Err("MCP event stream ended before reply");
            }
            let line = line.strip_suffix(b"\n").unwrap_or(&line);
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            if let Some(value) = line.strip_prefix(b"data:") {
                if !data.is_empty() {
                    data.push(b'\n');
                }
                data.extend_from_slice(value.strip_prefix(b" ").unwrap_or(value));
            }
            if !line.is_empty() || data.is_empty() {
                continue;
            }
            let reply: Value = serde_json::from_slice(&data).map_err(|_| "invalid MCP event")?;
            data.clear();
            if reply["jsonrpc"] != "2.0" {
                return Err("invalid MCP event");
            }
            if let Some(method) = reply["method"].as_str() {
                if super::valid_id(&reply["id"])
                    && let Some(version) = version
                {
                    let id = reply["id"].clone();
                    let answer = if method == "ping" {
                        response(id, json!({}))
                    } else {
                        error(id, -32601, "unsupported client request")
                    };
                    self.notify(version, answer).await?;
                }
            } else if reply["id"] == *id {
                return Ok(reply);
            }
        }
    }
}

struct Pending<'a>(&'a Wire, u64);
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.0.pending.lock().unwrap().remove(&self.1);
    }
}
impl Drop for Wire {
    fn drop(&mut self) {
        if let Some(task) = self.reader.get_mut().unwrap().take() {
            task.abort()
        }
    }
}

async fn event(reader: &mut (impl tokio::io::AsyncBufRead + Unpin)) -> Result<(String, String)> {
    let mut body = reader.take((MAX_FRAME + 1) as u64);
    let mut line = Vec::new();
    let mut kind = String::new();
    let mut data = Vec::new();
    loop {
        line.clear();
        if body
            .read_until(b'\n', &mut line)
            .await
            .map_err(|_| "MCP SSE interrupted")?
            == 0
            || body.limit() == 0
        {
            return Err("MCP SSE disconnected");
        }
        let line = line.strip_suffix(b"\n").unwrap_or(&line);
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            if !data.is_empty() {
                return Ok((
                    kind,
                    String::from_utf8(data).map_err(|_| "invalid MCP SSE data")?,
                ));
            }
            kind.clear();
        } else if let Some(v) = line.strip_prefix(b"event:") {
            kind = std::str::from_utf8(v)
                .map_err(|_| "invalid MCP event")?
                .trim()
                .into();
        } else if let Some(v) = line.strip_prefix(b"data:") {
            if !data.is_empty() {
                data.push(b'\n')
            }
            data.extend_from_slice(v.strip_prefix(b" ").unwrap_or(v));
        }
    }
}
