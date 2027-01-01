use super::{Command, Registry, Result, source};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

// A preview does not take the writer lock. On acceptance edit() has already
// taken it and re-read the registry, so compare against a newly computed plan.
pub(super) fn plan(entries: &mut Registry, command: Command) -> Result<Value> {
    let (plugin, path, accept) = match command {
        Command::Update {
            plugin,
            path,
            accept,
        } => (plugin, Some(path), accept),
        Command::Rollback { plugin, accept } => (plugin, None, accept),
        _ => unreachable!(),
    };
    let row = entries
        .get_mut(&plugin.name)
        .ok_or("unknown local plugin")?;
    let (operation, next) = if let Some(path) = path {
        row.approval.check(None)?;
        let candidate = source::select(&path, None, row.approval.middleware_entry)?;
        if candidate.path.starts_with(&row.approval.path)
            || row.approval.path.starts_with(&candidate.path)
        {
            return Err("use a separate local version outside the current plugin");
        }
        if row.approval.package != candidate.package {
            return Err("package name changed, inspect and trust as a new registration");
        }
        if candidate.sha256 == row.approval.sha256 {
            return Err("the same plugin files are already registered");
        }
        ("update", candidate)
    } else {
        let old = row.previous.as_ref().ok_or("no previous local version")?;
        old.check(None)?;
        ("rollback", old.clone())
    };
    let bytes = serde_json::to_vec(&("plugin-switch-v1", operation, &plugin.name, &row, &next))
        .map_err(|_| "invalid registration")?;
    let review = format!("{:x}", Sha256::digest(bytes));
    let Some(accept) = accept else {
        return Ok(
            json!({"action":"preview","operation":operation,"name":plugin.name,
            "from":row.approval,"to":next,"enabled":row.enabled,
            "result":"disabled","review":review}),
        );
    };
    if accept != review {
        return Err("review digest mismatch, preview the plugin change again");
    }
    let old = std::mem::replace(&mut row.approval, next);
    row.previous = (operation == "update").then_some(old);
    row.tool_options = None;
    row.provider_options.clear();
    row.skills = None;
    row.enabled = false;
    row.generation = super::generation()?;
    Ok(
        json!({"action":operation,"name":plugin.name,"status":"disabled",
        "approval":row.approval}),
    )
}
