use super::{Result, config, probe};
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, path::Path};

type Fields = BTreeMap<String, String>;
pub(super) type Snapshot = BTreeMap<String, Fields>;

fn digest(value: &impl Serialize) -> String {
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(value).expect("serializable MCP definition"))
    )
}

fn fields(item: &Value) -> Result<Fields> {
    let object = item.as_object().ok_or("invalid MCP tool definition")?;
    if !item["inputSchema"].is_object() {
        return Err("invalid MCP tool schema");
    }
    let mut fields = Fields::new();
    for key in [
        "name",
        "title",
        "description",
        "inputSchema",
        "outputSchema",
        "annotations",
    ] {
        if let Some(value) = object.get(key) {
            fields.insert(key.into(), digest(value));
        }
    }
    let extra: BTreeMap<_, _> = object
        .iter()
        .filter(|(k, _)| !fields.contains_key(*k))
        .collect();
    if !extra.is_empty() {
        fields.insert("extensions".into(), digest(&extra));
    }
    Ok(fields)
}

pub(super) fn snapshot(items: &[Value]) -> Result<Snapshot> {
    let mut result = Snapshot::new();
    for item in items {
        let name = item["name"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 256)
            .ok_or("invalid MCP tool name")?;
        if result.insert(name.into(), fields(item)?).is_some() {
            return Err("duplicate MCP tool name");
        }
    }
    Ok(result)
}

fn label(name: &str) -> String {
    if name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
    {
        name.into()
    } else {
        format!("tool-{}", &digest(&name)[..12])
    }
}

fn diff(old: &Snapshot, new: &Snapshot) -> Vec<String> {
    let mut changes = Vec::new();
    for (name, fields) in old {
        match new.get(name) {
            None => changes.push(format!("- {}", label(name))),
            Some(current) if current != fields => {
                let keys = fields
                    .keys()
                    .chain(current.keys())
                    .filter(|k| fields.get(*k) != current.get(*k))
                    .collect::<std::collections::BTreeSet<_>>();
                let keys = keys
                    .into_iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join(", ");
                changes.push(format!("~ {} ({keys})", label(name)));
            }
            _ => {}
        }
    }
    for name in new.keys().filter(|n| !old.contains_key(*n)) {
        changes.push(format!("+ {}", label(name)));
    }
    changes
}

pub(super) fn filter(pin: &Snapshot, items: &mut Vec<Value>, report: bool) -> Result<()> {
    let live = snapshot(items)?;
    if report {
        let changes = diff(pin, &live);
        for change in changes.iter().take(20) {
            crate::paths::write_stderr_line(format_args!("MCP definition changed {change}"));
        }
        if changes.len() > 20 {
            crate::paths::write_stderr_line(format_args!("{} more changes", changes.len() - 20));
        }
    }
    items.retain(|item| {
        let name = item["name"].as_str().unwrap();
        pin.get(name) == live.get(name)
    });
    Ok(())
}

pub(super) async fn review(path: &Path, name: &str, accept: Option<&str>) -> Result<()> {
    let servers = config::load(path)?;
    let server = servers.get(name).ok_or("unknown MCP server")?;
    if !server.enabled {
        return Err("MCP server disabled");
    }
    let items = probe::discover(server).await?;
    let current = snapshot(&items)?;
    let token = digest(&(name, server, &current));
    if server.pin.as_ref() == Some(&current) {
        if accept.is_some() {
            return Err("MCP snapshot already pinned");
        }
        println!("MCP definitions unchanged");
        return Ok(());
    }
    if let Some(old) = &server.pin {
        let changes = diff(old, &current);
        for entry in changes.iter().take(20) {
            println!("{entry}");
        }
        if changes.len() > 20 {
            println!("{} more changes", changes.len() - 20);
        }
        println!("Review digest {token}");
        if accept.is_none() {
            return Ok(());
        }
    }
    if let Some(approved) = accept
        && approved != token
    {
        return Err("MCP review digest mismatch");
    }
    config::update(path, |servers| {
        let entry = servers
            .get_mut(name)
            .ok_or("MCP server changed during review")?;
        if entry != server {
            return Err("MCP server changed during review");
        }
        entry.pin = Some(current);
        Ok(())
    })?;
    println!("Pinned {name} with {} tools", items.len());
    Ok(())
}
