use super::{MAX_FRAME, Result, error, response};
use futures_util::TryStreamExt;
use reqwest::{Client, Method, Response, StatusCode, header::HeaderValue};
use serde_json::{Value, json};
use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio_util::io::StreamReader;

pub(super) struct Wire {
    client: Client,
    url: String,
    sse: bool,
    endpoint: Mutex<Option<String>>,
    bearer: Option<HeaderValue>,
    oauth_token: Mutex<Option<HeaderValue>>,
    oauth_refresh_env: Option<String>,
    oauth_token_url: Option<String>,
    oauth_client_id: Option<String>,
    refreshing: tokio::sync::Mutex<()>,
    session: Mutex<Option<HeaderValue>>,
    expired: AtomicBool,
}

impl Wire {
    pub fn new(
        url: &str,
        bearer_env: Option<&str>,
        oauth_token_env: Option<&str>,
        oauth_refresh_env: Option<&str>,
        oauth_token_url: Option<&str>,
        oauth_client_id: Option<&str>,
        sse: bool,
    ) -> Result<Self> {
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
        Ok(Self {
            client,
            url: url.into(),
            sse,
            endpoint: Mutex::new(None),
            bearer,
            oauth_token: Mutex::new(oauth_token),
            oauth_refresh_env: oauth_refresh_env.map(str::to_owned),
            oauth_token_url: oauth_token_url.map(str::to_owned),
            oauth_client_id: oauth_client_id.map(str::to_owned),
            refreshing: tokio::sync::Mutex::new(()),
            session: Mutex::new(None),
            expired: AtomicBool::new(false),
        })
    }

    pub fn closed(&self) -> bool {
        self.expired.load(Ordering::Acquire)
    }

    fn request(&self, method: Method, version: Option<&str>) -> reqwest::RequestBuilder {
        let url = self.endpoint.lock().unwrap().clone().unwrap_or_else(|| self.url.clone());
        let mut req = self
            .client
            .request(method, url)
            .header("Accept", "application/json, text/event-stream");
        if let Some(bearer) = &self.bearer {
            req = req.header("Authorization", bearer);
        } else if let Some(token) = self.oauth_token.lock().unwrap().as_ref() {
            req = req.header("Authorization", token);
        }
        if let Some(version) = version {
            req = req.header("MCP-Protocol-Version", version);
        }
        if let Some(session) = self.session.lock().unwrap().as_ref() {
            req = req.header("Mcp-Session-Id", session);
        }
        req
    }

    async fn post(&self, version: Option<&str>, msg: &Value) -> Result<Response> {
        if self.sse && self.endpoint.lock().unwrap().is_none() {
            self.open_sse().await?;
        }
        let body = serde_json::to_vec(msg).map_err(|_| "cannot encode MCP request")?;
        let mut retried = false;
        let res = loop {
            let sent_token = self.oauth_token.lock().unwrap().clone();
            let result = self
                .request(Method::POST, version)
                .header("Content-Type", "application/json")
                .body(body.clone())
                .send()
                .await
                .map_err(|err| {
                    if err.is_timeout() { "MCP request timed out" }
                    else if err.is_connect() { "MCP HTTP connection refused" }
                    else { "MCP HTTP connection failed" }
                })?;
            if result.status() != StatusCode::UNAUTHORIZED || retried || self.oauth_refresh_env.is_none() {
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
        if res.status() == StatusCode::NOT_FOUND && self.session.lock().unwrap().is_some() {
            self.expired.store(true, Ordering::Release);
            return Err("MCP HTTP session expired");
        }
        if !res.status().is_success() {
            return Err("MCP HTTP request rejected");
        }
        if version.is_none()
            && let Some(id) = res.headers().get("Mcp-Session-Id")
        {
            if id.is_empty() || !id.as_bytes().iter().all(|b| (0x21..=0x7e).contains(b)) {
                return Err("invalid MCP session ID");
            }
            *self.session.lock().unwrap() = Some(id.clone());
        }
        Ok(res)
    }

    async fn open_sse(&self) -> Result<()> {
        let response = self.client.get(&self.url)
            .header("Accept", "text/event-stream")
            .send().await.map_err(|_| "MCP SSE connection failed")?;
        if !response.status().is_success() { return Err("MCP SSE endpoint rejected"); }
        let stream = response.bytes_stream().map_err(std::io::Error::other);
        let mut body = BufReader::new(StreamReader::new(stream)).take((MAX_FRAME + 1) as u64);
        let mut data = String::new();
        let mut event = String::new();
        let mut line = Vec::new();
        loop {
            line.clear();
            let n = body.read_until(b'\n', &mut line).await.map_err(|_| "MCP SSE stream interrupted")?;
            if n == 0 || body.limit() == 0 { return Err("MCP SSE endpoint event missing"); }
            let line = line.strip_suffix(b"\n").unwrap_or(&line);
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            let line = std::str::from_utf8(line).map_err(|_| "invalid MCP SSE endpoint")?;
            if let Some(value) = line.strip_prefix("event:") { event = value.trim().to_owned(); }
            else if let Some(value) = line.strip_prefix("data:") { data.push_str(value.trim_start()); }
            else if line.is_empty() && event == "endpoint" {
                let endpoint = reqwest::Url::parse(&self.url).ok()
                    .and_then(|base| base.join(&data).ok())
                    .ok_or("invalid MCP SSE message endpoint")?;
                let base = reqwest::Url::parse(&self.url).map_err(|_| "invalid MCP SSE URL")?;
                if endpoint.scheme() != base.scheme()
                    || endpoint.host_str() != base.host_str()
                    || endpoint.port_or_known_default() != base.port_or_known_default()
                    || endpoint.username() != base.username()
                    || endpoint.password() != base.password()
                    || endpoint.query().is_some()
                    || endpoint.fragment().is_some()
                {
                    return Err("MCP SSE endpoint origin mismatch");
                }
                *self.endpoint.lock().unwrap() = Some(endpoint.to_string());
                return Ok(());
            }
        }
    }

    async fn refresh_token(&self, sent_token: Option<&HeaderValue>) -> Result<()> {
        let _guard = self.refreshing.lock().await;
        // Another request may have refreshed while this one waited.
        if self.oauth_refresh_env.is_none() {
            return Err("MCP HTTP authorization required");
        }
        if sent_token.is_some() && self.oauth_token.lock().unwrap().as_ref() != sent_token {
            return Ok(());
        }
        let refresh_env = self.oauth_refresh_env.as_deref().unwrap();
        let refresh = std::env::var(refresh_env).map_err(|_| "missing MCP OAuth refresh token")?;
        if refresh.is_empty() { return Err("empty MCP OAuth refresh token"); }
        let endpoint = self.oauth_token_url.as_deref().ok_or("missing MCP OAuth token endpoint")?;
        let client_id = self.oauth_client_id.as_deref().ok_or("missing MCP OAuth client ID")?;
        let response = self.client.post(endpoint)
            .form(&[("grant_type", "refresh_token"), ("refresh_token", refresh.as_str()), ("client_id", client_id)])
            .send().await.map_err(|_| "MCP OAuth refresh failed")?;
        if !response.status().is_success() { return Err("MCP OAuth refresh rejected"); }
        let bytes = response.bytes().await.map_err(|_| "invalid MCP OAuth response")?;
        let body: Value = serde_json::from_slice(&bytes).map_err(|_| "invalid MCP OAuth response")?;
        let token = body["access_token"].as_str().filter(|s| !s.is_empty()).ok_or("MCP OAuth response has no access token")?;
        let mut header = HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| "invalid MCP OAuth access token")?;
        header.set_sensitive(true);
        *self.oauth_token.lock().unwrap() = Some(header);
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
        if !self.closed() && self.session.lock().unwrap().is_some() {
            let _ = self
                .request(Method::DELETE, Some(version))
                .timeout(Duration::from_secs(1))
                .send()
                .await;
        }
    }

    pub async fn exchange(&self, version: Option<&str>, msg: Value) -> Result<Value> {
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
