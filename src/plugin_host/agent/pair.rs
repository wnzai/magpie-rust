//! PiG and Pine keep the provider catalog and the startup model in separate files.
//! Journal both revisions before writing either file. A retry can roll back an
//! interrupted transaction without mistaking a later user edit for our own.
use super::{
    Action, Adapter, IO, LIMIT, catalog_rows as rows, json_keys, lock, ordered, read, write_config,
};
use crate::paths;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
};

/// PiG 0.9.6 resolves the agent directory before opening either file.
/// Refuse shared Pi state, relative overrides and paths outside the chosen home.
pub(super) fn pig_path(home: &Path) -> Result<PathBuf, String> {
    if std::env::var_os("PIG_USE_PI_DIRS").is_some_and(|v| v == "1") {
        return Err(
            "PiG is sharing Pi settings. Use a separate PiG directory before connecting.".into(),
        );
    }
    let get = |k: &str| {
        std::env::var_os(k)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let dir = get("PIG_CODING_AGENT_DIR")
        .or_else(|| get("PIG_HOME").map(|p| p.join("agent")))
        .or_else(|| get("XDG_CONFIG_HOME").map(|p| p.join("pig/agent")))
        .unwrap_or_else(|| home.join(".pig/agent"));
    let dir = if let Ok(tail) = dir.strip_prefix("~") {
        std::env::home_dir().ok_or(IO)?.join(tail)
    } else {
        dir
    };
    let tail = dir
        .strip_prefix(home)
        .map_err(|_| "PiG configuration must be inside the selected home")?;
    if tail.as_os_str().is_empty() {
        return Err(IO.into());
    }
    let mut parent = home.to_owned();
    for component in tail.components() {
        let std::path::Component::Normal(part) = component else {
            return Err(IO.into());
        };
        parent.push(part);
        match parent.symlink_metadata() {
            Ok(m) if m.is_dir() => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            _ => return Err(IO.into()),
        }
    }
    Ok(parent.join("models.json"))
}

pub(super) const MODELS: &[json_keys::Path] = &[&["providers", "magpie"]];
type Files = [Option<String>; 2];
type Paths = [PathBuf; 2];

fn keys(kind: Adapter) -> [&'static [json_keys::Path]; 2] {
    [
        MODELS,
        if matches!(kind, Adapter::Pig) {
            &[&["defaultProvider"], &["defaultModel"]]
        } else {
            &[&["defaults", "model"]]
        },
    ]
}
fn model_entry(row: &Value) -> Value {
    let id = rows::id(row).unwrap_or_default();
    let efforts = rows::efforts(row);
    let mut entry = json!({"id":id,"name":rows::name(row).unwrap_or(id),"input":if rows::images(row){json!(["text","image"])}else{json!(["text"])},"reasoning":!efforts.is_empty()});
    let context = rows::context(row);
    if let Some(n) = context {
        entry["contextWindow"] = json!(n);
    }
    if let Some(n) = rows::output(row) {
        entry["maxTokens"] = json!(n.min(context.unwrap_or(n)));
    }
    if !efforts.is_empty() {
        for level in ["off", "minimal", "low", "medium", "high", "xhigh", "max"] {
            let sent = if level == "off" { "none" } else { level };
            entry["thinkingLevelMap"][level] =
                json!(efforts.iter().any(|e| e == sent).then_some(sent));
        }
    }
    entry
}

fn values(kind: Adapter, addr: SocketAddr, model: &str, catalog: &[Value]) -> [Vec<Value>; 2] {
    let id = kind.package().id;
    let mut provider = json!({"name":"Magpie","api":"openai-responses","baseUrl":format!("http://{addr}/agent/{id}/v1"),"apiKey":format!("magpie-{id}"),"models":catalog.iter().map(model_entry).collect::<Vec<_>>()});
    let startup = if matches!(kind, Adapter::Pine) {
        provider["compat"] = json!({"supportsStrictMode":true});
        vec![json!(format!("magpie/{model}"))]
    } else {
        vec![json!("magpie"), json!(model)]
    };
    [vec![provider], startup]
}
fn validate(text: &str) -> Result<Value, String> {
    if text.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str::<Value>(text)
        .ok()
        .filter(Value::is_object)
        .ok_or_else(|| "Expected a plain JSON object for both configuration files".into())
}
fn edit(kind: Adapter, files: &Files, values: &[Vec<Value>; 2]) -> Result<Files, String> {
    let mut out = [None, None];
    for (i, paths) in keys(kind).iter().enumerate() {
        let text = files[i].as_deref().unwrap_or_default();
        let doc = validate(text)?;
        if i == 0 && doc["providers"].get("magpie").is_some() {
            return Err(
                "A magpie provider already exists. Choose a different name before connecting."
                    .into(),
            );
        }
        let applied = json_keys::edit(text, paths, &values[i])?;
        if applied.len() as u64 > LIMIT {
            return Err(IO.into());
        }
        out[i] = Some(applied);
    }
    Ok(out)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    original: Files,
    applied: Files,
    addr: SocketAddr,
    model: String,
}
impl Saved {
    fn restore(&self, kind: Adapter, current: &Files) -> Result<Files, String> {
        let mut restored = [None, None];
        for (i, paths) in keys(kind).iter().enumerate() {
            let text = current[i]
                .as_deref()
                .ok_or("A connected settings file is missing")?;
            validate(text)?;
            let applied = self.applied[i].as_deref().ok_or(IO)?;
            let original = self.original[i].as_deref().unwrap_or_default();
            let result = json_keys::restore(
                original,
                applied,
                &ordered::align(applied, text, paths),
                paths,
            )?;
            if result.len() as u64 > LIMIT {
                return Err(IO.into());
            }
            if !result.is_empty() || self.original[i].is_some() {
                restored[i] = Some(result);
            }
        }
        Ok(restored)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    before: Files,
    after: Files,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    path: PathBuf,
    agent: String,
    saved: Option<Saved>,
    pending: Option<Pending>,
}

fn save(path: &Path, journal: &Journal, new: bool) -> Result<(), String> {
    if journal.pending.is_none() && journal.saved.is_none() {
        return fs::remove_file(path).map_err(|_| IO.into());
    }
    let data = serde_json::to_vec(journal).map_err(|_| IO)?;
    if data.len() as u64 > LIMIT * 24 {
        return Err(IO.into());
    }
    paths::write_atomic(path, &data, new, Some(0o600)).map_err(|_| IO.into())
}

fn load_files(files: &Paths) -> Result<Files, String> {
    Ok([
        read(&files[0], LIMIT, false)?,
        read(&files[1], LIMIT, false)?,
    ])
}

fn rollback(files: &Paths, p: &Pending) -> Result<(), String> {
    let current = load_files(files)?;
    for (i, file) in current.iter().enumerate() {
        if *file != p.before[i] && *file != p.after[i] {
            return Err(
                "Settings changed during recovery. Review both files before retrying.".into(),
            );
        }
    }
    for i in (0..2).rev() {
        if current[i] != p.before[i] {
            write_config(&files[i], &current[i], p.before[i].as_deref())?;
        }
    }
    Ok(())
}

fn commit(
    files: &Paths,
    backup: &Path,
    mut journal: Journal,
    change: Pending,
    next: Option<Saved>,
) -> Result<(), String> {
    journal.pending = Some(change);
    save(backup, &journal, journal.saved.is_none())?;
    let p = journal.pending.as_ref().ok_or(IO)?;
    let mut written = [false; 2];
    let result = (|| {
        for (i, path) in files.iter().enumerate() {
            if p.before[i] != p.after[i] {
                write_config(path, &p.before[i], p.after[i].as_deref())?;
                written[i] = true;
            }
        }
        if load_files(files)? != p.after {
            return Err("Concurrent change to agent settings".into());
        }
        save(
            backup,
            &Journal {
                path: journal.path.clone(),
                agent: journal.agent.clone(),
                saved: next,
                pending: None,
            },
            false,
        )
    })();
    if result.is_err() {
        // The failed file may have been edited by its owner. Only undo
        // writes this process completed, with a fresh comparison on each.
        for i in (0..2).rev() {
            if written[i] {
                write_config(&files[i], &p.after[i], p.before[i].as_deref())?;
            }
        }
        journal.pending = None;
        save(backup, &journal, false)?;
    }
    result
}

pub(super) fn apply(
    kind: Adapter,
    action: Action,
    home: &Path,
    path: &Path,
    catalog: &[Value],
) -> Result<Value, String> {
    let id = kind.package().id;
    let files = [
        path.to_owned(),
        path.with_file_name(if matches!(kind, Adapter::Pig) {
            "settings.json"
        } else {
            "pine.json"
        }),
    ];
    let backup = home.join(format!(".magpie-rust-{id}.restore.json"));
    let writes = matches!(action, Action::Connect(_) | Action::Disconnect);
    let _guard = writes.then(|| lock(home, id)).transpose()?;
    let mut journal = match read(&backup, LIMIT * 24, true)? {
        Some(raw) => serde_json::from_str::<Journal>(&raw).map_err(|_| IO)?,
        None => Journal {
            path: path.to_owned(),
            agent: id.into(),
            saved: None,
            pending: None,
        },
    };
    if journal.path != path {
        return Err(
            "Configuration path changed. Restore the original directory override before retrying."
                .into(),
        );
    }
    if journal.agent != id {
        return Err(IO.into());
    }
    if let Some(p) = journal.pending.take() {
        if !writes {
            return Ok(
                json!({"state":"interrupted","agent":id,"next":"Retry connect or disconnect to recover both files"}),
            );
        }
        rollback(&files, &p)?;
        save(&backup, &journal, false)?;
    }
    let current = load_files(&files)?;
    let clean = match &journal.saved {
        Some(saved) => match saved.restore(kind, &current) {
            Ok(pair) => pair,
            Err(_) if matches!(action, Action::Status) => {
                return Ok(json!({"state":"conflict","agent":id}));
            }
            Err(err) => return Err(err),
        },
        None => current.clone(),
    };
    match action {
        Action::Status => {
            let Some(saved) = journal.saved else {
                return Ok(json!({"state":"unmanaged","agent":id}));
            };
            let addr = match crate::background::detect_active_gateway_listen() {
                crate::background::ActiveGatewayListen::Single(a) if a.ip().is_loopback() => a,
                _ => saved.addr,
            };
            let stale = rows::find(catalog, &saved.model).is_none()
                || edit(
                    kind,
                    &saved.original,
                    &values(kind, addr, &saved.model, catalog),
                )? != saved.applied;
            Ok(
                json!({"agent":id,"model":saved.model,"state":if stale{"stale"}else{"configured"},"refresh_required":stale}),
            )
        }
        Action::Disconnect => {
            if journal.saved.is_none() {
                return Ok(json!({"state":"unmanaged"}));
            }
            commit(
                &files,
                &backup,
                journal,
                Pending {
                    before: current,
                    after: clean,
                },
                None,
            )?;
            Ok(json!({"state":"disconnected","agent":id}))
        }
        Action::Preview(_) | Action::Connect(_) => {
            let preview = matches!(action, Action::Preview(_));
            let (Action::Preview(target) | Action::Connect(target)) = action else {
                unreachable!()
            };
            let addr = super::binding_address(&target)?;
            let model = target.model.ok_or(IO)?;
            if rows::find(catalog, &model).is_none() {
                return Err("Model not available for this client".into());
            }
            let vals = values(kind, addr, &model, catalog);
            let after = edit(kind, &clean, &vals)?;
            let original = journal
                .saved
                .as_ref()
                .map_or_else(|| current.clone(), |s| s.original.clone());
            let applied = edit(kind, &original, &vals)?;
            let next = Saved {
                original,
                applied,
                addr,
                model: model.clone(),
            };
            if next.restore(kind, &after)? != clean {
                return Err("Agent refresh would change unrelated settings".into());
            }
            let changed = after != current;
            if !preview && changed {
                commit(
                    &files,
                    &backup,
                    journal,
                    Pending {
                        before: current,
                        after,
                    },
                    Some(next),
                )?;
            }
            Ok(
                json!({"agent":id,"state":if preview{"preview"}else{"configured"},"model":model,"changed":changed,"files":files,"restart":"Restart the agent and open a new session"}),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn transaction() -> Pending {
        Pending {
            before: [Some("old".into()), None],
            after: [Some("new".into()), Some("setting".into())],
        }
    }

    #[test]
    fn second_write_race_rolls_back_first_and_preserves_foreign_edit() {
        let home = tempfile::tempdir().unwrap();
        let files = ["models.json", "settings.json"].map(|s| home.path().join(s));
        let backup = home.path().join("backup");
        fs::write(&files[0], "old").unwrap();
        fs::write(&files[1], "user").unwrap();
        let journal = Journal {
            path: files[0].clone(),
            agent: "pig".into(),
            saved: None,
            pending: None,
        };
        let err = commit(&files, &backup, journal, transaction(), None).unwrap_err();
        assert!(err.contains("changed during"));
        assert_eq!(
            load_files(&files).unwrap(),
            [Some("old".into()), Some("user".into())]
        );
        assert!(!backup.exists());
    }

    #[test]
    fn interrupted_write_is_read_only_until_retry_and_never_clobbers_a_third_state() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        let path = root.join("models.json");
        let other = root.join("settings.json");
        let backup = root.join(".magpie-rust-pig.restore.json");
        fs::write(&path, "new").unwrap();
        save(
            &backup,
            &Journal {
                path: path.clone(),
                agent: "pig".into(),
                saved: None,
                pending: Some(transaction()),
            },
            true,
        )
        .unwrap();
        let run = |action| apply(Adapter::Pig, action, root, &path, &[]);
        assert_eq!(run(Action::Status).unwrap()["state"], "interrupted");
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        fs::write(&other, "user").unwrap();
        assert!(run(Action::Disconnect).is_err());
        assert!(backup.exists());
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        fs::write(&other, "setting").unwrap();
        run(Action::Disconnect).unwrap();
        assert!(!backup.exists() && !other.exists());
        assert_eq!(fs::read_to_string(&path).unwrap(), "old");
    }
}
