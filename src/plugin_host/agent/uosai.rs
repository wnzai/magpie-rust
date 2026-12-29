//! UOS AI 3.4.2 stores model data in SQLite. Only the optional adapter
//! invokes the system sqlite3 CLI. No provider credentials are read back.
use super::{Action, IO, LIMIT, catalog_rows, lock, read};
use crate::paths;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{ErrorKind, Write},
    net::SocketAddr,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

const PROVIDER: &str = "magpie-gateway-0000-4000-8000-000000000001";
const CONFLICT: &str =
    "UOS AI rows conflict with the saved binding. Review the provider and models before retrying";
const DB_ERR: &str = "UOS AI database unavailable, busy, changed or incompatible. Close UOS AI and check sqlite3 and the database schema";
const MAX: u64 = LIMIT * 16;
#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Binding {
    addr: SocketAddr,
    models: BTreeMap<String, String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    db: PathBuf,
    saved: Option<Binding>,
    pending: bool,
    next: Option<Binding>,
}

fn row_id(id: &str) -> String {
    let slug = id
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    let digest = format!("{:x}", Sha256::digest(id.as_bytes()));
    let name = if slug.is_empty() {
        "model"
    } else {
        &slug[..slug.len().min(60)]
    };
    format!("{PROVIDER}:{name}-{}", &digest[..8])
}

fn catalog(data: &[Value]) -> Result<BTreeMap<String, String>, String> {
    let plain: HashSet<_> = data
        .iter()
        .filter_map(catalog_rows::id)
        .filter_map(|id| id.split_once('/'))
        .filter(|(p, _)| !p.is_empty() && *p != "auto")
        .map(|(_, m)| m)
        .collect();
    let mut models = BTreeMap::new();
    let mut seen = HashSet::new();
    for m in data {
        let Some(id) = catalog_rows::id(m) else {
            continue;
        };
        if !seen.insert(id) || id.strip_prefix("auto/").is_some_and(|s| plain.contains(s)) {
            continue;
        }
        let mut levels = Vec::new();
        for level in catalog_rows::efforts(m) {
            if matches!(level.as_str(), "low" | "medium" | "high" | "xhigh" | "max")
                && !levels.contains(&level)
            {
                levels.push(level)
            }
        }
        let mut ability = 1;
        if catalog_rows::images(m) {
            ability |= 2
        }
        if m["tool_call"] == true {
            ability |= 4
        }
        if m["reasoning"] == true || !levels.is_empty() {
            ability |= 8
        }
        let mut row = json!({"arch":1,"ability":ability,"model_id":id,"name":id});
        if let Some(n) = catalog_rows::context(m) {
            row["config"]["context_window"] = json!(n)
        }
        if !levels.is_empty() {
            row["config"]["reasoning_effort"] = json!(levels)
        }
        if models.insert(row_id(id), row.to_string()).is_some() {
            return Err("Duplicate UOS AI row identifier".into());
        }
    }
    Ok(models)
}

fn database(home: &Path) -> Result<PathBuf, String> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share"));
    let relative = base
        .strip_prefix(home)
        .map_err(|_| "XDG_DATA_HOME must be inside the selected home")?;
    let mut p = home.canonicalize().map_err(|_| IO)?;
    for part in relative.join("deepin/uos-ai-assistant/db").components() {
        let Component::Normal(dir) = part else {
            return Err(IO.into());
        };
        p.push(dir);
        if !p.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            return Err("Start UOS AI once and check its data directory".into());
        }
    }
    let db = p.join("app");
    for name in ["app", "app-wal", "app-shm", "app-journal"] {
        let meta = match p.join(name).symlink_metadata() {
            Ok(m) => m,
            Err(e) if name != "app" && e.kind() == ErrorKind::NotFound => continue,
            _ => return Err(DB_ERR.into()),
        };
        if !meta.is_file() || (name == "app" && meta.len() == 0) {
            return Err(DB_ERR.into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.nlink() != 1 || meta.uid() != unsafe { libc::geteuid() } {
                return Err(IO.into());
            }
        }
    }
    Ok(db)
}

// The CLI only prints a single boolean. Keep SQL on stdin and discard raw
// diagnostics (including paths, bound values and text from database errors).
fn sqlite(db: &Path, sql: &str, write: bool) -> Result<String, String> {
    let mut cmd = Command::new("sqlite3");
    cmd.args([
        "-batch",
        "-bail",
        "-nofollow",
        "-init",
        if cfg!(windows) { "NUL" } else { "/dev/null" },
    ]);
    if !write {
        cmd.arg("-readonly");
    }
    // Never re-create a missing database between preflight and open.
    let mut uri = reqwest::Url::from_file_path(db).map_err(|_| IO)?;
    uri.set_query(Some(if write { "mode=rw" } else { "mode=ro" }));
    let mut child = cmd
        .arg(uri.as_str())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "UOS AI requires sqlite3 on PATH")?;
    let mut stdin = child.stdin.take().ok_or(IO)?;
    let sent = writeln!(
        stdin,
        ".timeout 3000\nPRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON;\n{sql}"
    );
    drop(stdin);
    let result = child.wait_with_output().map_err(|_| DB_ERR)?;
    if sent.is_err() || !result.status.success() {
        return Err(DB_ERR.into());
    }
    Ok(String::from_utf8(result.stdout)
        .map_err(|_| DB_ERR)?
        .trim()
        .to_owned())
}

fn q(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}
fn host(addr: SocketAddr) -> String {
    format!("http://{addr}/agent/uos-ai/v1")
}

// Compare complete sets, independent of insertion order. Both preflight
// and the write transaction check ownership, row IDs and the schema.
fn stage(sql: &mut String, side: &str, binding: Option<&Binding>) {
    sql.push_str(&format!(
        "CREATE TEMP TABLE {side}_p(id TEXT PRIMARY KEY,name,auth,provider,additional);
 CREATE TEMP TABLE {side}_m(id TEXT PRIMARY KEY,provider,model,params,additional);\n"
    ));
    if let Some(b) = binding {
        let extra = json!({"provider_host":host(b.addr)}).to_string();
        sql.push_str(&format!("INSERT INTO {side}_p VALUES('{PROVIDER}','magpie','{{\"api_key\":\"magpie-uos-ai\"}}','openai_compatible',{});\n",q(&extra)));
        for (id, model) in &b.models {
            sql.push_str(&format!(
                "INSERT INTO {side}_m VALUES({id},'{PROVIDER}',{model},'{{}}','{{}}');\n",
                id = q(id),
                model = q(model)
            ));
        }
    }
}

fn matches_rows(side: &str) -> String {
    let mut conditions = vec![];
    for (suffix, table, columns, owner) in [
        ("p", "provider", "id,name,auth,provider,additional", "id"),
        (
            "m",
            "models",
            "id,provider,model,params,additional",
            "provider",
        ),
    ] {
        let live = format!("SELECT {columns} FROM main.{table} WHERE {owner}='{PROVIDER}'");
        let plan = format!("SELECT * FROM temp.{side}_{suffix}");
        conditions.push(format!(
            "NOT EXISTS({live} EXCEPT {plan}) AND NOT EXISTS({plan} EXCEPT {live})"
        ));
    }
    conditions.join(" AND ")
}
fn check(sql: &mut String, condition: &str) {
    sql.push_str(&format!(
        "INSERT INTO temp.guard VALUES(CASE WHEN {condition} THEN 1 ELSE 0 END);\n"
    ));
}
fn transaction(before: Option<&Binding>, after: Option<&Binding>, write: bool) -> String {
    let mut sql = String::from("CREATE TEMP TABLE guard(ok INTEGER CHECK(ok=1));\n");
    stage(&mut sql, "prior", before);
    stage(&mut sql, "planned", after);
    sql.push_str(if write {
        "BEGIN IMMEDIATE;\n"
    } else {
        "BEGIN;\n"
    });
    check(
        &mut sql,
        "(SELECT count(*) FROM main.sqlite_schema WHERE type='table' AND name IN ('provider','models'))=2 AND NOT EXISTS(SELECT 1 FROM main.sqlite_schema WHERE type='trigger' AND lower(tbl_name) IN ('provider','models'))",
    );
    // A cascading foreign key could modify unrelated tables on disconnect.
    check(
        &mut sql,
        r#"NOT EXISTS(SELECT 1 FROM main.sqlite_schema s JOIN pragma_foreign_key_list(s.name) fk WHERE s.type='table' AND lower(fk."table") IN ('provider','models') AND fk.on_delete NOT IN ('RESTRICT','NO ACTION'))"#,
    );
    for table in ["provider", "models"] {
        check(
            &mut sql,
            &format!(
                "(SELECT count(*) FROM pragma_table_xinfo('{table}'))=5 AND (SELECT count(*) FROM pragma_table_info('{table}') WHERE pk>0)=1 AND (SELECT pk FROM pragma_table_info('{table}') WHERE name='id')=1"
            ),
        );
    }
    let guard = format!(
        "{} AND NOT EXISTS(SELECT 1 FROM main.models m JOIN temp.planned_m t ON t.id=m.id WHERE m.provider IS NOT '{PROVIDER}')",
        matches_rows("prior")
    );
    if write {
        check(&mut sql, &guard);
        sql.push_str(&format!("DELETE FROM main.models WHERE provider='{PROVIDER}' AND id NOT IN (SELECT id FROM temp.planned_m);\n"));
        if after.is_some() {
            sql.push_str("INSERT INTO main.provider(id,name,auth,provider,additional) SELECT * FROM temp.planned_p WHERE true ON CONFLICT(id) DO UPDATE SET additional=excluded.additional;
    INSERT INTO main.models(id,provider,model,params,additional) SELECT * FROM temp.planned_m WHERE true ON CONFLICT(id) DO UPDATE SET model=excluded.model;\n");
        } else {
            sql.push_str(&format!(
                "DELETE FROM main.provider WHERE id='{PROVIDER}';\n"
            ))
        }
        let condition = matches_rows("planned");
        check(&mut sql, &condition);
    } else {
        sql.push_str(&format!("SELECT CASE WHEN {guard} THEN 1 ELSE 0 END;\n"))
    }
    sql.push_str("COMMIT;");
    sql
}
fn verify(db: &Path, before: Option<&Binding>, after: Option<&Binding>) -> Result<bool, String> {
    match sqlite(db, &transaction(before, after, false), false)?.as_str() {
        "1" => Ok(true),
        "0" => Ok(false),
        _ => Err(DB_ERR.into()),
    }
}

fn backup(home: &Path, db: &Path) -> Result<PathBuf, String> {
    let dir = home
        .canonicalize()
        .map_err(|_| IO)?
        .join(".magpie-rust-uos-ai-backups");
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    if let Err(e) = builder.create(&dir)
        && e.kind() != ErrorKind::AlreadyExists
    {
        return Err(IO.into());
    }
    let meta = dir.symlink_metadata().map_err(|_| IO)?;
    if !meta.is_dir() {
        return Err(IO.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.mode() & 0o077 != 0 || meta.uid() != unsafe { libc::geteuid() } {
            return Err(IO.into());
        }
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| IO)?
        .as_nanos();
    let path = dir.join(format!("uos-{stamp}.sqlite"));
    if path.symlink_metadata().is_ok() {
        return Err(IO.into());
    }
    let filename = path.to_str().ok_or(IO)?;
    if filename.chars().any(char::is_control) {
        return Err(IO.into());
    }
    sqlite(db, &format!("VACUUM INTO {};", q(filename)), false)
        .map_err(|_| "UOS AI backup failed. Nothing was written to the client database")?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).map_err(|_| IO)?;
    }
    if sqlite(&path, "PRAGMA quick_check(1);", false)? != "ok" {
        return Err("UOS AI backup validation failed".into());
    }
    Ok(path)
}
// Only rotate files in the adapter's own private directory with our exact
// timestamp naming convention. Always keep the new, verified backup.
fn rotate(latest: &Path) {
    let Some(dir) = latest.parent() else { return };
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut prior: Vec<_> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let name = path
                .file_name()?
                .to_str()?
                .strip_prefix("uos-")?
                .strip_suffix(".sqlite")?;
            if path == latest
                || name.len() != 19
                || !name.bytes().all(|b| b.is_ascii_digit())
                || !entry.file_type().ok()?.is_file()
            {
                return None;
            }
            Some(path)
        })
        .collect();
    prior.sort_unstable();
    for old in prior.into_iter().rev().skip(9) {
        let _ = fs::remove_file(old);
    }
}

fn save(path: &Path, j: &Journal, new: bool) -> Result<(), String> {
    if !j.pending && j.saved.is_none() {
        return fs::remove_file(path).map_err(|_| IO.into());
    }
    let raw = serde_json::to_vec(j).map_err(|_| IO)?;
    if raw.len() as u64 > MAX {
        return Err("UOS AI model list is too large".into());
    }
    paths::write_atomic(path, &raw, new, Some(0o600)).map_err(|_| IO.into())
}

pub(super) fn apply(action: Action, home: &Path, data: &[Value]) -> Result<Value, String> {
    let writes = matches!(action, Action::Connect(_) | Action::Disconnect);
    let _guard = writes.then(|| lock(home, "uos-ai")).transpose()?;
    let db = database(home)?;
    let path = home.join(".magpie-rust-uos-ai.restore.json");
    let mut j = match read(&path, MAX, true)? {
        Some(raw) => serde_json::from_str::<Journal>(&raw).map_err(|_| IO)?,
        None => Journal {
            db: db.clone(),
            saved: None,
            pending: false,
            next: None,
        },
    };
    if j.db != db {
        return Err(
            "UOS AI database path changed. Restore XDG_DATA_HOME before disconnecting".into(),
        );
    }
    if !j.pending && j.next.is_some() {
        return Err(IO.into());
    }
    for binding in j.saved.iter().chain(&j.next) {
        if !binding.addr.ip().is_loopback() || binding.addr.port() == 0 {
            return Err(IO.into());
        }
        for (id, raw) in &binding.models {
            let row: Value = serde_json::from_str(raw).map_err(|_| IO)?;
            if *id != row_id(row["model_id"].as_str().ok_or(IO)?)
                || raw.contains(['\n', '\r', '\0'])
            {
                return Err(IO.into());
            }
        }
    }
    // SQLite either committed every managed row or none. Recover only when
    // the on-disk set exactly matches one of the recorded revisions.
    if j.pending {
        if verify(&db, j.next.as_ref(), None)? {
            j.saved = j.next.take()
        } else if verify(&db, j.saved.as_ref(), None)? {
            j.next = None
        } else {
            return Err(CONFLICT.into());
        }
        j.pending = false;
        if writes {
            save(&path, &j, false)?
        }
    }
    let preview = matches!(action, Action::Preview(_));
    let next = match action {
        Action::Status => {
            if !verify(&db, j.saved.as_ref(), None)? {
                return Ok(json!({"agent":"uos-ai","state":"conflict"}));
            }
            let Some(binding) = j.saved else {
                return Ok(json!({"agent":"uos-ai","state":"unmanaged"}));
            };
            let stale = binding.models != catalog(data)?
                || matches!(crate::background::detect_active_gateway_listen(),crate::background::ActiveGatewayListen::Single(a) if a.ip().is_loopback()&&a!=binding.addr);
            return Ok(
                json!({"agent":"uos-ai","state":if stale{"stale"}else{"configured"},"models":binding.models.len(),"refresh_required":stale}),
            );
        }
        Action::Disconnect if j.saved.is_none() => {
            return Ok(json!({"state":"unmanaged","changed":false}));
        }
        Action::Disconnect => None,
        Action::Preview(t) | Action::Connect(t) => Some(Binding {
            addr: super::binding_address(&t)?,
            models: catalog(data)?,
        }),
    };
    if !verify(&db, j.saved.as_ref(), next.as_ref())? {
        return Err(CONFLICT.into());
    }
    let changed = j.saved != next;
    let mut report = json!({"agent":"uos-ai","state":if preview{"preview"}else if next.is_some(){"configured"}else{"disconnected"},"changed":changed});
    if let Some(binding) = &next {
        report["baseUrl"] = json!(host(binding.addr));
        report["models"] = json!(binding.models.len());
    }
    if !changed || preview {
        return Ok(report);
    }
    let file = backup(home, &db)?;
    if database(home)? != db {
        return Err(IO.into());
    }
    j.pending = true;
    j.next = next;
    save(&path, &j, j.saved.is_none())?;
    sqlite(
        &db,
        &transaction(j.saved.as_ref(), j.next.as_ref(), true),
        true,
    )?;
    j.saved = j.next.take();
    j.pending = false;
    save(&path, &j, false)?;
    rotate(&file);
    report["backup"] = json!(file);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capability_mapping_obeys_catalog_and_preserves_distinct_ids() {
        let rows=catalog(&[
   json!({"id":"demo/a--b","modalities":{"input":["image"]},"tool_call":true,"context_length":16384,"reasoning_levels":["low","low","none","max"]}),
   json!({"id":"demo/a--b"}),
   json!({"id":"demo/a.b","reasoning_levels":["minimal"]}),
   json!({"id":"auto/a.b"}),
   json!({"id":"auto/solo","reasoning":true}),
   json!({"id":"模型"}),
  ]).unwrap();
        assert_eq!(rows.len(), 4);
        let model = |id: &str| serde_json::from_str::<Value>(&rows[&row_id(id)]).unwrap();
        assert_eq!(model("demo/a--b")["ability"], 15);
        assert_eq!(
            model("demo/a--b")["config"],
            json!({"context_window":16384,"reasoning_effort":["low","max"]})
        );
        assert_eq!(model("demo/a.b")["ability"], 1);
        assert_eq!(model("auto/solo")["ability"], 9);
        assert!(row_id("模型").starts_with(&format!("{PROVIDER}:model-")));
    }
    #[test]
    fn tools_survive_import_and_registry_round_trip() {
        for (input, want) in [
            (json!({"tool_call":true}), true),
            (json!({"supported_parameters":["tools"]}), true),
            (
                json!({"tool_call":false,"supported_parameters":["tools"]}),
                false,
            ),
        ] {
            let caps = crate::model_caps::ModelCaps::from_row(&input).unwrap();
            let saved: crate::model_caps::ModelCaps = serde_json::from_value(json!(caps)).unwrap();
            let mut row = json!({});
            saved.publish(&mut row);
            assert_eq!(row["tool_call"], want)
        }
    }
}
