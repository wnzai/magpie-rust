use super::{
    Result,
    backend::Backend,
    config::{self, CLIENTS, Server},
    pin,
};
use serde_json::{Value, json};
use std::{
    path::Path,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

pub(super) async fn discover(server: &Server) -> Result<Vec<Value>> {
    let mut version = None;
    inspect(server, &mut version).await
}

async fn inspect(server: &Server, version: &mut Option<String>) -> Result<Vec<Value>> {
    let (lifetime, mut closed) = mpsc::channel(1);
    let backend = Backend::new(server.clone(), lifetime);
    let result = tokio::time::timeout(
        Duration::from_secs(server.timeout),
        backend.inspect(version),
    )
    .await;
    drop(backend);
    tokio::time::timeout(Duration::from_secs(2), closed.recv())
        .await
        .map_err(|_| "MCP cleanup timed out")?;
    result.map_err(|_| "MCP request timed out")?
}

fn category(message: &str) -> &'static str {
    match message {
        "MCP executable not found" => "notfound",
        "cannot start MCP subprocess" => "start",
        "MCP subprocess disconnected" => "exited",
        "MCP request timed out" | "MCP cleanup timed out" => "timeout",
        "MCP HTTP connection refused" | "MCP executable refused" => "refused",
        "MCP HTTP authorization required"
        | "missing MCP bearer token"
        | "empty MCP bearer token"
        | "invalid MCP bearer token" => "auth",
        "MCP HTTP request rejected"
        | "MCP HTTP session expired"
        | "MCP HTTP connection failed"
        | "MCP HTTP response interrupted"
        | "MCP event stream interrupted" => "http",
        _ => "protocol",
    }
}

async fn check(name: &str, server: &Server) -> Value {
    let started = Instant::now();
    let mut version = None;
    let result = inspect(server, &mut version)
        .await
        .and_then(|items| pin::snapshot(&items));
    let list_ms = started.elapsed().as_millis();
    let mut row = json!({"name":name,"protocol":version,"list_ms":list_ms,"tools":0,"clients":{}});
    match result {
        Err(message) => {
            let why = category(message);
            row["why"] = json!(why);
            row["state"] = json!(if why == "auth" { "auth" } else { "error" });
        }
        Ok(live) => {
            let mut visible = live.clone();
            if let Some(pin) = &server.pin {
                visible.retain(|name, fields| pin.get(name) == Some(fields));
                row["drift"] = json!(pin != &live);
            }
            row["state"] = json!("ok");
            row["why"] = Value::Null;
            row["tools"] = json!(live.len());
            for client in CLIENTS {
                if server.visible(client) {
                    row["clients"][client] = json!(
                        visible
                            .keys()
                            .filter(|name| server.allowed(client, name))
                            .count()
                    );
                }
            }
        }
    }
    row
}

pub(super) async fn doctor(path: &Path, selected: &str, json: bool) -> Result<()> {
    let servers = config::load(path)?;
    if !selected.is_empty() && !servers.get(selected).is_some_and(|s| s.enabled) {
        return Err("unknown or disabled MCP server");
    }
    let mut rows = Vec::new();
    for (name, server) in &servers {
        if !server.enabled || (!selected.is_empty() && selected != name) {
            continue;
        }
        if config::load(path)?.get(name) != Some(server) {
            return Err("MCP registration changed during probe");
        }
        rows.push(check(name, server).await);
    }
    if json {
        println!("{}", Value::Array(rows));
    } else {
        for row in rows {
            println!("{row}");
        }
    }
    Ok(())
}
