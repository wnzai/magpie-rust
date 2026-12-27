use super::{Result, mcp::error};
use serde_json::Value;
use std::{
    collections::VecDeque,
    io::{BufRead, Read, Write},
};
use tokio::sync::mpsc;

const LIMIT: usize = 4 * 1024 * 1024;
const MAX_PENDING: usize = 16;
const IO: &str = "plugin MCP stdio failed";

type Frame = Result<Option<Value>>;

fn read_input(tx: &mpsc::Sender<Frame>) -> Result<()> {
    let mut input = std::io::stdin().lock();
    loop {
        let mut line = Vec::new();
        if input
            .by_ref()
            .take(LIMIT as u64 + 1)
            .read_until(b'\n', &mut line)
            .map_err(|_| IO)?
            == 0
        {
            return Ok(());
        }
        if line.len() > LIMIT {
            return Err("plugin MCP request exceeds 4 MiB");
        }
        if tx
            .blocking_send(Ok(serde_json::from_slice(&line).ok()))
            .is_err()
        {
            return Ok(());
        }
    }
}

pub(super) fn send(response: &Value) -> Result<()> {
    let mut output = std::io::stdout().lock();
    writeln!(output, "{response}")
        .and_then(|_| output.flush())
        .map_err(|_| IO)
}

pub(super) struct Queue {
    input: mpsc::Receiver<Frame>,
    pending: VecDeque<Value>,
}

impl Queue {
    pub fn new() -> Self {
        let (tx, input) = mpsc::channel(4);
        std::thread::spawn(move || {
            if let Err(error) = read_input(&tx) {
                let _ = tx.blocking_send(Err(error));
            }
        });
        Self {
            input,
            pending: VecDeque::new(),
        }
    }

    // Consume control messages before capacity checks. Only a matching active
    // request interrupts the worker. A queued target is removed before dispatch.
    fn ingest(&mut self, frame: Frame, active: Option<&Value>) -> Result<bool> {
        let Some(message) = frame? else {
            send(&error(&Value::Null, -32700, "Parse error"))?;
            return Ok(false);
        };
        let id = &message["id"];
        if message["jsonrpc"] != "2.0" || !message["method"].is_string() {
            send(&error(&Value::Null, -32600, "Invalid Request"))?;
        } else if message.get("id").is_none() {
            if message["method"] == "notifications/cancelled" {
                let target = &message["params"]["requestId"];
                if Some(target) == active {
                    return Ok(true);
                }
                if let Some(index) = self
                    .pending
                    .iter()
                    .position(|request| request["id"] == *target)
                {
                    self.pending.remove(index);
                    send(&error(target, -32800, "Request cancelled"))?;
                }
            }
        } else if !(id.is_string() || id.is_i64() || id.is_u64())
            || Some(id) == active
            || self.pending.iter().any(|request| request["id"] == *id)
        {
            send(&error(
                &Value::Null,
                -32600,
                "invalid or duplicate request ID",
            ))?;
        } else if self.pending.len() >= MAX_PENDING {
            send(&error(id, -32000, "plugin request queue full"))?;
        } else {
            self.pending.push_back(message);
        }
        Ok(false)
    }

    pub async fn next(&mut self) -> Result<Option<Value>> {
        loop {
            // Process any already-read cancellation or EOF before starting a job.
            while let Ok(frame) = self.input.try_recv() {
                self.ingest(frame, None)?;
            }
            if self.input.is_closed() {
                return Ok(None);
            }
            if let Some(request) = self.pending.pop_front() {
                return Ok(Some(request));
            }
            let Some(frame) = self.input.recv().await else {
                return Ok(None);
            };
            self.ingest(frame, None)?;
        }
    }

    pub async fn during(&mut self, active: &Value) -> Result<Option<()>> {
        while let Some(frame) = self.input.recv().await {
            if self.ingest(frame, Some(active))? {
                return Ok(Some(()));
            }
        }
        Ok(None)
    }
}
