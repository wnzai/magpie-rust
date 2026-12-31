//! Static, Rust-only adapters for catalog-seeded community agents.
use super::{Action, Adapter, IO, LIMIT, catalog_rows, write_config};
use crate::paths;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
};

#[derive(serde::Serialize, serde::Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
struct FileState {
    path: PathBuf,
    before: Option<String>,
    applied: String,
}
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    files: Vec<FileState>,
    addr: SocketAddr,
    model: String,
    catalog: String,
    #[serde(default)]
    registry_owner: Option<String>,
}

fn registry_owner() -> Option<String> {
    crate::clients::registry_owner()
}

fn read(path: &Path) -> Result<Option<String>, String> {
    super::read(path, LIMIT, false)
}
fn state_path(home: &Path, id: &str) -> PathBuf {
    home.join(format!(".magpie-rust-{id}.restore.json"))
}
fn load_state(home: &Path, id: &str) -> Result<Option<State>, String> {
    let p = state_path(home, id);
    match super::read(&p, LIMIT * 20, true)? {
        Some(s) => serde_json::from_str(&s).map(Some).map_err(|_| IO.into()),
        None => Ok(None),
    }
}
fn save_state(home: &Path, id: &str, s: &State) -> Result<(), String> {
    let p = state_path(home, id);
    let raw = serde_json::to_vec_pretty(s).map_err(|_| IO)?;
    if raw.len() as u64 > LIMIT * 20 {
        return Err(IO.into());
    }
    paths::write_atomic(&p, &raw, true, Some(0o600)).map_err(|_| IO.into())
}
fn safe_parent(home: &Path, path: &Path) -> Result<(), String> {
    let parent = path.parent().ok_or(IO)?;
    let rel = parent.strip_prefix(home).map_err(|_| IO)?;
    let mut cur = home.to_owned();
    for component in rel.components() {
        if !matches!(component, std::path::Component::Normal(_)) {
            return Err(IO.into());
        }
        cur.push(component);
        match cur.symlink_metadata() {
            Ok(m) if m.is_dir() => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            _ => return Err(IO.into()),
        }
    }
    Ok(())
}
fn valid_state(kind: Adapter, home: &Path, state: &State) -> Result<(), String> {
    let (ide, settings) = cow_paths(home);
    let (conn, set, cfg, dir) = junie_paths(home);
    let fixed: Vec<PathBuf> = if matches!(kind, Adapter::Cowork) {
        vec![ide, settings]
    } else if matches!(kind, Adapter::Workbuddy | Adapter::WorkbuddyAi) {
        vec![workbuddy_path(home, matches!(kind, Adapter::WorkbuddyAi))]
    } else {
        vec![conn, set, cfg]
    };
    if !state.addr.ip().is_loopback()
        || state.addr.port() == 0
        || fixed
            .iter()
            .any(|p| !state.files.iter().any(|f| f.path == *p))
    {
        return Err(IO.into());
    }
    let mut seen = std::collections::HashSet::new();
    for f in &state.files {
        if !seen.insert(&f.path) || f.applied.len() as u64 > LIMIT {
            return Err(IO.into());
        }
        if !fixed.contains(&f.path) {
            let doc: Value = serde_json::from_str(&f.applied).map_err(|_| IO)?;
            let id = doc["id"].as_str().ok_or(IO)?;
            if !matches!(kind, Adapter::Junie)
                || f.before.is_some()
                || f.path != dir.join(format!("magpie-{}.json", digest_id(id)))
            {
                return Err(IO.into());
            }
        }
        safe_parent(home, &f.path)?;
    }
    Ok(())
}

fn parse(path: &Path) -> Result<(Option<String>, Value), String> {
    let raw = read(path)?;
    let text = raw.as_deref().unwrap_or("{}");
    let doc: Value = serde_json::from_str(text).map_err(|_| "Expected plain JSON")?;
    let node = crate::mcp_client::jsonc::parse_document(text).map_err(|_| IO)?;
    if !doc.is_object()
        || super::lorca::has_duplicate_keys(text)
        || !crate::clients::canonical_numbers(&node)
    {
        return Err(
            "Expected an object with unique keys and losslessly representable numbers".into(),
        );
    }
    Ok((raw, doc))
}
fn pretty(v: &Value) -> Result<String, String> {
    serde_json::to_string_pretty(v)
        .map(|s| s + "\n")
        .map_err(|_| IO.into())
}
fn digest_id(id: &str) -> String {
    let mut h = Sha256::new();
    h.update(id.as_bytes());
    let hex = format!("{:x}", h.finalize());
    hex[..24].to_owned()
}
fn row_context(row: &Value) -> Option<u64> {
    row.get("context_length")
        .or_else(|| row.get("context_window"))
        .and_then(Value::as_u64)
}

fn cow_paths(home: &Path) -> (PathBuf, PathBuf) {
    (
        home.join(".codely/ide-settings.json"),
        home.join(".codely/settings.json"),
    )
}
fn junie_paths(home: &Path) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
    (
        home.join(".junie/magpie/connection.json"),
        home.join(".junie/settings.json"),
        home.join(".junie/config.json"),
        home.join(".junie/magpie/models"),
    )
}

fn workbuddy_path(home: &Path, ai: bool) -> PathBuf {
    let dir = if !ai {
        std::env::var_os("WORKBUDDY_CONFIG_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    } else {
        None
    };
    dir.unwrap_or_else(|| home.join(if ai { ".workbuddy-ai" } else { ".workbuddy" }))
        .join("models.json")
}

fn workbuddy_entry(row: &Value, id: &str, addr: SocketAddr, ai: bool) -> Result<Value, String> {
    let context = catalog_rows::context(row).unwrap_or(200_000);
    let mut e = json!({
        "id": id, "name": catalog_rows::name(row).unwrap_or(id), "vendor": "magpie",
        "apiKey": if ai { "magpie-workbuddy-ai" } else { "magpie-workbuddy" },
        "url": format!("http://{addr}/agent/{}/v1/chat/completions", if ai { "workbuddy-ai" } else { "workbuddy" }),
        "maxInputTokens": context, "supportsToolCall": true,
        "supportsImages": catalog_rows::images(row), "supportsReasoning": false,
    });
    if context > 200_000 {
        e["contextWindow"] = json!({"supportedLengths":[200_000,context],"defaultLength":context});
    }
    if let Some(n) = catalog_rows::output(row) {
        e["maxOutputTokens"] = json!(n);
    }
    let efforts = catalog_rows::efforts(row);
    let mut levels = Vec::new();
    for level in &efforts {
        if level != "none" && !levels.contains(level) {
            levels.push(level.clone());
        }
    }
    if !levels.is_empty() {
        e["supportsReasoning"] = json!(true);
        let enabled: Vec<_> = levels.iter().filter(|l| *l != "disabled").collect();
        let default_effort = levels
            .iter()
            .find(|l| *l == "medium")
            .or_else(|| enabled.get(enabled.len() / 2).copied())
            .unwrap_or(&levels[0]);
        e["reasoning"] = json!({"supportedEfforts":levels,"canDisableThinking":efforts.iter().any(|x| x == "none"),"defaultEffort":default_effort});
    }
    Ok(e)
}

fn workbuddy_edit(
    home: &Path,
    addr: SocketAddr,
    model: &str,
    rows: &[Value],
    ai: bool,
) -> Result<Vec<FileState>, String> {
    let path = workbuddy_path(home, ai);
    safe_parent(home, &path)?;
    let before = read(&path)?;
    let raw = before.as_deref().unwrap_or("[]");
    let doc: Value = serde_json::from_str(raw).map_err(|_| "Expected a JSON object or array")?;
    if !doc.is_array() && !doc.is_object() {
        return Err("WorkBuddy models must be a JSON object or array".into());
    }
    let node = crate::mcp_client::jsonc::parse_document(raw).map_err(|_| IO)?;
    if super::lorca::has_duplicate_keys(raw) || !crate::clients::canonical_numbers(&node) {
        return Err("WorkBuddy models must have unique keys and lossless numbers".into());
    }
    let (mut list, object) = if let Some(list) = doc.as_array() {
        (list.clone(), None)
    } else {
        let mut object = doc.as_object().cloned().ok_or(IO)?;
        if object.get("models").is_some_and(|m| !m.is_array()) {
            return Err("WorkBuddy models must be an array".into());
        }
        (
            object
                .remove("models")
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default(),
            Some(object),
        )
    };
    if !rows.iter().any(|r| r["id"] == model) {
        return Err("Model unavailable for WorkBuddy; check magpie-rust models".into());
    }
    let mut ids = std::collections::HashSet::new();
    for row in rows {
        let id = catalog_rows::id(row).ok_or(IO)?;
        if !ids.insert(id)
            || list.iter().any(|e| {
                e.get("id")
                    .and_then(Value::as_str)
                    .is_some_and(|v| v.strip_prefix("custom-local:").unwrap_or(v) == id)
            })
        {
            return Err("Existing WorkBuddy model conflicts with the gateway catalog".into());
        }
        list.push(workbuddy_entry(row, id, addr, ai)?);
    }
    let out = if let Some(mut doc) = object {
        if let Some(existing) = doc.get("availableModels") {
            if !existing.is_array() {
                return Err("WorkBuddy availableModels must be an array".into());
            }
            // The native client treats an empty allow-list as an intentional choice.
            if !existing.as_array().is_some_and(Vec::is_empty) {
                let mut available = existing.as_array().cloned().unwrap_or_default();
                for row in rows {
                    let id = Value::from(catalog_rows::id(row).ok_or(IO)?);
                    if !available.iter().any(|v| v == &id) {
                        available.push(id);
                    }
                }
                doc.insert("availableModels".into(), Value::Array(available));
            }
        }
        doc.insert("models".into(), Value::Array(list));
        serde_json::to_string_pretty(&Value::Object(doc)).map_err(|_| IO)?
    } else {
        serde_json::to_string_pretty(&Value::Array(list)).map_err(|_| IO)?
    } + "\n";
    Ok(vec![FileState {
        path,
        before,
        applied: out,
    }])
}

fn rollback_workbuddy(f: &FileState, current: &Option<String>) -> Result<Option<String>, String> {
    let raw = current.as_deref().ok_or(IO)?;
    let node = crate::mcp_client::jsonc::parse_document(raw).map_err(|_| IO)?;
    if super::lorca::has_duplicate_keys(raw) || !crate::clients::canonical_numbers(&node) {
        return Err(IO.into());
    }
    let mut live: Value = serde_json::from_str(raw).map_err(|_| IO)?;
    let applied: Value = serde_json::from_str(&f.applied).map_err(|_| IO)?;
    let before: Value = f
        .before
        .as_deref()
        .map(serde_json::from_str)
        .transpose()
        .map_err(|_| IO)?
        .unwrap_or_else(|| json!([]));
    let original: std::collections::HashSet<&str> = before
        .as_array()
        .into_iter()
        .flatten()
        .chain(
            before
                .get("models")
                .and_then(Value::as_array)
                .into_iter()
                .flatten(),
        )
        .filter_map(|v| v.get("id").and_then(Value::as_str))
        .collect();
    let managed: std::collections::HashSet<&str> = applied
        .as_array()
        .into_iter()
        .flatten()
        .chain(
            applied
                .get("models")
                .and_then(Value::as_array)
                .into_iter()
                .flatten(),
        )
        .filter_map(|v| v.get("id").and_then(Value::as_str))
        .filter(|id| !original.contains(id))
        .collect();
    // WorkBuddy can encrypt apiKey or change the document shape on save.
    // An id alone does not establish ownership of a replacement entry.
    let list = if live.is_array() {
        live.as_array_mut()
    } else {
        live.get_mut("models").and_then(Value::as_array_mut)
    }
    .ok_or(IO)?;
    for id in &managed {
        let mut matching = list.iter().filter(|m| m["id"].as_str() == Some(*id));
        let entry = matching.next().ok_or(IO)?;
        let expected = applied
            .as_array()
            .or_else(|| applied["models"].as_array())
            .ok_or(IO)?
            .iter()
            .find(|m| m["id"].as_str() == Some(*id))
            .ok_or(IO)?;
        if matching.next().is_some()
            || entry["url"] != expected["url"]
            || entry["vendor"] != expected["vendor"]
        {
            return Err(IO.into());
        }
    }
    list.retain(|v| !v["id"].as_str().is_some_and(|id| managed.contains(id)));
    if let Some(v) = live.get_mut("availableModels") {
        let old = before.get("availableModels").and_then(Value::as_array);
        let added = applied.get("availableModels").and_then(Value::as_array);
        v.as_array_mut().ok_or(IO)?.retain(|v| {
            !v.as_str().is_some_and(|id| managed.contains(id))
                || old.is_some_and(|a| a.contains(v))
                || !added.is_some_and(|a| a.contains(v))
        });
    }
    if f.before.is_none()
        && ((live.as_array().is_some_and(Vec::is_empty))
            || live
                .get("models")
                .and_then(Value::as_array)
                .is_some_and(Vec::is_empty)
                && live.as_object().is_some_and(|o| o.len() == 1))
    {
        return Ok(None);
    }
    serde_json::to_string_pretty(&live)
        .map(|s| Some(s + "\n"))
        .map_err(|_| IO.into())
}

/// Rewrites only the managed WorkBuddy endpoint entries in an existing binding.
/// The state file is the ownership record, so an untracked models file is never
/// adopted by the client rewire command.
pub(crate) fn rewire_workbuddy(
    home: &Path,
    ai: bool,
    from: SocketAddr,
    to: SocketAddr,
    adopt_legacy: bool,
) -> Result<Option<(PathBuf, Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>)>, String> {
    let id = if ai { "workbuddy-ai" } else { "workbuddy" };
    let state_path = state_path(home, id);
    let state_raw = fs::read(&state_path).map_err(|_| IO)?;
    let state: State = serde_json::from_slice(&state_raw).map_err(|_| IO)?;
    valid_state(
        if ai {
            Adapter::WorkbuddyAi
        } else {
            Adapter::Workbuddy
        },
        home,
        &state,
    )?;
    match (state.registry_owner.as_deref(), registry_owner().as_deref()) {
        (Some(existing), Some(current)) if existing != current => return Ok(None),
        (Some(_), None) => return Ok(None),
        (None, _) if !adopt_legacy => return Err(
            "WorkBuddy binding has no verified registry ownership; use --adopt-legacy after review"
                .into(),
        ),
        _ => (),
    }
    if state.addr != from {
        eprintln!("wb addr {:?} != {:?}", state.addr, from);
        return Ok(None);
    }
    if state.files.len() != 1 {
        return Err("invalid WorkBuddy binding state".into());
    }
    let file = &state.files[0];
    let path = file.path.clone();
    let expected_path = workbuddy_path(home, ai);
    if path != expected_path {
        return Err("WorkBuddy binding points outside the selected home".into());
    }
    let applied = file.applied.clone();
    let before = file.before.as_deref();
    let old_doc: Value = serde_json::from_str(&applied).map_err(|_| IO)?;
    safe_parent(home, &path)?;
    let current = read(&path)?.ok_or(IO)?;
    let mut live: Value = serde_json::from_str(&current).map_err(|_| IO)?;
    let node = crate::mcp_client::jsonc::parse_document(&current).map_err(|_| IO)?;
    if super::lorca::has_duplicate_keys(&current) || !crate::clients::canonical_numbers(&node) {
        return Err("WorkBuddy configuration has duplicate keys or lossy numbers".into());
    }
    let old_list = old_doc
        .as_array()
        .or_else(|| old_doc["models"].as_array())
        .ok_or(IO)?;
    let before_doc = before.and_then(|s| serde_json::from_str::<Value>(s).ok());
    let original: std::collections::HashSet<&str> = before_doc
        .as_ref()
        .and_then(|v| v.as_array().or_else(|| v["models"].as_array()))
        .into_iter()
        .flatten()
        .filter_map(|v| v["id"].as_str())
        .collect();
    let managed: Vec<(&str, &Value)> = old_list
        .iter()
        .filter_map(|v| v["id"].as_str().map(|id| (id, v)))
        .filter(|(id, _)| !original.contains(id))
        .collect();
    let managed_ids: std::collections::HashSet<&str> = managed.iter().map(|(id, _)| *id).collect();
    let list = if live.is_array() {
        live.as_array_mut().ok_or(IO)?
    } else {
        live.get_mut("models")
            .and_then(Value::as_array_mut)
            .ok_or(IO)?
    };
    for (id, expected) in managed {
        let mut entries: Vec<_> = list
            .iter_mut()
            .filter(|v| v["id"].as_str() == Some(id))
            .collect();
        if entries.len() != 1
            || entries[0]["vendor"] != expected["vendor"]
            || entries[0]["url"] != expected["url"]
        {
            return Err("WorkBuddy configuration changed since connect".into());
        }
        let old_url = expected["url"].as_str().ok_or(IO)?;
        let new_url = old_url.replace(
            &format!("127.0.0.1:{}", from.port()),
            &format!("127.0.0.1:{}", to.port()),
        );
        entries[0]["url"] = Value::String(new_url);
    }
    let next_text = serde_json::to_string_pretty(&live).map_err(|_| IO)? + "\n";
    let mut next_state = state;
    next_state.addr = to;
    next_state.registry_owner = registry_owner();
    let mut applied_doc: Value = serde_json::from_str(&applied).map_err(|_| IO)?;
    let managed_urls = if applied_doc.is_array() {
        applied_doc.as_array_mut().ok_or(IO)?
    } else {
        applied_doc
            .get_mut("models")
            .and_then(Value::as_array_mut)
            .ok_or(IO)?
    };
    for entry in managed_urls {
        if managed_ids.contains(entry["id"].as_str().unwrap_or_default())
            && let Some(url) = entry["url"].as_str()
        {
            if let Ok(parsed) = reqwest::Url::parse(url) {
                if parsed
                    .host_str()
                    .and_then(|h| h.parse::<std::net::IpAddr>().ok())
                    .is_some_and(|ip| ip.is_loopback())
                    && parsed.port() == Some(from.port())
                {
                    let new_url =
                        url.replacen(&format!("http://{from}"), &format!("http://{to}"), 1);
                    entry["url"] = Value::String(new_url);
                }
            }
        }
    }
    next_state.files[0].applied =
        serde_json::to_string_pretty(&applied_doc).map_err(|_| IO)? + "\n";
    let next_state_raw = serde_json::to_vec(&next_state).map_err(|_| IO)?;
    Ok(Some((
        path,
        current.into_bytes(),
        next_text.into_bytes(),
        state_raw,
        next_state_raw,
    )))
}

fn cow_edit(
    home: &Path,
    addr: SocketAddr,
    model: &str,
    rows: &[Value],
) -> Result<Vec<FileState>, String> {
    let (ide, settings) = cow_paths(home);
    let (old_store, mut d) = parse(&settings)?;
    let (old_ide, mut i) = parse(&ide)?;
    rows.iter()
        .find(|r| r["id"] == model)
        .ok_or("Model unavailable for Cowork; check magpie-rust models")?;
    let models = if d.get("customModels").is_some_and(|v| !v.is_array()) {
        return Err("Cowork customModels must be an array".into());
    } else {
        d["customModels"].as_array().cloned().unwrap_or_default()
    };
    let mut out = models;
    if out.iter().any(|v| v["providerId"] == "magpie") {
        return Err("Cowork already has Magpie models".into());
    }
    for r in rows {
        let id = catalog_rows::id(r).ok_or(IO)?;
        if out.iter().any(|v| {
            v["id"] == format!("magpie:{id}") || v["model"] == id || v["displayName"] == id
        }) {
            return Err("Existing Cowork model conflicts with the gateway catalog".into());
        }
        let mut entry = json!({"id":format!("magpie:{id}"),"model":id,"providerId":"magpie","displayName":id,"authType":"openai","roles":["model"],"wireApi":"chat","contextLength":row_context(r).unwrap_or(8192),"supportsMultimodal":catalog_rows::images(r)});
        let mut levels = catalog_rows::efforts(r);
        let mut seen = std::collections::HashSet::new();
        levels.retain(|l| !l.is_empty() && seen.insert(l.clone()));
        if let Some(first) = levels.first() {
            let default = [
                r["default_reasoning_level"].as_str().unwrap_or(""),
                "medium",
                "high",
            ]
            .into_iter()
            .find(|x| levels.iter().any(|v| v == x))
            .unwrap_or_else(|| levels.iter().rev().find(|v| *v != "none").unwrap_or(first));
            entry["extras"] = json!({"thinkingEfforts":{"default":default,"options":levels}});
        }
        out.push(entry);
    }
    d["customModels"] = Value::Array(out);
    let providers = if d.get("customModelProviders").is_some_and(|v| !v.is_array()) {
        return Err("Cowork customModelProviders must be an array".into());
    } else {
        d["customModelProviders"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    };
    let mut providers = providers;
    let p = json!({"id":"magpie","name":"magpie","baseUrl":format!("http://{addr}/agent/cowork/v1"),"apiKey":"magpie-cowork","authType":"openai"});
    if providers.iter().any(|x| x["id"] == "magpie") {
        return Err("Cowork already has a Magpie provider".into());
    }
    providers.push(p);
    d["customModelProviders"] = Value::Array(providers);
    i["defaultChatModelTitle"] = json!(model);
    Ok(vec![
        FileState {
            path: settings,
            before: old_store,
            applied: pretty(&d)?,
        },
        FileState {
            path: ide,
            before: old_ide,
            applied: pretty(&i)?,
        },
    ])
}
fn junie_edit(
    home: &Path,
    addr: SocketAddr,
    model: &str,
    rows: &[Value],
) -> Result<Vec<FileState>, String> {
    let (conn, set, cfg, dir) = junie_paths(home);
    let (old_set, mut s) = parse(&set)?;
    let (old_cfg, mut c) = parse(&cfg)?;
    rows.iter()
        .find(|r| r["id"] == model)
        .ok_or("Model unavailable for Junie; check magpie-rust models")?;
    let mut files = Vec::new();
    if read(&conn)?.is_some() {
        return Err("Junie already has a Magpie connection".into());
    }
    let base = format!("http://{addr}/agent/junie/v1");
    let cr = json!({"id":model,"baseUrl":format!("{base}/chat/completions"),"apiType":"OpenAICompletion","apiKey":"magpie-junie"});
    let mut loc = if c.get("model-locations").is_some_and(|v| !v.is_array()) {
        return Err("Junie model-locations must be an array".into());
    } else {
        c["model-locations"].as_array().cloned().unwrap_or_default()
    };
    let ds = dir.display().to_string();
    if !loc.iter().any(|x| x.as_str() == Some(&ds)) {
        loc.push(json!(ds));
    }
    c["model-locations"] = Value::Array(loc);
    let selected_id = format!("custom:magpie-{}", digest_id(model));
    s["modelForLaunch"] = json!(selected_id);
    s["onboardingDefaultModelChosen"] = json!("true");
    s.as_object_mut().ok_or(IO)?.remove("providerForLaunch");
    s.as_object_mut().ok_or(IO)?.remove("mixForLaunch");
    for field in ["ecoModePerModel", "acpEcoModePerModel"] {
        let mut prefs = match s.get(field) {
            None => json!({}),
            Some(v) => serde_json::from_str::<Value>(v.as_str().ok_or(IO)?).map_err(|_| IO)?,
        };
        for row in rows {
            let id = catalog_rows::id(row).ok_or(IO)?;
            prefs
                .as_object_mut()
                .ok_or(IO)?
                .entry(format!("custom:magpie-{}", digest_id(id)))
                .or_insert(json!("on"));
        }
        s[field] = json!(prefs.to_string());
    }
    for r in rows {
        let id = r["id"].as_str().ok_or(IO)?;
        let profile_id = format!("magpie-{}", digest_id(id));
        let p = dir.join(format!("{profile_id}.json"));
        let label = r["magpie_label"]
            .as_str()
            .filter(|v| !v.is_empty())
            .or_else(|| catalog_rows::name(r))
            .unwrap_or(id);
        let mut profile = json!({"id":id,"baseUrl":format!("{base}/chat/completions"),"apiType":"OpenAICompletion","apiKey":"magpie-junie","displayName":format!("{label} · Magpie"),"providerName":"Magpie"});
        if let Some(n) = row_context(r) {
            profile["maxContextLength"] = json!(n);
        }
        if read(&p)?.is_some() {
            return Err("Junie already has a matching profile".into());
        }
        files.push(FileState {
            path: p,
            before: None,
            applied: pretty(&profile)?,
        });
    }
    files.extend([
        FileState {
            path: conn,
            before: None,
            applied: pretty(&cr)?,
        },
        FileState {
            path: cfg,
            before: old_cfg,
            applied: pretty(&c)?,
        },
        FileState {
            path: set,
            before: old_set,
            applied: pretty(&s)?,
        },
    ]);
    Ok(files)
}

// A client may save unrelated preferences after connecting. Only undo
// fields that still match the adapter, and keep untouched user text.
fn rollback_text(
    home: &Path,
    f: &FileState,
    current: &Option<String>,
) -> Result<Option<String>, String> {
    use crate::mcp_client::jsonc;
    if current.as_ref() == Some(&f.applied) || *current == f.before {
        return Ok(f.before.clone());
    }
    if f.path == workbuddy_path(home, false) || f.path == workbuddy_path(home, true) {
        return rollback_workbuddy(f, current);
    }
    let (ide, store) = cow_paths(home);
    let (_, settings, config, _) = junie_paths(home);
    let fields: &[&str] = if f.path == ide {
        &["defaultChatModelTitle"]
    } else if f.path == store {
        &["customModels", "customModelProviders"]
    } else if f.path == config {
        &["model-locations"]
    } else if f.path == settings {
        &[
            "modelForLaunch",
            "onboardingDefaultModelChosen",
            "providerForLaunch",
            "mixForLaunch",
            "ecoModePerModel",
            "acpEcoModePerModel",
        ]
    } else {
        return Err(IO.into());
    };
    let mut raw = current.clone().ok_or(IO)?;
    let old: Value = serde_json::from_str(f.before.as_deref().unwrap_or("{}")).map_err(|_| IO)?;
    let installed: Value = serde_json::from_str(&f.applied).map_err(|_| IO)?;
    let live: Value = serde_json::from_str(&raw).map_err(|_| IO)?;
    if !live.is_object() || super::lorca::has_duplicate_keys(&raw) {
        return Err(IO.into());
    }
    for &key in fields {
        if installed.get(key) != live.get(key) {
            return Err(IO.into());
        }
        if let Some(value) = old.get(key) {
            raw = jsonc::set_path(&raw, &[key], value).map_err(|_| IO)?
        } else if installed.get(key).is_some() {
            raw = jsonc::remove_path_keeping_depth(&raw, &[key], 0)
                .map_err(|_| IO)?
                .ok_or(IO)?
        }
    }
    let result: Value = serde_json::from_str(&raw).map_err(|_| IO)?;
    if f.before.is_none() && result == json!({}) {
        return Ok(None);
    }
    Ok(Some(raw))
}

fn restore(home: &Path, id: &str, state: &State) -> Result<(), String> {
    let mut plan = Vec::new();
    for f in &state.files {
        let current = read(&f.path)?;
        if current == f.before {
            plan.push(f.clone());
            continue;
        }
        let before = rollback_text(home, f, &current).map_err(
            |_| "Client configuration changed. Review the managed files before disconnecting",
        )?;
        plan.push(FileState {
            path: f.path.clone(),
            before,
            applied: current.ok_or(IO)?,
        });
    }
    // Keep both sides of the current operation recoverable after interruption.
    let updated = State {
        files: plan,
        addr: state.addr,
        model: state.model.clone(),
        catalog: state.catalog.clone(),
        registry_owner: state.registry_owner.clone(),
    };
    if updated.files != state.files {
        let raw = serde_json::to_vec(&updated).map_err(|_| IO)?;
        if raw.len() as u64 > LIMIT * 20 {
            return Err(IO.into());
        }
        paths::write_atomic(&state_path(home, id), &raw, false, Some(0o600)).map_err(|_| IO)?;
    }
    for f in updated.files.iter().rev() {
        safe_parent(home, &f.path)?;
        if read(&f.path)? != f.before {
            write_config(&f.path, &Some(f.applied.clone()), f.before.as_deref())?
        }
    }
    fs::remove_file(state_path(home, id)).map_err(|_| IO.into())
}

pub(super) fn apply(
    kind: Adapter,
    action: Action,
    home: &Path,
    rows: &[Value],
) -> Result<Value, String> {
    let id = kind.state_id();
    let _lock = matches!(action, Action::Connect(_) | Action::Disconnect)
        .then(|| super::lock(home, id))
        .transpose()?;
    let existing = load_state(home, id)?;
    let catalog = digest_id(&serde_json::to_string(rows).map_err(|_| IO)?);
    let mut status = "unmanaged";
    if let Some(st) = &existing {
        valid_state(kind, home, st)?;
        status = if st.catalog == catalog {
            "configured"
        } else {
            "stale"
        };
        for f in &st.files {
            let current = read(&f.path)?;
            if current.as_ref() != Some(&f.applied) {
                if current != f.before && rollback_text(home, f, &current).is_ok() {
                    continue;
                }
                if current != f.before {
                    status = "conflict";
                    break;
                }
                status = "restore_pending";
            }
        }
    }
    let preview = matches!(action, Action::Preview(_));
    match action {
        Action::Status => Ok(json!({"state":status,"agent":id})),
        Action::Disconnect => {
            if let Some(st) = existing {
                restore(home, id, &st)?;
            }
            Ok(json!({"state":"disconnected","agent":id}))
        }
        Action::Preview(t) | Action::Connect(t) => {
            let addr = super::binding_address(&t)?;
            let model = if kind.built_in_catalog() {
                rows.first()
                    .and_then(catalog_rows::id)
                    .ok_or("WorkBuddy catalog is empty")?
                    .to_owned()
            } else {
                t.model.ok_or(IO)?
            };
            if let Some(st) = existing {
                if status == "configured" && st.addr == addr && st.model == model {
                    return Ok(json!({"state":status,"changed":false}));
                }
                return Err("Disconnect the current binding before changing the catalog".into());
            }
            let files = if matches!(kind, Adapter::Cowork) {
                cow_edit(home, addr, &model, rows)?
            } else if matches!(kind, Adapter::Workbuddy | Adapter::WorkbuddyAi) {
                workbuddy_edit(
                    home,
                    addr,
                    &model,
                    rows,
                    matches!(kind, Adapter::WorkbuddyAi),
                )?
            } else {
                safe_parent(home, &junie_paths(home).3.join("profile.json"))?;
                junie_edit(home, addr, &model, rows)?
            };
            let st = State {
                files,
                addr,
                model,
                catalog,
                registry_owner: registry_owner(),
            };
            valid_state(kind, home, &st)?;
            if !preview {
                save_state(home, id, &st)?;
                for f in &st.files {
                    if let Err(e) = safe_parent(home, &f.path)
                        .and_then(|()| write_config(&f.path, &f.before, Some(&f.applied)))
                    {
                        restore(home, id, &st).map_err(
                            |_| "Partial write. Review files and run disconnect to recover",
                        )?;
                        return Err(e);
                    }
                }
            }
            Ok(
                json!({"state":if preview{"preview"}else{"configured"},"agent":id,"models":rows.len(),"model":st.model,"files":st.files.len(),"baseUrl":format!("http://{addr}/agent/{id}/v1")}),
            )
        }
    }
}

#[cfg(test)]
mod workbuddy_tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr};
    use tempfile::tempdir;

    fn row(id: &str) -> Value {
        json!({"id":id,"display_name":"Model","context_window":300000,
            "max_output_tokens":4096,"modalities":{"input":["text","image"]},
            "reasoning_levels":["low","high"]})
    }

    #[test]
    fn workbuddy_preserves_list_models_and_emits_capabilities() {
        let h = tempdir().unwrap();
        let p = h.path().join(".workbuddy/models.json");
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(
            &p,
            r#"[{"id":"user/model","vendor":"Custom","apiKey":"keep"}]"#,
        )
        .unwrap();
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8787);
        let files = workbuddy_edit(
            h.path(),
            addr,
            "provider/model",
            &[row("provider/model")],
            false,
        )
        .unwrap();
        let out: Value = serde_json::from_str(&files[0].applied).unwrap();
        assert_eq!(out[0]["id"], "user/model");
        assert_eq!(out[1]["supportsToolCall"], true);
        assert_eq!(out[1]["contextWindow"]["defaultLength"], 300000);
        assert_eq!(out[1]["reasoning"]["supportedEfforts"][0], "low");
        assert_eq!(out[1]["reasoning"]["defaultEffort"], "high");
    }

    #[test]
    fn workbuddy_rejects_invalid_shapes_and_duplicate_keys() {
        let h = tempdir().unwrap();
        let p = h.path().join(".workbuddy/models.json");
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8787);
        for raw in ["null", r#"{"models":{}}"#, r#"{"models":[],"models":[]}"#] {
            fs::write(&p, raw).unwrap();
            assert!(
                workbuddy_edit(
                    h.path(),
                    addr,
                    "provider/model",
                    &[row("provider/model")],
                    false
                )
                .is_err()
            );
        }
    }

    #[test]
    fn workbuddy_empty_allow_list_stays_empty_and_rollback_keeps_user_model() {
        let h = tempdir().unwrap();
        let p = h.path().join(".workbuddy/models.json");
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(
            &p,
            r#"{"models":[{"id":"user/model","vendor":"magpie"}],"availableModels":[]}"#,
        )
        .unwrap();
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8787);
        let files = workbuddy_edit(
            h.path(),
            addr,
            "provider/model",
            &[row("provider/model")],
            false,
        )
        .unwrap();
        let out: Value = serde_json::from_str(&files[0].applied).unwrap();
        assert!(out["availableModels"].as_array().unwrap().is_empty());
        let mut changed: Value = serde_json::from_str(&files[0].applied).unwrap();
        changed["models"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"user/new"}));
        let rolled = rollback_workbuddy(&files[0], &Some(serde_json::to_string(&changed).unwrap()))
            .unwrap()
            .unwrap();
        let restored: Value = serde_json::from_str(&rolled).unwrap();
        assert_eq!(
            restored["models"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|v| v["id"].as_str())
                .collect::<Vec<_>>(),
            vec!["user/model", "user/new"]
        );
    }

    #[test]
    fn workbuddy_preserves_object_shape_and_available_models() {
        let h = tempdir().unwrap();
        let p = h.path().join(".workbuddy-ai/models.json");
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(
            &p,
            r#"{"models":[{"id":"user/model"}],"availableModels":["user/model"]}"#,
        )
        .unwrap();
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8787);
        let files = workbuddy_edit(
            h.path(),
            addr,
            "provider/model",
            &[row("provider/model")],
            true,
        )
        .unwrap();
        let out: Value = serde_json::from_str(&files[0].applied).unwrap();
        assert!(out["models"].is_array());
        assert_eq!(out["availableModels"].as_array().unwrap().len(), 2);
        assert_eq!(out["models"][0]["id"], "user/model");
    }
}
