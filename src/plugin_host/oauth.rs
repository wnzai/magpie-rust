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
        || slot
            .split_once('#')
            .is_some_and(|(id, s)| id == provider && super::super::safe_name(s))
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

fn lock_file(lock: &Path) -> Result<fs::File> {
    if lock.symlink_metadata().is_ok_and(|meta| !meta.is_file()) {
        return Err(STORAGE);
    }
    fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock)
        .map_err(|_| STORAGE)
}

// Migration and per-slot compare-and-swap share one short file lock. A
// concurrent update to a different account is retained on every write.
fn locked(file: &Path, provider: &str) -> Result<(fs::File, Accounts)> {
    let guard = lock_file(&file.with_extension("lock"))?;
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
    let mut next = before.clone();
    next["auth"] = auth.clone();
    save(&file, provider, slot, Some(before), Some(next))
}

async fn rotation_lock(file: &Path, slot: &str) -> Result<fs::File> {
    let guard = lock_file(&file.with_extension(format!("{}.refresh", hash_key_hex(slot))))?;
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

// A new request may see the expired marker while a rejected token is
// being rotated. Wait for that writer before attempting proactive refresh.
pub(super) async fn wait_for_rotation(request: &mut Value) -> Result<()> {
    if request["session"]["auth"]["expires"] != 1 {
        return Ok(());
    }
    let provider = request["provider"].as_str().ok_or(LOGIN)?;
    let slot = request["account"].as_str().ok_or(LOGIN)?;
    let file = path(request["alias"].as_str().ok_or(LOGIN)?, provider)?;
    let _guard = rotation_lock(&file, slot).await?;
    let current = locked(&file, provider)?.1.entry(slot).ok_or(LOGIN)?;
    if current["profile"] != request["session"]["profile"]
        || current["digest"] != request["session"]["digest"]
    {
        return Err(LOGIN);
    }
    request["session"] = current;
    Ok(())
}

// Only one process may rotate a rejected token. Do not hold the database
// lock across Bun I/O: logout and updates to other slots must remain possible.
pub(super) async fn stale(request: &mut Value) -> Result<Option<fs::File>> {
    let name = request["alias"].as_str().ok_or(LOGIN)?;
    let provider = request["provider"].as_str().ok_or(LOGIN)?;
    let slot = request["account"].as_str().ok_or(LOGIN)?;
    let before = &request["session"];
    if before["auth"]["type"] != "oauth"
        || before["auth"]["refresh"].as_str().is_none_or(str::is_empty)
    {
        return Err(LOGIN);
    }
    let file = path(name, provider)?;
    let guard = rotation_lock(&file, slot).await?;
    let current = locked(&file, provider)?.1.entry(slot).ok_or(LOGIN)?;
    if current["profile"] != before["profile"] || current["digest"] != before["digest"] {
        return Err(LOGIN);
    }
    if current["auth"]["access"] != before["auth"]["access"]
        || current["auth"]["refresh"] != before["auth"]["refresh"]
    {
        request["session"] = current;
        return Ok(None);
    }
    let mut expired = current["auth"].clone();
    expired["expires"] = json!(1);
    request["session"] = current;
    update(request, &expired)?;
    request["session"]["auth"] = expired;
    Ok(Some(guard))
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
    let mut child = worker::start(&registered.approval, request, deadline).await?;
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
                        || url.chars().any(char::is_control)
                    {
                        return Err(LOGIN);
                    }
                    if !std::io::stderr().is_terminal() {
                        return Err("authorization link requires an interactive terminal");
                    }
                    eprintln!("Open this private authorization link: {url}");
                } else {
                    eprintln!("Complete sign-in in the plugin window.");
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
