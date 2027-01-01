use super::{Approval, Result, registration, skills, state_path, worker};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    time::{Instant, timeout_at},
};

const FAILED: &str = "Bun plugin failed, check entry, hooks, dependencies and arguments";
const TIMEOUT: &str = "Bun plugin timed out";
const MAX_REQUESTS: u32 = 64;
const MAX_LIFETIME: Duration = Duration::from_secs(60);

pub(super) struct Session<'a> {
    name: &'a str,
    approval: Approval,
    generation: Option<u64>,
    provider_options: super::options::Providers,
    skills: Option<skills::Grant>,
    timeout: Duration,
    idle: Option<Duration>,
    worker: Option<worker::Worker>,
    socket: Option<BufReader<TcpStream>>,
    expires: Instant,
    idle_until: Instant,
    requests: u32,
}

impl<'a> Session<'a> {
    pub async fn new(name: &'a str, timeout: u64, idle: Option<u64>) -> Result<Self> {
        let entry = registration(name)?;
        entry.approval.check(None)?;
        worker::bun().await?;
        Ok(Self {
            name,
            approval: entry.approval,
            generation: entry.generation,
            provider_options: entry.provider_options,
            skills: entry.skills,
            timeout: Duration::from_secs(timeout),
            idle: idle.map(Duration::from_millis),
            worker: None,
            socket: None,
            expires: Instant::now(),
            idle_until: Instant::now(),
            requests: 0,
        })
    }

    pub async fn stop(&mut self) {
        self.socket = None;
        if let Some(mut worker) = self.worker.take() {
            worker.stop().await;
        }
    }

    pub async fn idle_expiry(&mut self) {
        let Some(worker) = &mut self.worker else {
            return std::future::pending().await;
        };
        let _ = timeout_at(self.idle_until, worker.wait()).await;
    }

    pub async fn invoke(&mut self, call: Option<&Value>) -> Result<Value> {
        let result = self.dispatch(call).await.and_then(|output| {
            if (call.is_none() && !output["tools"].is_array())
                || (call.is_some() && !output["content"].is_array() && output["unknown"] != true)
            {
                return Err("invalid Bun plugin response");
            }
            Ok(output)
        });
        if result.is_err() || self.idle.is_none() || self.requests >= MAX_REQUESTS {
            self.stop().await;
        } else if let Some(idle) = self.idle {
            self.idle_until = self.expires.min(Instant::now() + idle);
        }
        result
    }

    async fn dispatch(&mut self, call: Option<&Value>) -> Result<Value> {
        let current = registration(self.name)?;
        if current.approval != self.approval
            || current.generation != self.generation
            || current.skills != self.skills
        {
            return Err("plugin approval changed, restart the host");
        }
        // Decide whether to restart before preparing the new worker's grant.
        if current.provider_options != self.provider_options {
            self.stop().await;
            self.provider_options = current.provider_options;
        }
        if self.socket.is_some() {
            self.approval.check(None)?;
            if Instant::now() >= self.idle_until
                || !skills::snapshot_intact(&state_path()?, self.skills.as_ref())
            {
                self.stop().await;
            }
        }
        let mut deadline = Instant::now() + self.timeout;
        let mut request = json!({"providerOptions":self.provider_options,"name":self.name,"timeout":self.timeout.as_secs(),"call":call});
        if let Some(options) = current.tool_options {
            request["toolOptions"] = Value::Object(options);
        }
        if (call.is_some() || self.idle.is_some())
            && self.socket.is_none()
            && let Some(extra) =
                skills::runtime_payload(&state_path()?, &self.approval, self.skills.as_ref())
            && let (Some(dst), Some(src)) = (request.as_object_mut(), extra.as_object())
        {
            for (k, v) in src {
                dst.insert(k.clone(), v.clone());
            }
        }
        if self.idle.is_none() {
            let worker = self.start(request, deadline).await?;
            return worker::finish(worker, deadline).await;
        }
        self.requests += 1;
        if self.socket.is_none() {
            self.expires = Instant::now() + MAX_LIFETIME;
            self.requests = 1;
            let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|_| FAILED)?;
            let token = crate::share::generate_caller_key().map_err(|_| FAILED)?;
            request["reuse"] =
                json!({"token":token,"port":listener.local_addr().map_err(|_|FAILED)?.port()});
            deadline = deadline.min(self.expires);
            let worker = self.start(request, deadline).await?;
            let socket = timeout_at(deadline, async {
                let (stream, _) = tokio::select! {
                    biased;
                    result = listener.accept() => result.map_err(|_|FAILED)?,
                    _ = worker.wait() => return Err(FAILED),
                };
                let mut reader = BufReader::new(stream);
                let mut presented = vec![0; token.len() + 1];
                reader
                    .read_exact(&mut presented)
                    .await
                    .map_err(|_| FAILED)?;
                if presented.pop() != Some(b'\n') || presented != token.as_bytes() {
                    return Err(FAILED);
                }
                Ok(reader)
            })
            .await
            .map_err(|_| TIMEOUT)??;
            self.socket = Some(socket);
        } else {
            deadline = deadline.min(self.expires);
            let data = format!("{}\n", json!(call));
            let socket = self.socket.as_mut().ok_or(FAILED)?;
            timeout_at(deadline, socket.get_mut().write_all(data.as_bytes()))
                .await
                .map_err(|_| TIMEOUT)?
                .map_err(|_| FAILED)?;
        }
        let reader = self.socket.as_mut().ok_or(FAILED)?;
        let mut line = Vec::new();
        let limit = super::super::LIMIT;
        timeout_at(
            deadline,
            reader.take(limit as u64 + 1).read_until(b'\n', &mut line),
        )
        .await
        .map_err(|_| TIMEOUT)?
        .map_err(|_| FAILED)?;
        if line.len() > limit || line.last() != Some(&b'\n') {
            return Err(FAILED);
        }
        serde_json::from_slice(&line).map_err(|_| FAILED)
    }

    async fn start(&mut self, request: Value, deadline: Instant) -> Result<&mut worker::Worker> {
        let (worker, mut stdin) = worker::spawn(&self.approval).await?;
        let worker = self.worker.insert(worker);
        worker::send(worker, &mut stdin, request, deadline).await?;
        Ok(worker)
    }
}
