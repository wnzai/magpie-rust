use super::{Approval, Named, Registry, Result, valid_name};
use crate::paths;
use clap::Subcommand;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
};

pub(super) const PERMISSION: &str = "skills:read";
const SNAPSHOT_VERSION: u32 = 1;
const MAX_SKILLS: usize = 256;
const MAX_SKILL_BYTES: usize = 1 << 20;
const MAX_TOTAL_BYTES: usize = super::super::LIMIT;
const MAX_DESCRIPTION_CHARS: usize = 2000;
const SNAPSHOT_DIR: &str = "plugin-skills";
const SNAPSHOT_UNAVAILABLE: &str = "imported skills snapshot unavailable";

#[derive(Subcommand)]
pub(in crate::plugin) enum Command {
    /// Import a static read-only skills snapshot from a directory and grant skills:read.
    Import {
        #[command(flatten)]
        plugin: Named,
        /// Directory containing `<skill>/SKILL.md` folders (may be empty).
        path: PathBuf,
    },
    /// Re-scan the source directory from the last import and atomically refresh the snapshot.
    Sync(Named),
    /// Materialize an imported snapshot into Claude Code and Codex skill folders.
    Publish {
        #[command(flatten)]
        plugin: Named,
        /// Target agents. Defaults to both isolated local skill directories.
        #[arg(long, value_delimiter = ',', default_value = "claude,codex")]
        clients: Vec<String>,
    },
    /// Revoke skills:read permission and delete the imported snapshot.
    Revoke(Named),
    /// Show the current skills:read grant and imported skill summaries without raw bodies or paths.
    Show(Named),
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Grant {
    pub(super) permission: String,
    pub(super) sha256: String,
    pub(super) count: usize,
    /// Source directory used by `skills sync`. Older grants omit this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) source: Option<PathBuf>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct ImportedSkill {
    pub(super) name: String,
    pub(super) description: String,
    pub(super) source: String,
    pub(super) manual: bool,
    pub(super) text: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SnapshotFile {
    version: u32,
    permission: String,
    skills: Vec<ImportedSkill>,
}

fn valid_sha256(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn snapshot_dir(state_path: &Path) -> Result<PathBuf> {
    let parent = state_path
        .parent()
        .ok_or("cannot safely access plugin skills storage")?;
    let dir = parent.join(SNAPSHOT_DIR);
    match dir.symlink_metadata() {
        Ok(meta) if meta.is_dir() => Ok(dir),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(dir),
        _ => Err("cannot safely access plugin skills storage"),
    }
}

fn snapshot_path(state_path: &Path, sha256: &str) -> Result<PathBuf> {
    if !valid_sha256(sha256) {
        return Err(SNAPSHOT_UNAVAILABLE);
    }
    Ok(snapshot_dir(state_path)?.join(format!("{sha256}.json")))
}

fn ensure_snapshot_dir(state_path: &Path) -> Result<PathBuf> {
    let dir = snapshot_dir(state_path)?;
    match dir.symlink_metadata() {
        Ok(meta) if meta.is_dir() => (),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            fs::create_dir(&dir).map_err(|_| "cannot safely access plugin skills storage")?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
            }
        }
        _ => return Err("cannot safely access plugin skills storage"),
    }
    Ok(dir)
}

/// Remove only snapshots whose last registration disappeared in this edit.
/// Reverse the arguments on rollback. Never sweep unrelated user files.
pub(super) fn prune_unreferenced(state_path: &Path, before: &Registry, after: &Registry) {
    let retained: BTreeSet<_> = after
        .values()
        .filter_map(|r| r.skills.as_ref().map(|g| &g.sha256))
        .collect();
    for grant in before.values().filter_map(|r| r.skills.as_ref()) {
        if !retained.contains(&grant.sha256)
            && let Ok(path) = snapshot_path(state_path, &grant.sha256)
            && path.symlink_metadata().is_ok_and(|m| m.is_file())
        {
            let _ = fs::remove_file(path);
        }
    }
}

pub(super) fn declares_permission(approval: &Approval) -> Result<bool> {
    let meta = approval
        .path
        .symlink_metadata()
        .map_err(|_| "cannot read plugin package.json")?;
    if !meta.is_dir() {
        return Ok(false);
    }
    let manifest = approval.path.join("package.json");
    let file_meta = match manifest.symlink_metadata() {
        Ok(meta) if meta.is_file() && meta.len() <= super::super::LIMIT as u64 => meta,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        _ => return Err("cannot read plugin package.json"),
    };
    let mut bytes = Vec::with_capacity(file_meta.len() as usize);
    fs::File::open(&manifest)
        .map_err(|_| "cannot read plugin package.json")?
        .take(super::super::LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "cannot read plugin package.json")?;
    if bytes.len() > super::super::LIMIT {
        return Err("cannot read plugin package.json");
    }
    let pkg: Value = serde_json::from_slice(&bytes).map_err(|_| "invalid plugin package.json")?;
    Ok(pkg["magpie"]["permissions"]
        .as_array()
        .is_some_and(|perms| perms.iter().any(|item| item.as_str() == Some(PERMISSION))))
}

fn valid_skill_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && !name.contains("..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

#[derive(Default)]
struct Frontmatter {
    name: Option<String>,
    description: String,
    manual: bool,
}

fn unquote_yaml(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        return trimmed[1..trimmed.len() - 1].to_owned();
    }
    trimmed.to_owned()
}

fn normalize_whitespace(text: &str) -> String {
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    joined.chars().take(MAX_DESCRIPTION_CHARS).collect()
}

fn parse_frontmatter(text: &str) -> Frontmatter {
    let mut out = Frontmatter::default();
    let stripped = text.strip_prefix('\u{feff}').unwrap_or(text);
    let normalized = stripped.replace("\r\n", "\n");
    let Some(rest) = normalized.strip_prefix("---\n") else {
        return out;
    };
    let lines: Vec<&str> = rest.lines().collect();
    let Some(end_idx) = lines.iter().position(|line| line.trim() == "---") else {
        return out;
    };
    let front = &lines[..end_idx];
    let mut i = 0;
    while i < front.len() {
        let line = front[i];
        if line.starts_with(' ') || line.starts_with('\t') || line.trim().is_empty() {
            i += 1;
            continue;
        }
        let Some((key, val)) = line.split_once(':') else {
            i += 1;
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        if matches!(val, ">" | ">-" | ">+" | "|" | "|-" | "|+") {
            let mut block = Vec::new();
            i += 1;
            while i < front.len() {
                let next = front[i];
                if next.starts_with(' ') || next.starts_with('\t') {
                    block.push(next.trim());
                    i += 1;
                } else if next.trim().is_empty() {
                    i += 1;
                } else {
                    break;
                }
            }
            let joined = block.join(" ");
            match key {
                "name" => out.name = Some(joined.trim().to_owned()),
                "description" => out.description = normalize_whitespace(&joined),
                _ => (),
            }
            continue;
        }
        match key {
            "name" => {
                let v = unquote_yaml(val);
                if !v.is_empty() {
                    out.name = Some(v);
                }
            }
            "description" => out.description = normalize_whitespace(&unquote_yaml(val)),
            "disable-model-invocation" => {
                out.manual = val == "true";
            }
            _ => (),
        }
        i += 1;
    }
    out
}

fn scan_directory(path: &Path) -> Result<Vec<ImportedSkill>> {
    let meta = path
        .symlink_metadata()
        .map_err(|_| "cannot read skills directory")?;
    if meta.is_symlink() {
        return Err("select a real skills directory, not a symlink");
    }
    if !meta.is_dir() {
        return Err("expected a skills directory");
    }
    let root = path
        .canonicalize()
        .map_err(|_| "cannot read skills directory")?;
    let mut entries = fs::read_dir(&root)
        .map_err(|_| "cannot read skills directory")?
        .map(|entry| entry.map(|e| e.file_name()))
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(|_| "cannot read skills directory")?;
    entries.sort();

    let mut skills = Vec::new();
    let mut seen = BTreeSet::new();
    let mut total_bytes: usize = 0;

    for entry_name in entries {
        let entry_path = root.join(&entry_name);
        let entry_meta = entry_path
            .symlink_metadata()
            .map_err(|_| "cannot read skills directory")?;
        if entry_meta.file_type().is_symlink() {
            return Err("skill links and special files are refused");
        }
        if entry_meta.is_file() {
            // Ignore top-level regular files (e.g. README.md or unrelated files).
            continue;
        }
        if !entry_meta.is_dir() {
            return Err("skill links and special files are refused");
        }
        let skill_file = entry_path.join("SKILL.md");
        let file_meta = match skill_file.symlink_metadata() {
            Ok(meta) => meta,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(_) => return Err("cannot read SKILL.md"),
        };
        if !file_meta.is_file() {
            return Err("skill links and special files are refused");
        }
        let canonical_file = skill_file
            .canonicalize()
            .map_err(|_| "cannot read SKILL.md")?;
        if !canonical_file.starts_with(&root) {
            return Err("skill path escapes directory");
        }
        if file_meta.len() > MAX_SKILL_BYTES as u64 {
            return Err("SKILL.md exceeds 1 MiB");
        }
        let mut raw = Vec::new();
        fs::File::open(&canonical_file)
            .map_err(|_| "cannot read SKILL.md")?
            .take(MAX_SKILL_BYTES as u64 + 1)
            .read_to_end(&mut raw)
            .map_err(|_| "cannot read SKILL.md")?;
        if raw.len() > MAX_SKILL_BYTES {
            return Err("SKILL.md exceeds 1 MiB");
        }
        let text = String::from_utf8(raw).map_err(|_| "SKILL.md must be valid UTF-8")?;
        let fm = parse_frontmatter(&text);
        let name = match fm.name {
            Some(declared) => declared,
            None => entry_name.to_str().ok_or("invalid skill name")?.to_owned(),
        };
        if !valid_skill_name(&name) {
            return Err("invalid skill name");
        }
        if !seen.insert(name.clone()) {
            return Err("duplicate skill name");
        }
        total_bytes = total_bytes
            .checked_add(text.len())
            .ok_or("skills snapshot exceeds size limit")?;
        if skills.len() >= MAX_SKILLS || total_bytes > MAX_TOTAL_BYTES {
            return Err("skills snapshot exceeds size limit");
        }
        skills.push(ImportedSkill {
            name,
            description: fm.description,
            source: String::new(),
            manual: fm.manual,
            text,
        });
    }
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(skills)
}

fn load_verified_snapshot(state_path: &Path, grant: &Grant) -> Result<Vec<ImportedSkill>> {
    if grant.permission != PERMISSION {
        return Err(SNAPSHOT_UNAVAILABLE);
    }
    let path = snapshot_path(state_path, &grant.sha256)?;
    let meta = path.symlink_metadata().map_err(|_| SNAPSHOT_UNAVAILABLE)?;
    if !meta.is_file() || meta.len() > MAX_TOTAL_BYTES as u64 {
        return Err(SNAPSHOT_UNAVAILABLE);
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    fs::File::open(&path)
        .map_err(|_| SNAPSHOT_UNAVAILABLE)?
        .take(MAX_TOTAL_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| SNAPSHOT_UNAVAILABLE)?;
    if bytes.len() > MAX_TOTAL_BYTES {
        return Err(SNAPSHOT_UNAVAILABLE);
    }
    let actual = format!("{:x}", Sha256::digest(&bytes));
    if actual != grant.sha256 {
        return Err(SNAPSHOT_UNAVAILABLE);
    }
    let parsed: SnapshotFile = serde_json::from_slice(&bytes).map_err(|_| SNAPSHOT_UNAVAILABLE)?;
    if parsed.version != SNAPSHOT_VERSION
        || parsed.permission != PERMISSION
        || parsed.skills.len() != grant.count
    {
        return Err(SNAPSHOT_UNAVAILABLE);
    }
    let mut seen = BTreeSet::new();
    for skill in &parsed.skills {
        if !valid_skill_name(&skill.name)
            || !seen.insert(&skill.name)
            || skill.text.len() > MAX_SKILL_BYTES
        {
            return Err(SNAPSHOT_UNAVAILABLE);
        }
    }
    Ok(parsed.skills)
}

fn summary_rows(skills: &[ImportedSkill]) -> Vec<Value> {
    skills
        .iter()
        .map(|s| {
            json!({
                "name": s.name,
                "description": s.description,
                "manual": s.manual,
            })
        })
        .collect()
}

fn agent_skill_root(state_path: &Path, client: &str) -> Result<PathBuf> {
    let home = state_path
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .ok_or("cannot locate isolated HOME")?;
    match client {
        "claude" => Ok(home.join(".claude/skills")),
        "codex" => Ok(home.join(".codex/skills")),
        _ => Err("unknown agent; choose claude or codex"),
    }
}

fn publish_snapshot(
    state_path: &Path,
    plugin: &str,
    skills: &[ImportedSkill],
    clients: &[String],
) -> Result<usize> {
    struct Plan {
        target: PathBuf,
        marker: PathBuf,
        bytes: Vec<u8>,
        owner: String,
    }
    let mut plans = Vec::new();
    for client in clients {
        let root = agent_skill_root(state_path, client)?;
        for skill in skills {
            let dir = root.join(&skill.name);
            let target = dir.join("SKILL.md");
            let marker = dir.join(".magpie-rust-owner.json");
            if target.symlink_metadata().is_ok_and(|m| m.is_symlink())
                || marker.symlink_metadata().is_ok_and(|m| m.is_symlink())
            {
                return Err("agent skill path is a symlink");
            }
            let bytes = skill.text.as_bytes().to_vec();
            let digest = format!("{:x}", Sha256::digest(&bytes));
            let owner = json!({"plugin":plugin,"client":client,"sha256":digest}).to_string();
            if let Ok(existing) = fs::read(&target) {
                let owned = fs::read_to_string(&marker)
                    .ok()
                    .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
                    .is_some_and(|meta| {
                        meta["plugin"] == plugin
                            && meta["client"] == client.as_str()
                            && meta["sha256"] == format!("{:x}", Sha256::digest(&existing))
                    });
                if existing != bytes && !owned {
                    return Err("agent skill conflicts with a local modification");
                }
                if existing == bytes && !owned {
                    return Err("agent skill already exists without Magpie-Rust ownership");
                }
            }
            plans.push(Plan {
                target,
                marker,
                bytes,
                owner,
            });
        }
    }
    let mut written = 0;
    for plan in plans {
        let dir = plan
            .target
            .parent()
            .ok_or("cannot locate agent skill directory")?;
        fs::create_dir_all(dir).map_err(|_| "cannot create agent skill directory")?;
        paths::write_atomic(&plan.target, &plan.bytes, false, Some(0o600))
            .map_err(|_| "cannot write agent skill")?;
        paths::write_atomic(&plan.marker, plan.owner.as_bytes(), false, Some(0o600))
            .map_err(|_| "cannot write agent skill marker")?;
        written += 1;
    }
    Ok(written)
}

fn cleanup_published(state_path: &Path, plugin: &str) -> (usize, bool) {
    let mut removed = 0;
    let mut pending = false;
    for client in ["claude", "codex"] {
        let Ok(root) = agent_skill_root(state_path, client) else {
            continue;
        };
        let entries = match fs::read_dir(&root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                pending = true;
                continue;
            }
        };
        for item in entries.flatten() {
            let dir = item.path();
            let Ok(meta) = dir.symlink_metadata() else {
                pending = true;
                continue;
            };
            if !meta.is_dir() || meta.file_type().is_symlink() {
                continue;
            }
            let marker = dir.join(".magpie-rust-owner.json");
            let Ok(raw) = fs::read_to_string(&marker) else {
                continue;
            };
            let Ok(owner) = serde_json::from_str::<Value>(&raw) else {
                pending = true;
                continue;
            };
            if owner["plugin"] != plugin || owner["client"] != client {
                continue;
            }
            let target = dir.join("SKILL.md");
            let target_meta = match target.symlink_metadata() {
                Ok(meta) => meta,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    if fs::remove_file(&marker).is_err() {
                        pending = true;
                    } else {
                        removed += 1;
                    }
                    continue;
                }
                Err(_) => {
                    pending = true;
                    continue;
                }
            };
            if target_meta.file_type().is_symlink() {
                pending = true;
                continue;
            }
            let Ok(existing) = fs::read(&target) else {
                pending = true;
                continue;
            };
            if owner["sha256"] != format!("{:x}", Sha256::digest(&existing)) {
                continue;
            }
            if fs::remove_file(&target).is_err() {
                pending = true;
                continue;
            }
            if fs::remove_file(&marker).is_err() {
                pending = true;
                continue;
            }
            let _ = fs::remove_dir(&dir);
            removed += 1;
        }
    }
    (removed, pending)
}

pub(super) fn show(state_path: &Path, entries: &Registry, plugin: &Named) -> Result<Value> {
    if !valid_name(&plugin.name) {
        return Err("invalid local plugin name");
    }
    let entry = entries.get(&plugin.name).ok_or("unknown local plugin")?;
    let Some(grant) = &entry.skills else {
        return Ok(json!({
            "name": plugin.name,
            "granted": false,
            "permission": PERMISSION,
            "count": 0,
            "skills": [],
        }));
    };
    match load_verified_snapshot(state_path, grant) {
        Ok(skills) => Ok(json!({
            "name": plugin.name,
            "granted": true,
            "permission": grant.permission,
            "status": "ok",
            "sha256": grant.sha256,
            "count": skills.len(),
            "skills": summary_rows(&skills),
        })),
        Err(_) => Ok(json!({
            "name": plugin.name,
            "granted": true,
            "permission": grant.permission,
            "status": "unavailable",
            "sha256": grant.sha256,
            "count": grant.count,
            "skills": [],
        })),
    }
}

pub(super) fn edit(state_path: &Path, entries: &mut Registry, command: Command) -> Result<Value> {
    match command {
        Command::Import { plugin, path } => {
            if !valid_name(&plugin.name) {
                return Err("invalid local plugin name");
            }
            let entry = entries
                .get_mut(&plugin.name)
                .ok_or("unknown local plugin")?;
            entry.approval.check(None)?;
            if !declares_permission(&entry.approval)? {
                return Err("plugin does not declare skills:read permission");
            }
            let skills = scan_directory(&path)?;
            let snapshot = SnapshotFile {
                version: SNAPSHOT_VERSION,
                permission: PERMISSION.to_owned(),
                skills,
            };
            let bytes =
                serde_json::to_vec(&snapshot).map_err(|_| "cannot encode skills snapshot")?;
            if bytes.len() > MAX_TOTAL_BYTES {
                return Err("skills snapshot exceeds size limit");
            }
            let sha256 = format!("{:x}", Sha256::digest(&bytes));
            let dir = ensure_snapshot_dir(state_path)?;
            let target = dir.join(format!("{sha256}.json"));
            // Content-addressed: never overwrite or remove any previously referenced snapshot
            // until plugin-host.json has been committed.
            if target.symlink_metadata().is_ok_and(|meta| !meta.is_file()) {
                return Err(SNAPSHOT_UNAVAILABLE);
            }
            if !target
                .metadata()
                .is_ok_and(|meta| meta.len() == bytes.len() as u64)
                || !fs::read(&target).is_ok_and(|existing| existing == bytes)
            {
                paths::write_atomic(&target, &bytes, false, Some(0o600))
                    .map_err(|_| "cannot save skills snapshot")?;
            }
            let count = snapshot.skills.len();
            entry.skills = Some(Grant {
                permission: PERMISSION.to_owned(),
                sha256: sha256.clone(),
                count,
                source: Some(
                    path.canonicalize()
                        .map_err(|_| "cannot read skills directory")?,
                ),
            });
            entry.generation = super::generation()?;
            Ok(json!({
                "name": plugin.name,
                "action": "skills_granted",
                "permission": PERMISSION,
                "sha256": sha256,
                "count": count,
                "skills": summary_rows(&snapshot.skills),
            }))
        }
        Command::Revoke(plugin) => {
            if !valid_name(&plugin.name) {
                return Err("invalid local plugin name");
            }
            let entry = entries
                .get_mut(&plugin.name)
                .ok_or("unknown local plugin")?;
            let (removed, pending) = cleanup_published(state_path, &plugin.name);
            entry.skills = None;
            entry.generation = super::generation()?;
            Ok(json!({
                "name": plugin.name,
                "action": "skills_revoked",
                "permission": PERMISSION,
                "removed": removed,
                "cleanup_pending": pending,
            }))
        }
        Command::Sync(plugin) => {
            if !valid_name(&plugin.name) {
                return Err("invalid local plugin name");
            }
            let entry = entries
                .get_mut(&plugin.name)
                .ok_or("unknown local plugin")?;
            entry.approval.check(None)?;
            let grant = entry
                .skills
                .as_ref()
                .ok_or("plugin has no Library snapshot")?;
            let source = grant
                .source
                .clone()
                .ok_or("Library snapshot has no source; re-import it")?;
            let skills = scan_directory(&source)?;
            let snapshot = SnapshotFile {
                version: SNAPSHOT_VERSION,
                permission: PERMISSION.to_owned(),
                skills,
            };
            let bytes =
                serde_json::to_vec(&snapshot).map_err(|_| "cannot encode skills snapshot")?;
            if bytes.len() > MAX_TOTAL_BYTES {
                return Err("skills snapshot exceeds size limit");
            }
            let sha256 = format!("{:x}", Sha256::digest(&bytes));
            let dir = ensure_snapshot_dir(state_path)?;
            let target = dir.join(format!("{sha256}.json"));
            if target.symlink_metadata().is_ok_and(|meta| !meta.is_file()) {
                return Err(SNAPSHOT_UNAVAILABLE);
            }
            if !target
                .metadata()
                .is_ok_and(|meta| meta.len() == bytes.len() as u64)
                || !fs::read(&target).is_ok_and(|existing| existing == bytes)
            {
                paths::write_atomic(&target, &bytes, false, Some(0o600))
                    .map_err(|_| "cannot save skills snapshot")?;
            }
            let count = snapshot.skills.len();
            entry.skills = Some(Grant {
                permission: PERMISSION.to_owned(),
                sha256: sha256.clone(),
                count,
                source: Some(source),
            });
            entry.generation = super::generation()?;
            Ok(
                json!({"name": plugin.name, "action": "skills_synced", "permission": PERMISSION, "sha256": sha256, "count": count, "skills": summary_rows(&snapshot.skills)}),
            )
        }
        Command::Publish { plugin, clients } => {
            if !valid_name(&plugin.name) {
                return Err("invalid local plugin name");
            }
            let entry = entries.get(&plugin.name).ok_or("unknown local plugin")?;
            entry.approval.check(None)?;
            let grant = entry
                .skills
                .as_ref()
                .ok_or("plugin has no Library snapshot")?;
            let skills = load_verified_snapshot(state_path, grant)?;
            let written = publish_snapshot(state_path, &plugin.name, &skills, &clients)?;
            Ok(
                json!({"name": plugin.name, "action": "skills_published", "clients": clients, "count": skills.len(), "written": written}),
            )
        }
        Command::Show(_) => unreachable!(),
    }
}

pub(super) fn snapshot_intact(state_path: &Path, grant: Option<&Grant>) -> bool {
    match grant {
        None => true,
        Some(grant) => load_verified_snapshot(state_path, grant).is_ok(),
    }
}

/// Build the runtime skills payload for an explicitly authorized tool plugin.
/// Returns `None` when `skills:read` is not granted (leaving `ctx.skills` and
/// `ctx.readSkill` absent). Never trusts client-reported identity.
pub(super) fn runtime_payload(
    state_path: &Path,
    approval: &Approval,
    grant: Option<&Grant>,
) -> Option<Value> {
    let grant = grant?;
    if !declares_permission(approval).unwrap_or(false) {
        return Some(json!({"skillsError": "plugin does not declare skills:read permission"}));
    }
    match load_verified_snapshot(state_path, grant) {
        Ok(skills) => Some(json!({"skills": skills})),
        Err(reason) => Some(json!({"skillsError": reason})),
    }
}
