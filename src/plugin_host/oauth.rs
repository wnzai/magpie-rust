use super::{Named, Result, registration, state_path, worker};
use crate::{paths, share::hash_key_hex};
use serde_json::{Value, json};
use std::{fs, io::IsTerminal, path::PathBuf, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const STORAGE: &str = "cannot safely access local plugin credentials";
pub(super) const LOGIN: &str = "plugin sign-in expired or unavailable, run plugin host login again";

#[derive(clap::Args)]
pub(in crate::plugin) struct Account {
    #[command(flatten)]
    plugin: Named,
    #[arg(long)]
    provider: String,
}

#[derive(clap::Args)]
pub(in crate::plugin) struct Login {
    #[command(flatten)]
    account: Account,
    /// Zero-based index in auth-methods.
    #[arg(long, default_value_t = 0)]
    method: usize,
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

pub(super) fn credentials(name: &str, provider: &str, digest: &str) -> Result<Value> {
    let entry = read(&path(name, provider)?)?.ok_or(LOGIN)?;
    if entry["digest"] != digest || entry["auth"]["type"] != "oauth" {
        return Err(LOGIN);
    }
    Ok(entry)
}

// Compare the snapshot under a lock so an old worker cannot undo a logout or newer login.
pub(super) fn save(
    path: &std::path::Path,
    before: Option<&Value>,
    next: Option<Value>,
) -> Result<()> {
    let lock = path.with_extension("lock");
    if lock.symlink_metadata().is_ok_and(|meta| !meta.is_file()) {
        return Err(STORAGE);
    }
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock)
        .map_err(|_| STORAGE)?;
    fs2::FileExt::lock_exclusive(&file).map_err(|_| STORAGE)?;
    if read(path)?.as_ref() != before {
        return Err(LOGIN);
    }
    if let Some(value) = next {
        let bytes = serde_json::to_vec(&value).map_err(|_| STORAGE)?;
        if bytes.len() > super::super::LIMIT {
            return Err(STORAGE);
        }
        paths::write_atomic(path, &bytes, before.is_none(), Some(0o600)).map_err(|_| STORAGE)?;
    } else if before.is_some() {
        fs::remove_file(path).map_err(|_| STORAGE)?;
    }
    Ok(())
}

pub(super) fn update(request: &Value, auth: &Value) -> Result<()> {
    if auth.is_null() {
        return Ok(());
    }
    let before = &request["session"];
    if !before.is_object() || auth["type"] != "oauth" {
        return Err(LOGIN);
    }
    let file = path(
        request["alias"].as_str().ok_or(STORAGE)?,
        request["provider"].as_str().ok_or(STORAGE)?,
    )?;
    let mut next = before.clone();
    next["auth"] = auth.clone();
    save(&file, Some(before), Some(next))
}

fn summary(entry: Option<&Value>) -> Value {
    json!({"logged_in":entry.is_some(),"expires":entry.and_then(|e|e["auth"]["expires"].as_u64())})
}

pub(super) fn status(account: Account, logout: bool) -> Result<Value> {
    let file = path(&account.plugin.name, &account.provider)?;
    let entry = read(&file)?;
    if logout && let Some(previous) = entry.as_ref() {
        let dir = profile_dir(&file, previous)?;
        save(&file, entry.as_ref(), None)?;
        if dir.try_exists().map_err(|_| STORAGE)? {
            fs::remove_dir_all(dir).map_err(|_| STORAGE)?;
        }
        return Ok(summary(None));
    }
    Ok(summary(entry.as_ref()))
}

pub(super) async fn login(args: Login) -> Result<Value> {
    let name = &args.account.plugin.name;
    let provider = &args.account.provider;
    let registered = registration(name)?;
    let file = path(name, provider)?;
    let before = read(&file)?;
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
    let request = json!({"providerOptions":registered.provider_options,"profile":profile_name,"alias":name,"provider":provider,"login":args.method,"port":listener.local_addr().map_err(|_|STORAGE)?.port(),"token":token});
    let deadline = tokio::time::Instant::now() + Duration::from_secs(300);
    let mut child = worker::start(&registered.approval, request, deadline).await?;
    let prompt = async {
        let socket = tokio::select! {
            conn = listener.accept()=>conn.map_err(|_|LOGIN)?.0,
            _ = child.wait()=>return Err(LOGIN),
        };
        let mut reader = BufReader::new(socket);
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
        let url = prompt["url"].as_str().ok_or(LOGIN)?;
        if !url.is_empty() {
            let parsed = reqwest::Url::parse(url).map_err(|_| LOGIN)?;
            if !(parsed.scheme() == "https"
                || (parsed.scheme() == "http"
                    && matches!(parsed.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))))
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
        let mut code = String::new();
        if prompt["method"] == "code" {
            if std::io::stdin().is_terminal() {
                return Err("supply the authorization code on redirected stdin to prevent echo");
            }
            let mut input = BufReader::new(tokio::io::stdin().take(8192));
            input.read_line(&mut code).await.map_err(|_| LOGIN)?;
            if code.trim().is_empty() {
                return Err(LOGIN);
            }
        }
        reader
            .get_mut()
            .write_all(format!("{}\n", json!(code.trim())).as_bytes())
            .await
            .map_err(|_| LOGIN)?;
        Ok(())
    };
    tokio::time::timeout_at(deadline, prompt)
        .await
        .map_err(|_| LOGIN)??;
    let result = worker::finish(&mut child, deadline)
        .await
        .map_err(|_| LOGIN)?;
    if result["auth"]["type"] != "oauth" || registration(name)? != registered {
        return Err(LOGIN);
    }
    let entry =
        json!({"profile":profile_name,"digest":registered.approval.sha256,"auth":result["auth"]});
    save(&file, before.as_ref(), Some(entry.clone()))?;
    let _ = profile.keep();
    if let Some(old) = before {
        fs::remove_dir_all(profile_dir(&file, &old)?).map_err(|_| STORAGE)?;
    }
    Ok(summary(Some(&entry)))
}
