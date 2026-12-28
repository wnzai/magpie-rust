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
    bearer: Option<HeaderValue>,
    session: Mutex<Option<HeaderValue>>,
    expired: AtomicBool,
}

impl Wire {
    pub fn new(url: &str, bearer_env: Option<&str>) -> Result<Self> {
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
        Ok(Self {
            client,
            url: url.into(),
            bearer,
            session: Mutex::new(None),
            expired: AtomicBool::new(false),
        })
    }

    pub fn closed(&self) -> bool {
        self.expired.load(Ordering::Acquire)
    }

    fn request(&self, method: Method, version: Option<&str>) -> reqwest::RequestBuilder {
        let mut req = self
            .client
            .request(method, &self.url)
            .header("Accept", "application/json, text/event-stream");
        if let Some(bearer) = &self.bearer {
            req = req.header("Authorization", bearer);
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
        let body = serde_json::to_vec(msg).map_err(|_| "cannot encode MCP request")?;
        let res = self
            .request(Method::POST, version)
            .header("Content-Type", "application/json")
            .body(body)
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
