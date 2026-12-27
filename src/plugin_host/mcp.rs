use super::{Approval, Result, active};
use serde_json::{Value, json};
use std::io::{BufRead, Read, Write};

const LIMIT: usize = 4 * 1024 * 1024;
const IO: &str = "plugin MCP stdio failed";
const INVALID: &str = "invalid Bun plugin response";

async fn invoke(
    name: &str,
    approval: &Approval,
    timeout: u64,
    call: Option<&Value>,
) -> Result<Value> {
    if active(name)? != *approval {
        return Err("plugin approval changed, restart the host");
    }
    let request = json!({"name":name,"timeout":timeout,"call":call});
    let output = super::worker::invoke(approval, request, timeout).await?;
    if call.is_none() && !output["tools"].is_array() {
        return Err(INVALID);
    }
    if call.is_some() && !output["content"].is_array() && output["unknown"] != true {
        return Err(INVALID);
    }
    Ok(output)
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

async fn reply(name: &str, approval: &Approval, timeout: u64, request: Value) -> Option<Value> {
    let id = &request["id"];
    let method = request["method"].as_str();
    if request["jsonrpc"] != "2.0"
        || method.is_none()
        || !(id.is_null() || id.is_string() || id.is_i64() || id.is_u64())
    {
        return Some(error(&Value::Null, -32600, "Invalid Request"));
    }
    if !request.as_object()?.contains_key("id") {
        return None;
    }
    let params = &request["params"];
    let result = match method? {
        "initialize" => {
            const VERSIONS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];
            let version = params["protocolVersion"]
                .as_str()
                .filter(|v| VERSIONS.contains(v))
                .unwrap_or("2025-11-25");
            json!({"protocolVersion":version,"capabilities":{"tools":{}},"serverInfo":{"name":"magpie-rust-plugin-host","version":env!("CARGO_PKG_VERSION")}})
        }
        "ping" => json!({}),
        "tools/list" => match invoke(name, approval, timeout, None).await {
            Ok(tools) => tools,
            Err(e) => return Some(error(id, -32603, e)),
        },
        "tools/call" => {
            if !params["name"].is_string()
                || (!params["arguments"].is_null() && !params["arguments"].is_object())
            {
                return Some(error(id, -32602, "expected tool name and object arguments"));
            }
            let args = params["arguments"].as_object().cloned().unwrap_or_default();
            let call = json!({"name":params["name"],"arguments":args});
            match invoke(name, approval, timeout, Some(&call)).await {
                Ok(value) if value["unknown"] == true => {
                    return Some(error(id, -32602, "unknown tool"));
                }
                Ok(value) => value,
                Err(e) => json!({"isError":true,"content":[{"type":"text","text":e}]}),
            }
        }
        _ => return Some(error(id, -32601, "Method not found")),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

pub(super) async fn serve(name: &str, timeout: u64) -> Result<()> {
    let approval = active(name)?;
    approval.check(None)?;
    super::worker::bun()?;
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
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
        let response = match serde_json::from_slice(&line) {
            Ok(request) => reply(name, &approval, timeout, request).await,
            Err(_) => Some(error(&Value::Null, -32700, "Parse error")),
        };
        if let Some(response) = response {
            writeln!(output, "{response}")
                .and_then(|_| output.flush())
                .map_err(|_| IO)?;
        }
    }
}
