use super::{Named, Result, registration, state_path, worker};
use crate::{paths, share::hash_key_hex};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::IsTerminal,
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const STORAGE: &str = "cannot safely access local plugin credentials";
pub(super) const LOGIN: &str = "plugin sign-in expired or unavailable, run plugin host login again";

#[derive(clap::Args)]
pub(in crate::plugin) struct Account {
    #[command(flatten)]
    plugin: Named,
    #[arg(long)]
    provider: String,
    /// Provider ID or provider#slot.
    #[arg(long)]
    account: Option<String>,
}

#[derive(clap::Args)]
pub(in crate::plugin) struct Login {
    #[command(flatten)]
    account: Account,
    /// Zero-based index in auth-methods.
    #[arg(long, default_value_t = 0)]
    method: usize,
    /// Repeat key=value for method prompts. Prefer --input-file for secrets.
    #[arg(long)]
    input: Vec<String>,
    /// JSON object of string answers (use mode 0600).
    #[arg(long)]
    input_file: Option<PathBuf>,
    /// Import a Cookie or session file using auth.import.
    #[arg(long)]
    import_file: Option<PathBuf>,
    /// Stream private authorization events as JSON lines to a desktop client on stdout.
    #[arg(long, hide = true)]
    auth_events: bool,
}

fn path(name: &str, provider: &str) -> Result<PathBuf> {
    if !super::valid_name(name) || !super::super::safe_name(provider) {
        return Err("invalid plugin or provider name");
    }
    let id = hash_key_hex(&format!("{name}/{provider}"));
    Ok(state_path()?.with_file_name(format!("plugin-auth-{id}.json")))
}

// A desktop plugin may keep a separate profile across provider calls. Never
// expose the user's normal HOME or share a profile between approvals.
fn profile_dir(file: &std::path::Path, entry: &Value) -> Result<PathBuf> {
    let name = entry["profile"].as_str().ok_or(STORAGE)?;
    if !name.starts_with("oauth-") || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
    {
        return Err(STORAGE);
    }
    Ok(file.with_file_name(name))
}

pub(super) fn profile(request: &Value) -> Result<Option<PathBuf>> {
    if !request["session"].is_object() && !request["login"].is_number() {
        return Ok(None);
    }
    let file = path(
        request["alias"].as_str().ok_or(STORAGE)?,
        request["provider"].as_str().ok_or(STORAGE)?,
    )?;
    let dir = profile_dir(
        &file,
        if request["login"].is_number() {
            request
        } else {
            &request["session"]
        },
    )?;
    let meta = dir.symlink_metadata().map_err(|_| STORAGE)?;
    if !meta.is_dir() {
        return Err(STORAGE);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(STORAGE);
        }
    }
    Ok(Some(dir.canonicalize().map_err(|_| STORAGE)?))
}

fn read(path: &std::path::Path) -> Result<Option<Value>> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Ok(meta) if meta.is_file() => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if meta.permissions().mode() & 0o077 != 0 {
                    return Err(STORAGE);
                }
            }
            super::super::metadata(path).map_err(|_| STORAGE)
        }
        _ => Err(STORAGE),
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum AuthRecord {
    OAuth {
        access: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        refresh: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expires: Option<u64>,
        #[serde(flatten)]
        extra: serde_json::Map<String, Value>,
    },
    Api {
        key: String,
        #[serde(flatten)]
        extra: serde_json::Map<String, Value>,
    },
}

#[derive(Serialize, Deserialize)]
struct Accounts {
    version: u8,
    accounts: BTreeMap<String, AuthRecord>,
    // Keep host-owned fields outside the plugin's extensible auth object.
    profiles: BTreeMap<String, Value>,
}

pub(super) fn valid_slot(provider: &str, slot: &str) -> bool {
    slot == provider
        || slot.split_once('#').is_some_and(|(id, s)| {
            id == provider
                && !matches!(s, "__proto__" | "constructor" | "prototype")
                && super::super::safe_name(s)
        })
}

impl Accounts {
    fn entry(&self, slot: &str) -> Option<Value> {
        let mut entry = self.profiles.get(slot)?.clone();
        if !entry.is_object() {
            return None;
        }
        entry["auth"] = json!(self.accounts.get(slot)?);
        Some(entry)
    }
    fn put(&mut self, slot: &str, mut entry: Value) -> Result<()> {
        let auth = entry
            .as_object_mut()
            .and_then(|e| e.remove("auth"))
            .ok_or(STORAGE)?;
        let record = serde_json::from_value(auth).map_err(|_| STORAGE)?;
        self.accounts.insert(slot.into(), record);
        self.profiles.insert(slot.into(), entry);
        Ok(())
    }
    fn write(&self, file: &Path, new: bool) -> Result<()> {
        if self.accounts.is_empty() {
            return fs::remove_file(file).map_err(|_| STORAGE);
        }
        let bytes = serde_json::to_vec(self).map_err(|_| STORAGE)?;
        if bytes.len() > super::super::LIMIT {
            return Err(STORAGE);
        }
        paths::write_atomic(file, &bytes, new, Some(0o600)).map_err(|_| STORAGE)
    }
}

// Migration and per-slot compare-and-swap share one short file lock. A
// concurrent update to a different account is retained on every write.
fn locked(file: &Path, provider: &str) -> Result<(fs::File, Accounts)> {
    let guard = super::private_lock(&file.with_extension("lock")).map_err(|_| STORAGE)?;
    fs2::FileExt::lock_exclusive(&guard).map_err(|_| STORAGE)?;
    let mut db = Accounts {
        version: 2,
        accounts: BTreeMap::new(),
        profiles: BTreeMap::new(),
    };
    if let Some(mut value) = read(file)? {
        if value["version"] == 2 {
            db = serde_json::from_value(value).map_err(|_| STORAGE)?;
            if db.accounts.keys().ne(db.profiles.keys())
                || db.accounts.keys().any(|s| !valid_slot(provider, s))
                || db.profiles.values().any(|v| profile_dir(file, v).is_err())
            {
                return Err(STORAGE);
            }
        } else {
            if !value["version"].is_null() && value["version"] != 1 {
                return Err(STORAGE);
            }
            profile_dir(file, &value)?;
            value.as_object_mut().ok_or(STORAGE)?.remove("version");
            db.put(provider, value)?;
            db.write(file, false)?;
        }
    }
    Ok((guard, db))
}

fn save(
    file: &Path,
    provider: &str,
    slot: &str,
    before: Option<&Value>,
    next: Option<Value>,
) -> Result<()> {
    let (_guard, mut db) = locked(file, provider)?;
    if db.entry(slot).as_ref() != before {
        return Err(LOGIN);
    }
    let new = db.accounts.is_empty();
    if let Some(value) = next {
        db.put(slot, value)?;
    } else {
        db.accounts.remove(slot);
        db.profiles.remove(slot);
    }
    db.write(file, new)
}

pub(super) fn attach(
    request: &mut Value,
    name: &str,
    provider: &str,
    slot: Option<&str>,
    digest: &str,
    required: bool,
) -> Result<()> {
    let file = path(name, provider)?;
    if !required && slot.is_none() && !file.try_exists().map_err(|_| STORAGE)? {
        return Ok(());
    }
    let (_guard, db) = locked(&file, provider)?;
    let slot = slot
        .or_else(|| db.accounts.keys().next().map(String::as_str))
        .ok_or(LOGIN)?;
    let entry = db.entry(slot).ok_or(LOGIN)?;
    if entry["digest"] != digest {
        return Err(LOGIN);
    }
    request["alias"] = json!(name);
    request["account"] = json!(slot);
    request["session"] = entry;
    Ok(())
}

pub(super) fn update(request: &Value, auth: &Value) -> Result<()> {
    if auth.is_null() {
        return Ok(());
    }
    let before = &request["session"];
    let provider = request["provider"].as_str().ok_or(STORAGE)?;
    let slot = request["account"].as_str().ok_or(LOGIN)?;
    if !before.is_object() || !valid_slot(provider, slot) {
        return Err(LOGIN);
    }
    let file = path(request["alias"].as_str().ok_or(STORAGE)?, provider)?;
    let (_guard, mut db) = locked(&file, provider)?;
    let mut current = db.entry(slot).ok_or(LOGIN)?;
    if !should_write(before, &current, auth)? {
        return Ok(());
    }
    current["auth"] = auth.clone();
    db.put(slot, current)?;
    db.write(&file, false)
}

fn same_session(before: &Value, current: &Value) -> Result<()> {
    if before["profile"] != current["profile"] || before["digest"] != current["digest"] {
        return Err(LOGIN);
    }
    Ok(())
}

// Login/logout use strict CAS. Loader writes can race within a login, but
// must not undo a concurrent OAuth extension or revive a retired profile.
fn should_write(before: &Value, current: &Value, updated: &Value) -> Result<bool> {
    same_session(before, current)?;
    let saved = &current["auth"];
    if saved == updated {
        return Ok(false);
    }
    if saved != &before["auth"]
        && saved["type"] == "oauth"
        && updated["type"] == "oauth"
        && let (Some(disk), Some(next)) = (saved["expires"].as_u64(), updated["expires"].as_u64())
        && disk > next
    {
        return Ok(false);
    }
    Ok(true)
}

// The immutable profile ID is the lifetime of this lease. Logout removes
// the database entry before deleting the directory. A new login gets a
// different directory, and old waiters must revalidate after locking.
async fn rotation_lock(request: &Value) -> Result<fs::File> {
    let dir = profile(request)?.ok_or(LOGIN)?;
    let guard = super::private_lock(&dir.join(".rotation.lock")).map_err(|_| STORAGE)?;
    loop {
        match fs2::FileExt::try_lock_exclusive(&guard) {
            Ok(()) => break,
            Err(e) if e.raw_os_error() == fs2::lock_contended_error().raw_os_error() => {
                tokio::time::sleep(Duration::from_millis(25)).await
            }
            Err(_) => return Err(STORAGE),
        }
    }
    Ok(guard)
}

fn due(auth: &Value, lead: u64) -> bool {
    auth["expires"]
        .as_u64()
        .is_some_and(|t| t > 0 && u128::from(t) <= crate::share::now_unix_ms() + u128::from(lead))
}

/// Serialize both proactive and reactive exchanges, never the inference
/// request. Only a successful refresh may change the stored credential.
pub(super) async fn renew(
    supervisor: &super::supervisor::PluginSupervisor,
    name: &str,
    current: &super::Registration,
    request: &mut Value,
    forced: bool,
) -> Result<bool> {
    let auth = &request["session"]["auth"];
    if auth["type"] != "oauth" || auth["refresh"].as_str().is_none_or(str::is_empty) {
        return if forced { Err(LOGIN) } else { Ok(false) };
    }
    if !forced && !due(auth, 86_400_000) {
        return Ok(false);
    }
    let provider = request["provider"].as_str().ok_or(LOGIN)?;
    let slot = request["account"].as_str().ok_or(LOGIN)?;
    let mut params =
        json!({"alias":name,"account":slot,"provider":provider,"session":request["session"]});
    let lead = if forced {
        0
    } else {
        params["refreshPolicy"] = json!(true);
        let policy = supervisor
            .call(name, current, "providers", &params)
            .await?
            .receive()
            .await?;
        let Some(lead) = policy["lead"].as_u64() else {
            return Ok(false);
        };
        if !due(auth, lead) {
            return Ok(false);
        }
        params["refreshPolicy"] = json!(false);
        lead
    };
    let _guard = rotation_lock(request).await?;
    let disk = locked(&path(name, provider)?, provider)?
        .1
        .entry(slot)
        .ok_or(LOGIN)?;
    same_session(&request["session"], &disk)?;
    let latest = &disk["auth"];
    let changed = latest["access"] != auth["access"] || latest["refresh"] != auth["refresh"];
    let reuse = if forced {
        changed
    } else {
        !due(latest, lead) || (changed && !due(latest, 0))
    };
    request["session"] = disk;
    if reuse {
        return Ok(false);
    }
    if registration(name)? != *current {
        return Err(LOGIN);
    }
    params["session"] = request["session"].clone();
    params["refreshOnly"] = json!(true);
    if forced {
        params["session"]["auth"]["expires"] = json!(1);
    }
    let reply = supervisor
        .call(name, current, "providers", &params)
        .await?
        .receive()
        .await?;
    if reply["loginRequired"] == true {
        return Err(LOGIN);
    }
    let updated = &reply["updatedAuth"];
    if updated.is_null() {
        return Err(super::supervisor::FAILED);
    }
    update(request, updated)?;
    request["session"]["auth"] = updated.clone();
    Ok(true)
}

fn summary(entry: Option<&Value>) -> Value {
    json!({"logged_in":entry.is_some(),"expires":entry.and_then(|e|e["auth"]["expires"].as_u64())})
}

pub(super) async fn accounts(plugin: Named) -> Result<Value> {
    let name = plugin.name.clone();
    let digest = registration(&name)?.approval.sha256;
    let methods = super::provider::auth_methods(plugin).await?;
    let mut rows = Vec::new();
    for item in methods["providers"].as_array().ok_or(LOGIN)? {
        let provider = item["provider"].as_str().ok_or(LOGIN)?;
        let file = path(&name, provider)?;
        let (_guard, db) = locked(&file, provider)?;
        if db.accounts.is_empty() {
            rows.push(json!({"provider":provider,"account":provider,"configured":false,"type":null,"expires":null}));
        }
        for slot in db.accounts.keys() {
            let entry = db.entry(slot).ok_or(STORAGE)?;
            rows.push(json!({
                "provider":provider,"account":slot,"configured":entry["digest"]==digest,
                "type":entry["auth"]["type"],"expires":entry["auth"]["expires"].as_u64(),
            }));
        }
    }
    Ok(json!({"accounts":rows}))
}

pub(super) fn status(account: Account, logout: bool) -> Result<Value> {
    let file = path(&account.plugin.name, &account.provider)?;
    let slot = account.account.as_deref().unwrap_or(&account.provider);
    if !valid_slot(&account.provider, slot) {
        return Err(LOGIN);
    }
    let entry = if file.try_exists().map_err(|_| STORAGE)? {
        locked(&file, &account.provider)?.1.entry(slot)
    } else {
        None
    };
    if logout && let Some(previous) = entry.as_ref() {
        let dir = profile_dir(&file, previous)?;
        save(&file, &account.provider, slot, entry.as_ref(), None)?;
        if dir.try_exists().map_err(|_| STORAGE)? {
            fs::remove_dir_all(dir).map_err(|_| STORAGE)?;
        }
        return Ok(summary(None));
    }
    Ok(summary(entry.as_ref()))
}

fn input_text(file: &Path) -> Result<String> {
    use std::io::Read;
    let max = super::super::LIMIT as u64;
    if !file
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= max)
    {
        return Err(STORAGE);
    }
    let mut text = String::new();
    fs::File::open(file)
        .map_err(|_| STORAGE)?
        .take(max + 1)
        .read_to_string(&mut text)
        .map_err(|_| STORAGE)?;
    if text.len() as u64 > max {
        return Err(STORAGE);
    }
    Ok(text)
}

// Restore the original terminal mode even if the login deadline fires.
#[cfg(unix)]
fn no_echo() -> Result<impl Drop> {
    struct Restore(libc::termios);
    impl Drop for Restore {
        fn drop(&mut self) {
            // SAFETY: the saved attributes came from this terminal.
            unsafe {
                libc::tcsetattr(0, libc::TCSANOW, &self.0);
            }
        }
    }
    // SAFETY: tcgetattr initializes the structure on success.
    unsafe {
        let mut mode = std::mem::MaybeUninit::uninit();
        if libc::tcgetattr(0, mode.as_mut_ptr()) != 0 {
            return Err(LOGIN);
        }
        let mut mode = mode.assume_init();
        let restore = Restore(mode);
        mode.c_lflag &= !libc::ECHO;
        if libc::tcsetattr(0, libc::TCSANOW, &mode) != 0 {
            return Err(LOGIN);
        }
        Ok(restore)
    }
}
#[cfg(windows)]
fn no_echo() -> Result<impl Drop> {
    use windows_sys::Win32::System::Console::*;
    struct Restore(u32);
    impl Drop for Restore {
        fn drop(&mut self) {
            unsafe {
                SetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), self.0);
            }
        }
    }
    // SAFETY: use the process console handle only for its own mode.
    unsafe {
        let handle = GetStdHandle(STD_INPUT_HANDLE);
        let mut mode = 0;
        if GetConsoleMode(handle, &mut mode) == 0
            || SetConsoleMode(handle, mode & !ENABLE_ECHO_INPUT) == 0
        {
            return Err(LOGIN);
        }
        Ok(Restore(mode))
    }
}

fn display_prompt(prompt: &Value) -> Result<()> {
    if !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
        return Err("missing answer, use --input or --input-file");
    }
    let label = prompt["message"]
        .as_str()
        .or_else(|| prompt["key"].as_str())
        .ok_or(LOGIN)?;
    let options = prompt["options"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("/")
        })
        .unwrap_or_default();
    let hint = prompt["placeholder"].as_str().unwrap_or("");
    let text = format!("{label} {options} {hint}");
    if text.chars().any(char::is_control) {
        return Err(LOGIN);
    }
    eprint!("{}: ", text.trim());
    Ok(())
}

pub(super) async fn login(args: Login) -> Result<Value> {
    let name = &args.account.plugin.name;
    let provider = &args.account.provider;
    let registered = registration(name)?;
    let file = path(name, provider)?;
    let slot = args.account.account.as_deref().unwrap_or(provider);
    if !valid_slot(provider, slot) {
        return Err("invalid provider account");
    }
    let before = locked(&file, provider)?.1.entry(slot);
    let mut inputs: BTreeMap<String, String> = match args.input_file {
        Some(file) => serde_json::from_str(&input_text(&file)?)
            .map_err(|_| "expected a JSON object of string answers")?,
        None => BTreeMap::new(),
    };
    for item in args.input {
        let (key, value) = item.split_once('=').ok_or("expected --input key=value")?;
        inputs.insert(key.to_owned(), value.to_owned());
    }
    let import = args.import_file.as_deref().map(input_text).transpose()?;
    if args.auth_events {
        use std::io::Write;
        if std::io::stdout().is_terminal() {
            return Err(LOGIN);
        }
        println!("{}", json!({"inputs_read":true}));
        std::io::stdout().flush().map_err(|_| LOGIN)?;
    }
    let profile = tempfile::Builder::new()
        .prefix("oauth-")
        .tempdir_in(file.parent().ok_or(STORAGE)?)
        .map_err(|_| STORAGE)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(profile.path(), fs::Permissions::from_mode(0o700))
            .map_err(|_| STORAGE)?;
    }
    let profile_name = profile
        .path()
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(STORAGE)?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|_| STORAGE)?;
    let token = crate::share::generate_caller_key().map_err(|_| STORAGE)?;
    let request = json!({
        "account":slot,"inputs":inputs,"importText":import,
        "providerOptions":registered.provider_options,"profile":profile_name,
        "alias":name,"provider":provider,"login":args.method,
        "port":listener.local_addr().map_err(|_|STORAGE)?.port(),"token":token,
    });
    let deadline = tokio::time::Instant::now() + Duration::from_secs(300);
    let mut child = worker::start(
        &registered.approval,
        Some(&registered.runtime),
        request,
        deadline,
    )
    .await?;
    let prompt = async {
        let socket = tokio::select! {
            conn = listener.accept()=>conn.map_err(|_|LOGIN)?.0,
            _ = child.wait()=>return Err(LOGIN),
        };
        let mut reader = BufReader::new(socket);
        let mut input = BufReader::new(tokio::io::stdin());
        loop {
            let mut line = String::new();
            use tokio::io::AsyncReadExt;
            (&mut reader)
                .take(8192)
                .read_line(&mut line)
                .await
                .map_err(|_| LOGIN)?;
            let (proof, payload) = line.split_once(' ').ok_or(LOGIN)?;
            if proof != token {
                return Err(LOGIN);
            }
            let prompt: Value = serde_json::from_str(payload).map_err(|_| LOGIN)?;
            let done = prompt["done"] == true;
            let field = prompt["type"].is_string();
            let secret = std::io::stdin().is_terminal()
                && (prompt["type"] == "password" || prompt["method"] == "code");
            let _guard = secret.then(no_echo).transpose()?;
            if field {
                display_prompt(&prompt)?;
            } else if !done {
                let url = prompt["url"].as_str().ok_or(LOGIN)?;
                if !url.is_empty() {
                    let parsed = reqwest::Url::parse(url).map_err(|_| LOGIN)?;
                    if !(parsed.scheme() == "https"
                        || (parsed.scheme() == "http"
                            && matches!(
                                parsed.host_str(),
                                Some("localhost" | "127.0.0.1" | "[::1]")
                            )))
                        || !parsed.username().is_empty()
                        || parsed.password().is_some()
                        || url.contains(['\\', '"'])
                        || url.chars().any(|c| c.is_control() || c.is_whitespace())
                    {
                        return Err(LOGIN);
                    }
                    if !args.auth_events {
                        if !std::io::stderr().is_terminal() {
                            return Err("authorization link requires an interactive terminal");
                        }
                        eprintln!("Open this private authorization link: {url}");
                    }
                } else {
                    eprintln!("Complete sign-in in the plugin window.");
                }
                if args.auth_events {
                    use std::io::Write;
                    if std::io::stdout().is_terminal() {
                        return Err(LOGIN);
                    }
                    println!("{}", json!({"authorization":url,"method":prompt["method"]}));
                    std::io::stdout().flush().map_err(|_| LOGIN)?;
                }
            }
            let mut code = String::new();
            if field || prompt["method"] == "code" {
                (&mut input)
                    .take(8192)
                    .read_line(&mut code)
                    .await
                    .map_err(|_| LOGIN)?;
                if !code.ends_with('\n') && (code.is_empty() || code.len() >= 8192) {
                    return Err(LOGIN);
                }
                if secret {
                    eprintln!();
                }
            }
            reader
                .get_mut()
                .write_all(format!("{}\n", json!(code.trim_end_matches(['\r', '\n']))).as_bytes())
                .await
                .map_err(|_| LOGIN)?;
            if done {
                break Ok(());
            }
        }
    };
    tokio::time::timeout_at(deadline, prompt)
        .await
        .map_err(|_| LOGIN)??;
    let result = worker::finish(&mut child, deadline)
        .await
        .map_err(|_| LOGIN)?;
    if registration(name)? != registered {
        return Err(LOGIN);
    }
    let entry =
        json!({"profile":profile_name,"digest":registered.approval.sha256,"auth":result["auth"]});
    save(&file, provider, slot, before.as_ref(), Some(entry.clone()))?;
    let _ = profile.keep();
    if let Some(old) = before {
        fs::remove_dir_all(profile_dir(&file, &old)?).map_err(|_| STORAGE)?;
    }
    Ok(summary(Some(&entry)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_updates_preserve_freshness_and_session_identity() {
        let before = json!({"profile":"oauth-a","digest":"d","auth":{"type":"oauth","expires":10}});
        let mut disk = before.clone();
        disk["auth"] = json!({"type":"oauth","expires":30,"access":"new"});
        assert!(!should_write(&before, &disk, &disk["auth"]).unwrap());
        assert!(!should_write(&before, &disk, &json!({"type":"oauth","expires":20})).unwrap());
        assert!(
            should_write(
                &before,
                &disk,
                &json!({"type":"oauth","expires":30,"access":"different"})
            )
            .unwrap()
        );
        assert!(should_write(&before, &disk, &json!({"type":"api","key":"different"})).unwrap());
        for key in ["profile", "digest"] {
            let mut replaced = disk.clone();
            replaced[key] = json!("other");
            assert_eq!(should_write(&before, &replaced, &disk["auth"]), Err(LOGIN));
        }
    }

    #[cfg(unix)]
    #[test]
    fn private_lock_repairs_only_regular_owned_files() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("existing");
        fs::write(&file, "").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        let link = dir.path().join("link");
        symlink(&file, &link).unwrap();
        assert!(super::super::private_lock(&link).is_err());
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o644);
        super::super::private_lock(&file).unwrap();
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
}
