mod tool_calls;
use super::{Approval, Result, worker};
use crate::{Gateway, sse::MAX_EVENT_BYTES, usage::Chunk};
use futures_util::{Stream, StreamExt, pin_mut};
use serde_json::{Value, json};
use std::{io, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout},
};
use tool_calls::ToolCallBudget;

const FAILED: &str = "middleware_event_failed";
const INVALID: &str = "middleware_invalid_event";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Scope {
    Content,
    ToolCalls,
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Keep,
    Drop,
}

pub(crate) struct Worker {
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    child: worker::Worker,
    scope: Scope,
    budget: ToolCallBudget,
}

impl Worker {
    pub(super) async fn start(approval: &Approval, options: &Value, scope: Scope) -> Result<Self> {
        let (child, stdin, stdout) = worker::spawn_script(
            approval,
            include_str!("events.mjs"),
            Some(&options.to_string()),
            true,
        )
        .await?;
        let mut worker = Self {
            stdin,
            stdout: BufReader::new(stdout.ok_or(FAILED)?),
            child,
            scope,
            budget: ToolCallBudget::default(),
        };
        if worker.exchange(None).await? != json!({"ready":true}) {
            worker.child.stop().await;
            return Err(FAILED);
        }
        Ok(worker)
    }

    async fn exchange(&mut self, event: Option<Value>) -> Result<Value> {
        let result = tokio::time::timeout(Duration::from_secs(1), async {
            if let Some(event) = event {
                let line = event.to_string();
                if line.len() > super::super::LIMIT {
                    return Err(INVALID);
                }
                self.stdin
                    .write_all(line.as_bytes())
                    .await
                    .map_err(|_| FAILED)?;
                self.stdin.write_all(b"\n").await.map_err(|_| FAILED)?;
            }
            let mut reply = Vec::new();
            (&mut self.stdout)
                .take(super::super::LIMIT as u64 + 1)
                .read_until(b'\n', &mut reply)
                .await
                .map_err(|_| FAILED)?;
            if reply.last() != Some(&b'\n') {
                return Err(FAILED);
            }
            serde_json::from_slice(&reply).map_err(|_| FAILED)
        })
        .await;
        match result {
            Ok(value) => value,
            Err(_) => {
                self.child.stop().await;
                Err("Bun plugin timed out")
            }
        }
    }

    pub(crate) fn stream(
        mut self,
        state: Arc<Gateway>,
        events: impl Stream<Item = io::Result<Chunk>> + Send,
        report_error: impl Fn(&'static str) + Send,
    ) -> impl Stream<Item = io::Result<Chunk>> + Send {
        async_stream::try_stream! {
            pin_mut!(events);
            let binding = state.middleware.as_ref().ok_or_else(|| io::Error::other(FAILED))?;
            while let Some(event) = events.next().await {
                let mut chunk = event?;
                let result = async {
                    binding.check_active()?;
                    let action = self.edit(&mut chunk).await?;
                    binding.check_active()?;
                    Ok(action)
                }.await;
                match result {
                    Ok(Action::Keep) => yield chunk,
                    Ok(Action::Drop) => continue,
                    Err(reason) => {
                        self.child.stop().await;
                        report_error(reason);
                        Err(io::Error::other(reason))?;
                    }
                }
            }
            if self.scope == Scope::ToolCalls && self.budget.has_unreleased_holds() {
                self.child.stop().await;
                report_error(INVALID);
                Err(io::Error::other(INVALID))?;
            }
            self.child.stop().await;
        }
    }

    async fn edit(&mut self, chunk: &mut Chunk) -> Result<Action> {
        match self.scope {
            Scope::Content => self.edit_content(chunk).await.map(|()| Action::Keep),
            Scope::ToolCalls => self.edit_tool_calls(chunk).await,
        }
    }

    async fn edit_content(&mut self, chunk: &mut Chunk) -> Result<()> {
        let Some(body) = event_body(chunk)? else {
            return Ok(());
        };
        if body.get("error").is_some_and(|e| !e.is_null())
            || (body.get("choices").is_none() && body.get("usage").is_some_and(Value::is_object))
        {
            return Ok(());
        }
        let choices = body
            .get_mut("choices")
            .and_then(Value::as_array_mut)
            .ok_or(INVALID)?;
        if choices.is_empty() {
            return Ok(());
        }
        let mut projected = Vec::new();
        for choice in choices.iter() {
            let index = choice["index"]
                .as_u64()
                .filter(|n| *n <= u32::MAX as u64)
                .ok_or(INVALID)?;
            let delta = choice["delta"].as_object().ok_or(INVALID)?;
            let mut text = json!({"index":index,"delta":{}});
            if let Some(content) = delta.get("content").filter(|c| !c.is_null()) {
                if !content.is_string() {
                    return Err(INVALID);
                }
                text["delta"]["content"] = content.clone();
            }
            if let Some(reason) = choice.get("finish_reason").filter(|r| !r.is_null()) {
                if !matches!(
                    reason.as_str(),
                    Some("stop" | "length" | "tool_calls" | "content_filter" | "function_call")
                ) {
                    return Err(INVALID);
                }
                text["finish_reason"] = reason.clone();
            }
            projected.push(text);
        }
        let result = self.exchange(Some(json!({"choices":projected}))).await?;
        if result == json!({"unchanged":true}) {
            return Ok(());
        }
        let result = &result["body"];
        let edits = result["choices"]
            .as_array()
            .filter(|a| a.len() == choices.len())
            .ok_or(INVALID)?;
        if result.as_object().is_none_or(|o| o.len() != 1) {
            return Err(INVALID);
        }
        let mut changed = false;
        for ((choice, original), edit) in choices.iter_mut().zip(projected).zip(edits) {
            if edit == &original {
                continue;
            }
            let content = edit["delta"]["content"].as_str().ok_or(INVALID)?;
            let mut expected = original;
            expected["delta"]["content"] = json!(content);
            if edit != &expected {
                return Err(INVALID);
            }
            choice["delta"]["content"] = json!(content);
            changed = true;
        }
        if changed {
            chunk.bytes = replace_data(&chunk.bytes, chunk.parsed.as_ref().ok_or(INVALID)?)?;
        }
        Ok(())
    }
}

// A streaming validator can return token counts without retaining a JSON
// tree. Materialize it only for an enabled event hook, preserving raw bytes
// and the original usage accounting when the hook leaves the event alone.
fn event_body(chunk: &mut Chunk) -> Result<Option<&mut Value>> {
    if chunk.parsed.is_none() {
        let raw = chunk
            .bytes
            .strip_prefix(b"\xef\xbb\xbf")
            .unwrap_or(&chunk.bytes);
        let mut lines = raw
            .split(|b| matches!(b, b'\r' | b'\n'))
            .filter_map(|line| {
                let value = line.strip_prefix(b"data:")?;
                Some(value.strip_prefix(b" ").unwrap_or(value))
            });
        let Some(first) = lines.next() else {
            return Ok(None);
        };
        let mut data = std::borrow::Cow::Borrowed(first);
        for line in lines {
            let buf = data.to_mut();
            buf.push(b'\n');
            buf.extend_from_slice(line);
        }
        if data.is_empty() || data.as_ref() == b"[DONE]" {
            return Ok(None);
        }
        chunk.parsed = Some(serde_json::from_slice(&data).map_err(|_| INVALID)?);
    }
    Ok(chunk.parsed.as_mut())
}

// Keep comments, event names, IDs, BOM and the original terminator. A changed
// multiline JSON value becomes one data line, without changing other fields.
fn replace_data(raw: &[u8], body: &Value) -> Result<axum::body::Bytes> {
    let mut out = Vec::new();
    let mut replaced = false;
    let mut rest = raw;
    if let Some(bytes) = rest.strip_prefix(b"\xef\xbb\xbf") {
        out.extend_from_slice(b"\xef\xbb\xbf");
        rest = bytes;
    }
    while !rest.is_empty() {
        let end = rest
            .iter()
            .position(|b| matches!(b, b'\r' | b'\n'))
            .ok_or(INVALID)?;
        let len = end
            + if rest[end..].starts_with(b"\r\n") {
                2
            } else {
                1
            };
        if !rest.starts_with(b"data:") {
            out.extend_from_slice(&rest[..len]);
        } else if !replaced {
            out.extend_from_slice(b"data: ");
            serde_json::to_writer(&mut out, body).map_err(|_| INVALID)?;
            out.extend_from_slice(&rest[end..len]);
            replaced = true;
        }
        rest = &rest[len..];
    }
    if !replaced || out.len() > MAX_EVENT_BYTES {
        return Err(INVALID);
    }
    Ok(out.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Bytes;

    #[test]
    fn event_hook_accepts_scanner_only_chunks_and_preserves_framing() {
        let raw = Bytes::from_static(
            b"\xef\xbb\xbfid: 42\r\n: beat\r\ndata: {\"choices\":\r\ndata: []}\r\n\r\n",
        );
        let mut chunk = Chunk::from(raw.clone());
        assert_eq!(
            *event_body(&mut chunk).unwrap().unwrap(),
            json!({"choices":[]})
        );
        assert_eq!(chunk.bytes, raw);
        let replacement = json!({"choices":[{}]});
        assert_eq!(
            replace_data(&chunk.bytes, &replacement).unwrap().as_ref(),
            b"\xef\xbb\xbfid: 42\r\n: beat\r\ndata: {\"choices\":[{}]}\r\n\r\n"
        );
        chunk.parsed = Some(replacement.clone());
        assert_eq!(*event_body(&mut chunk).unwrap().unwrap(), replacement);
    }

    #[test]
    fn event_hook_skips_control_frames_but_rejects_malformed_payloads() {
        for line in [": ping\n\n", "data:\r\r", "data: [DONE]\n\n"] {
            let mut chunk = Chunk::from(Bytes::from_static(line.as_bytes()));
            assert!(event_body(&mut chunk).unwrap().is_none());
        }
        for line in [
            "data: {\n\n",
            "data: [DONE]\ndata: {}\n\n",
            "data: hello\n\n",
        ] {
            let mut chunk = Chunk::from(Bytes::from_static(line.as_bytes()));
            assert_eq!(event_body(&mut chunk).unwrap_err(), INVALID);
        }
    }
}
