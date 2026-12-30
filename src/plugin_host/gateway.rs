mod scope;

use super::{Approval, Result, registration, worker};
use crate::{Config, Gateway, block_patterns, failure, inspect_json_object};
use axum::{
    body::Bytes,
    http::{HeaderMap, StatusCode, header},
    response::Response,
};
use clap::{Args, ValueEnum};
use scope::{RequestScope, RequestScopes};
use serde_json::{Value, json};

#[derive(Clone, Copy, ValueEnum)]
enum Hook {
    Request,
    Response,
    Both,
    Event,
    EventToolCalls,
}

#[derive(Args)]
pub(crate) struct Settings {
    /// Run one enabled local middleware for direct Chat Completions.
    #[arg(long, requires_all = ["middleware_sha256", "middleware_model", "middleware_hook"])]
    middleware: Option<String>,
    /// Exact reviewed digest from plugin host inspect.
    #[arg(long, requires = "middleware")]
    middleware_sha256: Option<String>,
    /// Exact incoming model, without wildcards.
    #[arg(long, requires = "middleware")]
    middleware_model: Option<String>,
    /// Explicitly select which message content the plugin may receive.
    #[arg(long, requires = "middleware")]
    middleware_hook: Option<Hook>,
    /// Non-secret JSON object passed as ctx.options.
    #[arg(long, requires = "middleware")]
    middleware_options: Option<String>,
    /// Opt into extra non-streaming Chat onRequest fields or read-only model context (repeatable).
    #[arg(long = "middleware-scope", requires = "middleware", value_enum)]
    middleware_scope: Vec<RequestScope>,
}

pub(crate) struct Binding {
    name: String,
    approval: Approval,
    generation: Option<u64>,
    model: String,
    hook: Hook,
    options: Value,
    scopes: RequestScopes,
}

impl Binding {
    pub(crate) async fn start(config: &Config) -> Result<Option<Self>> {
        let settings = &config.middleware;
        let Some(name) = &settings.middleware else {
            return Ok(None);
        };
        if !config.listen.ip().is_loopback()
            || config.upstream.is_none()
            || config.routes.anthropic_upstream.is_some()
            || !config.routes.fallback.is_empty()
        {
            return Err(
                "middleware requires a loopback listener and a direct upstream without fallback",
            );
        }
        let entry = registration(name)?;
        let approval = entry.approval;
        if settings.middleware_sha256.as_deref() != Some(&approval.sha256) {
            return Err("middleware digest differs from the enabled approval");
        }
        approval.check(None)?;
        worker::bun().await?;
        let model = settings
            .middleware_model
            .as_ref()
            .filter(|m| !m.trim().is_empty() && !m.contains('*'))
            .ok_or("expected an exact middleware model")?;
        let options: Value =
            serde_json::from_str(settings.middleware_options.as_deref().unwrap_or("{}"))
                .map_err(|_| "invalid middleware options")?;
        if !options.is_object() {
            return Err("expected a middleware options object");
        }
        let hook = settings.middleware_hook.ok_or("missing middleware hook")?;
        let scopes = RequestScopes::from_list(&settings.middleware_scope);
        if scopes.any() && !matches!(hook, Hook::Request | Hook::Both) {
            return Err("--middleware-scope requires --middleware-hook request or both");
        }
        let binding = Self {
            name: name.clone(),
            approval,
            generation: entry.generation,
            model: model.clone(),
            hook,
            options,
            scopes,
        };
        // Event mode checks the export in its single per-stream handshake.
        if !binding.event_enabled() {
            let hooks = match binding.hook {
                Hook::Request => json!(["onRequest"]),
                Hook::Response => json!(["onResponse"]),
                Hook::Both => json!(["onRequest", "onResponse"]),
                Hook::Event | Hook::EventToolCalls => unreachable!(),
            };
            let input = json!({"hook":"check","body":hooks}).to_string();
            let result =
                worker::invoke_script(&binding.approval, include_str!("gateway.mjs"), &input, 1)
                    .await?;
            if result != true {
                return Err("middleware entry lacks the selected onRequest or onResponse hook");
            }
        }
        Ok(Some(binding))
    }

    pub(crate) fn matches(&self, model: Option<&str>) -> bool {
        model == Some(&self.model)
    }

    pub(crate) fn response_enabled(&self) -> bool {
        matches!(self.hook, Hook::Response | Hook::Both)
    }

    pub(crate) fn event_enabled(&self) -> bool {
        matches!(self.hook, Hook::Event | Hook::EventToolCalls)
    }

    pub(crate) fn check_active(&self) -> Result<()> {
        let entry = registration(&self.name)?;
        if entry.approval != self.approval || entry.generation != self.generation {
            return Err("middleware approval changed");
        }
        Ok(())
    }

    async fn invoke(&self, hook: &str, body: Value, model: Option<&str>) -> Result<Option<Value>> {
        self.check_active()?;
        let mut payload = json!({"hook":hook,"body":body,"options":self.options});
        if let Some(model) = model {
            payload["model"] = json!(model);
        }
        let input = payload.to_string();
        if input.len() > super::super::LIMIT {
            return Err("middleware input too large");
        }
        let result =
            worker::invoke_script(&self.approval, include_str!("gateway.mjs"), &input, 1).await?;
        self.check_active()?;
        if result["unchanged"] == true {
            return Ok(None);
        }
        if result.get("rejected").is_some() {
            return Err("middleware rejected");
        }
        result
            .get("body")
            .cloned()
            .map(Some)
            .ok_or("invalid middleware output")
    }

    pub(crate) async fn request(
        &self,
        state: &Gateway,
        headers: &HeaderMap,
        bytes: &Bytes,
    ) -> std::result::Result<Bytes, Response> {
        let unsupported = || {
            failure(
                StatusCode::BAD_REQUEST,
                "middleware_unsupported_request",
                0,
                0,
                "request",
            )
        };
        let (body, duplicate) =
            block_patterns::parse_json_checking_duplicates(bytes).map_err(|_| unsupported())?;
        if duplicate
            || body
                .get("stream")
                .is_some_and(|v| v != self.event_enabled())
            || (self.event_enabled() && body["stream"] != true)
            || headers
                .get_all(header::CONTENT_ENCODING)
                .iter()
                .any(|v| !v.as_bytes().eq_ignore_ascii_case(b"identity"))
        {
            return Err(unsupported());
        }
        if self.event_enabled() {
            self.check_active().map_err(error)?;
            return Ok(bytes.clone());
        }
        let messages = &body["messages"];
        if !text_messages(messages) {
            return Err(unsupported());
        }
        if matches!(self.hook, Hook::Response) {
            self.check_active()
                .and_then(|()| self.approval.check(None))
                .map_err(error)?;
            return Ok(bytes.clone());
        }
        if !self.scopes.any() {
            let Some(output) = self
                .invoke("onRequest", json!({"messages":messages}), None)
                .await
                .map_err(error)?
            else {
                return Ok(bytes.clone());
            };
            if output.as_object().is_none_or(|o| o.len() != 1)
                || !text_messages(&output["messages"])
            {
                return Err(error("invalid middleware output"));
            }
            if output["messages"] == *messages {
                return Ok(bytes.clone());
            }
            let idx = inspect_json_object(bytes).map_err(|_| unsupported())?;
            let range = &idx
                .entries
                .iter()
                .find(|(key, _)| key == "messages")
                .ok_or_else(unsupported)?
                .1;
            let mut out = bytes.to_vec();
            out.splice(range.clone(), output["messages"].to_string().bytes());
            if out.len() as u64 > state.config.max_request_bytes {
                return Err(crate::body_failure(
                    "/v1/chat/completions",
                    crate::REJECTED,
                    "request_bytes_exceeded",
                    out.len() as u64,
                    state.config.max_request_bytes,
                ));
            }
            return Ok(out.into());
        }

        let projected =
            scope::project_request(&body, &self.model, self.scopes).map_err(|_| unsupported())?;
        let ctx_model = self.scopes.model_context.then_some(self.model.as_str());
        let Some(output) = self
            .invoke("onRequest", projected.body.clone(), ctx_model)
            .await
            .map_err(error)?
        else {
            return Ok(bytes.clone());
        };
        let patch = scope::validate_output(&projected, &output).map_err(error)?;
        if patch.is_empty() {
            return Ok(bytes.clone());
        }
        let out = scope::apply_patch(bytes, &patch).map_err(|_| unsupported())?;
        if out.len() as u64 > state.config.max_request_bytes {
            return Err(crate::body_failure(
                "/v1/chat/completions",
                crate::REJECTED,
                "request_bytes_exceeded",
                out.len() as u64,
                state.config.max_request_bytes,
            ));
        }
        Ok(out.into())
    }

    pub(crate) async fn open_events(&self) -> Result<super::events::Worker> {
        self.check_active()?;
        let scope = match self.hook {
            Hook::Event => super::events::Scope::Content,
            Hook::EventToolCalls => super::events::Scope::ToolCalls,
            _ => return Err("middleware event hook is not enabled"),
        };
        super::events::Worker::start(&self.approval, &self.options, scope).await
    }

    pub(crate) async fn response(&self, bytes: &Bytes) -> Result<Bytes> {
        let invalid = "invalid middleware output";
        let (mut body, duplicate) =
            block_patterns::parse_json_checking_duplicates(bytes).map_err(|_| invalid)?;
        if duplicate {
            return Err(invalid);
        }
        let choices = body
            .get_mut("choices")
            .and_then(Value::as_array_mut)
            .ok_or(invalid)?;
        let mut changed = false;
        let mut text = Vec::new();
        for choice in choices.iter() {
            let content = choice["message"]["content"].as_str().ok_or(invalid)?;
            text.push(json!({"message":{"content":content}}));
        }
        let Some(output) = self
            .invoke("onResponse", json!({"choices":text}), None)
            .await?
        else {
            return Ok(bytes.clone());
        };
        let edited = output["choices"]
            .as_array()
            .filter(|a| a.len() == choices.len())
            .ok_or(invalid)?;
        for (choice, edit) in choices.iter_mut().zip(edited) {
            let content = edit["message"]["content"].as_str().ok_or(invalid)?;
            if edit != &json!({"message":{"content":content}}) {
                return Err(invalid);
            }
            if choice["message"]["content"] != content {
                changed = true;
                choice["message"]["content"] = json!(content);
            }
        }
        if output.as_object().is_none_or(|o| o.len() != 1) {
            return Err(invalid);
        }
        if !changed {
            return Ok(bytes.clone());
        }
        let out = serde_json::to_vec(&body).map_err(|_| invalid)?;
        if out.len() > crate::MAX_JSON_BODY_BYTES {
            return Err(invalid);
        }
        Ok(out.into())
    }
}

pub(super) fn text_messages(messages: &Value) -> bool {
    messages.as_array().is_some_and(|a| {
        !a.is_empty()
            && a.iter().all(|m| {
                m.as_object().is_some_and(|o| o.len() == 2)
                    && matches!(
                        m["role"].as_str(),
                        Some("user" | "assistant" | "system" | "developer")
                    )
                    && m["content"].is_string()
            })
    })
}

pub(crate) fn error(reason: &'static str) -> Response {
    let (status, code) = match reason {
        "middleware rejected" => (StatusCode::FORBIDDEN, "middleware_rejected"),
        "Bun plugin timed out" => (StatusCode::GATEWAY_TIMEOUT, "middleware_timeout"),
        _ => (StatusCode::BAD_GATEWAY, "middleware_failed"),
    };
    failure(status, code, 0, 0, "middleware")
}
