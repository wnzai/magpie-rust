//! zycode 0.2.0. Apply the companion's intent directly, without a link file or
//! background writer. Only the owned placeholder may enter the env journal.
use super::{
    Action, IO, LIMIT, catalog_rows,
    freefall_toml::{check_key_notes, denormalize, normalize, notes, set_value},
    lock, read, write_config,
};
use crate::paths;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::ErrorKind,
    net::SocketAddr,
    path::{Component, Path, PathBuf},
};
use toml_edit::{DocumentMut, Item, Table};

const KEY: &str = "MAGPIE_ZYCODE_API_KEY";
const LINE: &str = "MAGPIE_ZYCODE_API_KEY=magpie-zycode";
const KEYS: [&str; 4] = ["provider", "id", "base_url", "api_key_env"];
const BAD: &str = "Use a plain [model] table with single-line string settings in agent.toml";
const CONFLICT: &str =
    "zycode managed settings changed. Review agent.toml and local.env before retrying";
const LEGACY: &str =
    "An existing Magpie bridge controls zycode. Disconnect it in the original app first";
type Files = [Option<String>; 2];

fn exists(p: &Path) -> Result<bool, String> {
    match p.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(_) => Err(IO.into()),
    }
}
fn selected_home(home: &Path) -> Result<PathBuf, String> {
    let mut selected = None;
    for key in ["ZYCODE_HOME", "PI_HOME"] {
        let Some(raw) = std::env::var_os(key) else {
            continue;
        };
        let raw = raw.to_str().ok_or(IO)?;
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        selected = Some(if raw.starts_with("~/") || raw.starts_with("~\\") {
            home.join(raw[2..].replace('\\', "/"))
        } else {
            PathBuf::from(raw)
        });
        break;
    }
    let new = home.join(".zycode");
    let chosen = match selected {
        Some(p) => p,
        None if exists(&new)? => new,
        None => home.join(".pi-python"),
    };
    let tail = chosen.strip_prefix(home).map_err(
        |_| "ZYCODE_HOME and PI_HOME must be absolute directories inside the selected home",
    )?;
    if tail.as_os_str().is_empty() {
        return Err(IO.into());
    }
    let mut cur = home.to_owned();
    for part in tail.components() {
        let Component::Normal(p) = part else {
            return Err(IO.into());
        };
        cur.push(p);
        if !cur.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err("Start zycode once and use an existing directory without symlinks".into());
        }
    }
    Ok(cur)
}

fn parse(text: &str) -> Result<DocumentMut, String> {
    let doc = text.parse::<DocumentMut>().map_err(|_| BAD)?;
    if let Some(item) = doc.get("model") {
        let table = item.as_table().ok_or(BAD)?;
        if table.is_implicit()
            || table.is_dotted()
            || table
                .iter()
                .any(|(_, i)| i.is_table_like() || i.is_array_of_tables())
        {
            return Err(BAD.into());
        }
        for k in KEYS {
            if table
                .get(k)
                .is_some_and(|i| !i.is_str() || i.to_string().contains('\n'))
            {
                return Err(BAD.into());
            }
        }
    }
    Ok(doc)
}
fn edit(src: &str, model: &str, addr: SocketAddr) -> Result<String, String> {
    let (mut text, eol) = normalize(src)?;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n')
    }
    let mut doc = parse(&text)?;
    if doc.to_string() != text {
        return Err(BAD.into());
    }
    let table = doc
        .entry("model")
        .or_insert(Item::Table(Table::new()))
        .as_table_mut()
        .ok_or(BAD)?;
    if table.get("api_key_env").and_then(Item::as_str) == Some(KEY) {
        return Err(LEGACY.into());
    }
    let url = format!("http://{addr}/agent/zycode/v1");
    for (k, v) in KEYS.into_iter().zip(["openai", model, &url, KEY]) {
        set_value(table, k, v)
    }
    Ok(denormalize(doc.to_string(), eol))
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    original: Option<String>,
    model: String,
    addr: SocketAddr,
    env_created: bool,
    env_hash: Option<String>,
    env_tail: bool,
}
fn digest(file: &Option<String>) -> Option<String> {
    file.as_ref()
        .map(|s| format!("{:x}", Sha256::digest(s.as_bytes())))
}
fn marker(text: &str) -> Result<Option<(usize, usize)>, String> {
    let mut pos = 0;
    let mut found = None;
    for line in text.split_inclusive('\n') {
        let bare = line.trim_end_matches(['\r', '\n']);
        let s = bare.trim().trim_start_matches('\u{feff}');
        let name = s
            .strip_prefix("export ")
            .unwrap_or(s)
            .split('=')
            .next()
            .unwrap_or("")
            .trim();
        if name == KEY {
            if found.is_some() || bare != LINE {
                return Err(CONFLICT.into());
            }
            found = Some((pos, pos + line.len()));
        } else if matches!(name, "MAGPIE_ZYCODE_MODEL" | "MAGPIE_ZYCODE_BASE_URL") {
            return Err(LEGACY.into());
        }
        pos += line.len();
    }
    Ok(found)
}
fn add_env(text: &str) -> Result<String, String> {
    if marker(text)?.is_some() {
        return Err(LEGACY.into());
    }
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let gap = if text.is_empty() || text.ends_with('\n') {
        ""
    } else {
        nl
    };
    Ok(format!("{text}{gap}{LINE}{nl}"))
}
impl Saved {
    fn clean(&self, current: &Files) -> Result<Files, String> {
        let original = self.original.as_deref().unwrap_or_default();
        let applied = edit(original, &self.model, self.addr)?;
        let now = current[0].as_deref().ok_or(CONFLICT)?;
        let toml = if now == applied {
            self.original.clone()
        } else {
            let old = parse(&normalize(original)?.0)?;
            let expected = parse(&normalize(&applied)?.0)?;
            let (mut raw, eol) = normalize(now)?;
            let open = !raw.ends_with('\n');
            if open {
                raw.push('\n')
            }
            let mut doc = parse(&raw)?;
            let want = expected["model"].as_table().ok_or(IO)?;
            let table = doc
                .get_mut("model")
                .and_then(Item::as_table_mut)
                .ok_or(CONFLICT)?;
            for k in KEYS {
                if table.get(k).map(ToString::to_string) != want.get(k).map(ToString::to_string) {
                    return Err(CONFLICT.into());
                }
                if let Some(prior) = old.get("model").and_then(|t| t.get(k)) {
                    table[k] = prior.clone()
                } else {
                    check_key_notes(table, want, k)?;
                    table.remove(k);
                }
            }
            if !old.contains_key("model") && table.is_empty() {
                if notes(table.decor()) != notes(want.decor()) {
                    return Err(CONFLICT.into());
                }
                doc.remove("model");
            }
            let mut result = doc.to_string();
            if open && result.ends_with('\n') {
                result.pop();
            }
            let result = denormalize(result, eol);
            if result.is_empty() && self.original.is_none() {
                None
            } else {
                Some(result)
            }
        };
        let env = current[1].as_deref().ok_or(CONFLICT)?;
        let (i, j) = marker(env)?.ok_or(CONFLICT)?;
        let mut result = env.to_owned();
        result.replace_range(i..j, "");
        if self.env_tail && j == env.len() && result.ends_with('\n') {
            let mut no_gap = result.clone();
            no_gap.pop();
            if no_gap.ends_with('\r') {
                no_gap.pop();
            }
            let candidate = Some(no_gap);
            if digest(&candidate) == self.env_hash {
                return Ok([toml, candidate]);
            }
        }
        Ok([
            toml,
            if result.is_empty() && self.env_created {
                None
            } else {
                Some(result)
            },
        ])
    }
}

// A pending transaction can only add or remove our known line. Hash both
// revisions and keep only the changed text, never other local.env contents.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    toml: Option<String>,
    next_toml: Option<String>,
    env_before: Option<String>,
    env_after: Option<String>,
    offset: usize,
    removed: String,
    inserted: String,
}
impl Pending {
    fn plan(before: &Files, after: &Files) -> Result<Self, String> {
        let a = before[1].as_deref().unwrap_or_default();
        let b = after[1].as_deref().unwrap_or_default();
        let (offset, removed, inserted) = if a == b {
            (0, "", "")
        } else if let Some(extra) = b.strip_prefix(a) {
            (a.len(), "", extra)
        } else {
            let (mut start, end) = marker(a)?.ok_or(CONFLICT)?;
            if b.len() < start {
                start = b.len()
            }
            (start, &a[start..end], "")
        };
        let plan = Self {
            toml: before[0].clone(),
            next_toml: after[0].clone(),
            env_before: digest(&before[1]),
            env_after: digest(&after[1]),
            offset,
            removed: removed.to_owned(),
            inserted: inserted.to_owned(),
        };
        if plan.undo(after)? != *before {
            return Err(IO.into());
        }
        Ok(plan)
    }
    fn undo(&self, now: &Files) -> Result<Files, String> {
        if now[0] != self.toml && now[0] != self.next_toml {
            return Err(CONFLICT.into());
        }
        let mut env = now[1].clone();
        if digest(&env) != self.env_before {
            if digest(&env) != self.env_after {
                return Err(CONFLICT.into());
            }
            let mut text = env.unwrap_or_default();
            let end = self.offset.checked_add(self.inserted.len()).ok_or(IO)?;
            if text.get(self.offset..end) != Some(&self.inserted) {
                return Err(IO.into());
            }
            text.replace_range(self.offset..end, &self.removed);
            env = self.env_before.as_ref().map(|_| text);
            if digest(&env) != self.env_before {
                return Err(IO.into());
            }
        }
        Ok([self.toml.clone(), env])
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    dir: PathBuf,
    saved: Option<Saved>,
    pending: Option<Pending>,
}
fn save(p: &Path, j: &Journal, new: bool) -> Result<(), String> {
    if j.pending.is_none() && j.saved.is_none() {
        return fs::remove_file(p).map_err(|_| IO.into());
    }
    let data = serde_json::to_vec(j).map_err(|_| IO)?;
    if data.len() as u64 > LIMIT * 20 {
        return Err(IO.into());
    }
    paths::write_atomic(p, &data, new, Some(0o600)).map_err(|_| IO.into())
}
fn load(dir: &Path) -> Result<Files, String> {
    Ok([
        read(&dir.join("agent.toml"), LIMIT, false)?,
        read(&dir.join("local.env"), LIMIT, false)?,
    ])
}
fn write(dir: &Path, before: &Files, after: &Files) -> Result<(), String> {
    for (i, file) in [(1, "local.env"), (0, "agent.toml")] {
        if before[i] != after[i] {
            write_config(&dir.join(file), &before[i], after[i].as_deref())?
        }
    }
    if load(dir)? != *after {
        return Err(CONFLICT.into());
    }
    Ok(())
}
fn recover(path: &Path, j: &mut Journal) -> Result<(), String> {
    let now = load(&j.dir)?;
    let before = j.pending.as_ref().ok_or(IO)?.undo(&now)?;
    write(&j.dir, &now, &before)?;
    j.pending = None;
    save(path, j, false)
}
fn commit(
    path: &Path,
    mut j: Journal,
    before: Files,
    after: Files,
    next: Option<Saved>,
) -> Result<(), String> {
    if after.iter().flatten().any(|v| v.len() as u64 > LIMIT) {
        return Err(IO.into());
    }
    j.pending = Some(Pending::plan(&before, &after)?);
    save(path, &j, j.saved.is_none())?;
    if let Err(error) = write(&j.dir, &before, &after) {
        recover(path, &mut j)?;
        return Err(error);
    }
    j.saved = next;
    j.pending = None;
    save(path, &j, false)
}

pub(super) fn apply_entry(action: Action, user: &Path, rows: &[Value]) -> Result<Value, String> {
    let writes = matches!(action, Action::Connect(_) | Action::Disconnect);
    let _guard = writes.then(|| lock(user, "zycode")).transpose()?;
    let dir = selected_home(user)?;
    let backup = user.join(".magpie-rust-zycode.restore.json");
    let mut j = match read(&backup, LIMIT * 20, true)? {
        Some(raw) => serde_json::from_str::<Journal>(&raw).map_err(|_| IO)?,
        None => Journal {
            dir: dir.clone(),
            saved: None,
            pending: None,
        },
    };
    if j.dir != dir {
        return Err(
            "zycode home changed. Restore the prior ZYCODE_HOME before disconnecting".into(),
        );
    }
    if j.pending.is_some() {
        if !writes {
            return Ok(
                json!({"agent":"zycode","state":"interrupted","next":"Retry disconnect to recover both files"}),
            );
        }
        recover(&backup, &mut j)?;
    }
    let current = load(&dir)?;
    let clean = match &j.saved {
        None => current.clone(),
        Some(s) => match s.clean(&current) {
            Ok(files) => files,
            Err(_) if matches!(action, Action::Status) => {
                return Ok(json!({"agent":"zycode","state":"conflict"}));
            }
            Err(e) => return Err(e),
        },
    };
    let preview = matches!(action, Action::Preview(_));
    match action {
        Action::Status => {
            let Some(s) = j.saved else {
                return Ok(json!({"agent":"zycode","state":"unmanaged"}));
            };
            let stale = catalog_rows::find(rows, &s.model).is_none()
                || matches!(crate::background::detect_active_gateway_listen(),crate::background::ActiveGatewayListen::Single(a) if a.ip().is_loopback() && a!=s.addr);
            Ok(
                json!({"agent":"zycode","state":if stale{"stale"}else{"configured"},"model":s.model,"refresh_required":stale}),
            )
        }
        Action::Disconnect => {
            if j.saved.is_none() {
                return Ok(json!({"state":"unmanaged"}));
            }
            commit(&backup, j, current, clean, None)?;
            Ok(json!({"state":"disconnected","restart":"Restart zycode"}))
        }
        Action::Preview(t) | Action::Connect(t) => {
            for p in [
                dir.join(".magpie-zycode.json"),
                user.join(".config/magpie-zycode/state.json"),
                user.join(".config/magpie-zycode/connection.env"),
            ] {
                if exists(&p)? {
                    return Err(LEGACY.into());
                }
            }
            if std::env::var_os(KEY).is_some() {
                return Err(
                    "Unset MAGPIE_ZYCODE_API_KEY before connecting and running zycode".into(),
                );
            }
            let addr = super::binding_address(&t)?;
            let model = t.model.ok_or(IO)?;
            if model.encode_utf16().count() > 200 || catalog_rows::find(rows, &model).is_none() {
                return Err("Choose a visible zycode model of at most 200 characters".into());
            }
            let toml = edit(clean[0].as_deref().unwrap_or_default(), &model, addr)?;
            let env = clean[1].as_deref().unwrap_or_default();
            let next = Saved {
                original: clean[0].clone(),
                model: model.clone(),
                addr,
                env_hash: digest(&clean[1]),
                env_created: clean[1].is_none(),
                env_tail: !env.is_empty() && !env.ends_with('\n'),
            };
            let after = [
                Some(toml),
                if j.saved.is_some() {
                    current[1].clone()
                } else {
                    Some(add_env(env)?)
                },
            ];
            if next.clean(&after)? != clean {
                return Err(CONFLICT.into());
            }
            let changed = after != current;
            if !preview && changed {
                commit(&backup, j, current, after, Some(next))?
            }
            Ok(
                json!({"state":if preview{"preview"}else{"configured"},"model":model,"changed":changed,"restart":"Start a new zycode session"}),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn journal_reverses_each_write_boundary_without_copying_env() {
        for env in [
            None,
            Some(""),
            Some("PRIVATE=untouched"),
            Some("A=2\r\nPRIVATE=untouched\r\n"),
        ] {
            let plain = [Some("# before".into()), env.map(String::from)];
            let wired = [
                Some("# after".into()),
                Some(add_env(env.unwrap_or_default()).unwrap()),
            ];
            for (old, new) in [(&plain, &wired), (&wired, &plain)] {
                let pending = Pending::plan(old, new).unwrap();
                let raw = serde_json::to_string(&pending).unwrap();
                assert!(!raw.contains("PRIVATE") && !raw.contains("untouched"));
                for stage in [old.clone(), [old[0].clone(), new[1].clone()], new.clone()] {
                    assert_eq!(pending.undo(&stage).unwrap(), *old);
                }
                assert!(
                    pending
                        .undo(&[Some("manual".into()), new[1].clone()])
                        .is_err()
                );
                assert!(
                    pending
                        .undo(&[new[0].clone(), Some("manual".into())])
                        .is_err()
                );
            }
        }
    }

    #[test]
    fn interrupted_connect_is_read_only_until_recovery() {
        let tmp = tempfile::tempdir().unwrap();
        let user = tmp.path();
        let dir = user.join(".zycode");
        fs::create_dir(&dir).unwrap();
        let path = user.join(".magpie-rust-zycode.restore.json");
        let env = dir.join("local.env");
        let config = dir.join("agent.toml");
        let old = [None, Some("PRIVATE=keep".to_owned())];
        let new = [
            Some("[model]\nid='demo/a'\n".into()),
            Some(add_env("PRIVATE=keep").unwrap()),
        ];
        let j = Journal {
            dir: dir.clone(),
            saved: None,
            pending: Some(Pending::plan(&old, &new).unwrap()),
        };
        save(&path, &j, true).unwrap();
        fs::write(&env, new[1].as_ref().unwrap()).unwrap();
        let raw = fs::read(&path).unwrap();
        for action in [
            Action::Status,
            Action::Preview(super::super::Target {
                model: Some("demo/a".into()),
                listen: None,
            }),
        ] {
            assert_eq!(
                apply_entry(action, user, &[]).unwrap()["state"],
                "interrupted"
            );
            assert_eq!(raw, fs::read(&path).unwrap());
            assert!(!config.exists());
            assert_eq!(load(&dir).unwrap()[1], new[1]);
        }
        fs::write(&config, "# user").unwrap();
        assert!(apply_entry(Action::Disconnect, user, &[]).is_err());
        assert_eq!(load(&dir).unwrap()[1], new[1]);
        assert_eq!(raw, fs::read(&path).unwrap());
        fs::remove_file(&config).unwrap();
        apply_entry(Action::Disconnect, user, &[]).unwrap();
        assert_eq!(load(&dir).unwrap(), old);
        assert!(!path.exists());
    }

    #[test]
    fn legacy_and_conflicting_files_are_not_adopted() {
        let tmp = tempfile::tempdir().unwrap();
        let h = tmp.path();
        let dir = h.join(".pi-python");
        fs::create_dir(&dir).unwrap();
        let legacy = dir.join(".magpie-zycode.json");
        fs::write(&legacy, "{}").unwrap();
        for action in [Action::Preview, Action::Connect] {
            assert!(
                apply_entry(
                    action(super::super::Target {
                        model: Some("p/a".into()),
                        listen: Some("127.0.0.1:8787".parse().unwrap())
                    }),
                    h,
                    &[json!({"id":"p/a"})]
                )
                .is_err()
            );
        }
        assert_eq!(fs::read_to_string(legacy).unwrap(), "{}");
        assert_eq!(load(&dir).unwrap(), [None, None]);
        assert!(add_env("export MAGPIE_ZYCODE_API_KEY=prior").is_err());
        assert!(add_env("MAGPIE_ZYCODE_BASE_URL=prior").is_err());
        for raw in [
            "model={id='old'}",
            "model.id='old'",
            "[model.options]\na=1",
            "[model]\nid='a'\nid='b'",
        ] {
            assert!(parse(raw).is_err())
        }
    }
}
