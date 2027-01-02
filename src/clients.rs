//! Reversible endpoint overrides. The marker lives next to the file because
//! some clients reject unknown JSON keys. Never put credentials in the marker.
use crate::{Cli, Command, status};
use clap::{Args, Parser};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    env, fs, io,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU8, Ordering},
};

const EXPLICIT_LISTEN_UNKNOWN: u8 = 0;
const EXPLICIT_LISTEN_NO: u8 = 1;
const EXPLICIT_LISTEN_YES: u8 = 2;
static EXPLICIT_LISTEN_ENV: AtomicU8 = AtomicU8::new(EXPLICIT_LISTEN_UNKNOWN);

pub(crate) fn set_explicit_listen_env(explicit: bool) {
    EXPLICIT_LISTEN_ENV.store(
        if explicit {
            EXPLICIT_LISTEN_YES
        } else {
            EXPLICIT_LISTEN_NO
        },
        Ordering::Relaxed,
    );
}

fn is_explicit_listen_env() -> bool {
    match EXPLICIT_LISTEN_ENV.load(Ordering::Relaxed) {
        EXPLICIT_LISTEN_YES => true,
        EXPLICIT_LISTEN_NO => false,
        _ => env::var_os("MAGPIE_RUST_LISTEN").is_some_and(|v| !v.is_empty()),
    }
}

#[derive(Args)]
pub struct Client {
    #[arg(value_parser=["claude","codex","opencode","gemini","all"])]
    pub client: String,
    /// Print raw machine-readable JSON instead of the human checklist.
    #[arg(long)]
    pub json: bool,
    /// Explicit gateway listen address (overrides active gateway detection and MAGPIE_RUST_LISTEN).
    #[arg(long)]
    pub listen: Option<SocketAddr>,
}
#[derive(Args)]
pub struct Rewire {
    /// Exact old gateway address, as recorded in the existing binding.
    #[arg(long)]
    pub from: SocketAddr,
    /// New fixed loopback gateway address.
    #[arg(long)]
    pub to: SocketAddr,
    /// Preview eligible bindings without writing files.
    #[arg(long, visible_alias = "preview")]
    pub dry_run: bool,
    /// Confirm ownership of older markers whose recorded route matches this registry.
    #[arg(long)]
    pub adopt_legacy: bool,
    /// Print machine-readable results without configuration contents.
    #[arg(long)]
    pub json: bool,
}
mod codex_restore;
mod gemini_env;
mod json_restore;
mod rewire;
pub(crate) use json_restore::canonical_numbers;
pub(crate) use rewire::run as rewire;

fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

#[cfg(unix)]
fn read_mode(path: &Path) -> io::Result<Option<u32>> {
    use std::os::unix::fs::PermissionsExt;
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => Ok(Some(meta.permissions().mode() & 0o777)),
        Ok(_) => Err(io::Error::other("refusing a symlink or non-file")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

#[cfg(not(unix))]
fn read_mode(_path: &Path) -> io::Result<Option<u32>> {
    Ok(None)
}

fn sidecar_mode(orig_mode: Option<u32>) -> Option<u32> {
    orig_mode.map(|m| m & 0o600)
}

fn normalize_for_lock(path: &Path) -> PathBuf {
    let mut tail = Vec::new();
    let mut cur = path.to_path_buf();
    loop {
        if let Ok(canon) = fs::canonicalize(&cur) {
            let mut out = canon;
            for part in tail.into_iter().rev() {
                out.push(part);
            }
            return out;
        }
        let Some(name) = cur.file_name().map(|n| n.to_os_string()) else {
            return path.to_path_buf();
        };
        tail.push(name);
        if !cur.pop() {
            return path.to_path_buf();
        }
    }
}

// A binding belongs to the registry path that created it, not merely to a
// model name or port that another isolated instance could also use.
pub(crate) fn registry_owner() -> Option<String> {
    crate::registry::registry_path()
        .map(|path| digest(normalize_for_lock(&path).as_os_str().as_encoded_bytes()))
}

struct ClientLockGuard {
    _file: fs::File,
}

fn lock_dir_for(home: Option<&Path>, client_path: &Path) -> PathBuf {
    if let Some(h) = home {
        return h.join(".config").join("magpie-rust").join("locks");
    }
    if let Some(cfg) = crate::setup::config_path() {
        return cfg.parent().unwrap_or(Path::new(".")).join("locks");
    }
    client_path
        .parent()
        .unwrap_or(Path::new("."))
        .join(".magpie-rust-locks")
}

// Integration tests spawn the normal CLI, so cfg(test) alone is insufficient.
// Resolve existing ancestors too: the client directory may itself be a link.
fn check_test_path(path: &Path) -> io::Result<()> {
    let root = match env::var_os("MAGPIE_RUST_TEST_SANDBOX") {
        Some(root) => PathBuf::from(root),
        None if cfg!(test) => env::temp_dir(),
        None => return Ok(()),
    };
    let root = fs::canonicalize(root)?;
    let absolute = std::path::absolute(path)?;
    for ancestor in absolute.ancestors() {
        match fs::canonicalize(ancestor) {
            Ok(dir) if dir.starts_with(&root) && root.parent().is_some() => return Ok(()),
            Ok(_) => break,
            Err(e) if e.kind() == io::ErrorKind::NotFound && ancestor.file_name().is_some() => {
                continue;
            }
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        "refusing client path outside test sandbox",
    ))
}

fn lock_client_path(
    home: Option<&Path>,
    client_path: &Path,
    key: &Path,
) -> io::Result<ClientLockGuard> {
    check_test_path(client_path)?;
    let lock_dir = lock_dir_for(home, client_path);
    check_test_path(&lock_dir)?;
    fs::create_dir_all(&lock_dir)
        .map_err(|e| io::Error::new(e.kind(), crate::paths::display_io_error(&e, &lock_dir)))?;
    let lock_path = lock_dir.join(format!(
        "{}.lock",
        digest(key.as_os_str().as_encoded_bytes())
    ));
    let file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .map_err(|e| io::Error::new(e.kind(), crate::paths::display_io_error(&e, &lock_path)))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(fs::Permissions::from_mode(0o600));
    }
    fs2::FileExt::lock_exclusive(&file)
        .map_err(|e| io::Error::new(e.kind(), crate::paths::display_io_error(&e, &lock_path)))?;
    Ok(ClientLockGuard { _file: file })
}

fn write_with_mode(path: &Path, data: &[u8], new: bool, mode: Option<u32>) -> io::Result<()> {
    check_test_path(path)?;
    crate::paths::write_atomic(path, data, new, mode)
        .map_err(|e| io::Error::new(e.kind(), crate::paths::display_io_error(&e, path)))
}

pub fn write(path: &Path, data: &[u8], new: bool) -> io::Result<()> {
    write_with_mode(path, data, new, None)
}
fn read(p: &Path) -> io::Result<Option<Vec<u8>>> {
    let resolved = crate::paths::resolve_file(p)?;
    if resolved.is_symlink {
        return Err(io::Error::other(format!(
            "refusing symlink to client backup or marker: {}",
            p.display()
        )));
    }
    resolved.exists.then(|| fs::read(p)).transpose()
}

fn apply_line_endings(text: String, crlf: bool) -> String {
    if !crlf {
        return text;
    }
    text.replace("\r\n", "\n").replace('\n', "\r\n")
}

fn patch(
    name: &str,
    original: Option<&[u8]>,
    addr: SocketAddr,
    target: Option<&str>,
) -> io::Result<Vec<u8>> {
    if matches!(name, "codex" | "codex-profile") {
        return patch_codex(name, original, addr, target, true);
    }
    let installed = serialized_patch(name, original, addr, target)?;
    if matches!(name, "claude" | "gemini" | "opencode")
        && let Some(bytes) = original.filter(|b| !b.iter().all(u8::is_ascii_whitespace))
    {
        return json_restore::wire_settings(name, target, bytes, &installed)
            .map_err(io::Error::other);
    }
    Ok(installed)
}

// Older markers hash a rendering that replaced values and the entire
// standard provider table. Reproduce it only when verifying legacy wiring.
fn patch_codex(
    name: &str,
    original: Option<&[u8]>,
    addr: SocketAddr,
    target: Option<&str>,
    preserve_decor: bool,
) -> io::Result<Vec<u8>> {
    use toml_edit::{DocumentMut, Item, Table, TableLike, Value};
    let raw = std::str::from_utf8(original.unwrap_or_default())
        .map_err(|_| io::Error::other("expected UTF-8 TOML"))?;
    let mut doc = raw
        .parse::<DocumentMut>()
        .map_err(|_| io::Error::other("invalid Codex TOML"))?;
    let set = |table: &mut dyn TableLike, key: &str, mut value: Value| {
        if let Some(slot) = table.get_mut(key) {
            if preserve_decor && let Some(old) = slot.as_value() {
                *value.decor_mut() = old.decor().clone();
            }
            *slot = Item::Value(value);
        } else {
            table.insert(key, Item::Value(value));
        }
    };
    let base = format!("http://{addr}");
    if name == "codex-profile" || target.is_some() {
        if let Some(m) = target.filter(|m| !m.ends_with("/*")) {
            set(doc.as_table_mut(), "model", m.into());
        }
        set(doc.as_table_mut(), "model_provider", "magpie-rust".into());
        if !doc.contains_key("model_providers") {
            let mut mp = Table::new();
            mp.set_implicit(true);
            doc["model_providers"] = Item::Table(mp);
        }
        let standard = doc["model_providers"].is_table();
        let providers = doc["model_providers"]
            .as_table_like_mut()
            .ok_or_else(|| io::Error::other("Codex model_providers must be a table"))?;
        let fields = [
            ("name", Value::from("Magpie-Rust")),
            ("base_url", format!("{base}/v1").into()),
            ("wire_api", "responses".into()),
            ("requires_openai_auth", false.into()),
        ];
        if !providers.contains_key("magpie-rust") || (standard && !preserve_decor) {
            providers.insert("magpie-rust", Item::Table(Table::new()));
        }
        let entry = providers
            .get_mut("magpie-rust")
            .and_then(Item::as_table_like_mut)
            .ok_or_else(|| io::Error::other("Codex model_providers.magpie-rust must be a table"))?;
        if standard {
            // Keep the old field allowlist: never activate unrelated credentials
            // or headers from a previous provider at the new endpoint.
            let extra: Vec<_> = entry
                .iter()
                .filter(|(key, _)| !fields.iter().any(|(k, _)| k == key))
                .map(|(key, _)| key.to_owned())
                .collect();
            for key in extra {
                entry.remove(&key);
            }
        }
        for (key, value) in fields {
            set(entry, key, value);
        }
    } else {
        set(
            doc.as_table_mut(),
            "openai_base_url",
            format!("{base}/v1").into(),
        );
    }
    let out = apply_line_endings(
        format!("# Magpie-Rust managed endpoint\n{doc}"),
        raw.contains("\r\n"),
    );
    Ok(out.into_bytes())
}

// Retain the old representation to verify markers from earlier installations.
fn serialized_patch(
    name: &str,
    original: Option<&[u8]>,
    addr: SocketAddr,
    target: Option<&str>,
) -> io::Result<Vec<u8>> {
    let base = format!("http://{addr}");
    if matches!(name, "codex" | "codex-profile") {
        return patch_codex(name, original, addr, target, false);
    }
    if name == "gemini-env" {
        let raw = std::str::from_utf8(original.unwrap_or_default())
            .map_err(|_| io::Error::other("expected UTF-8 .env"))?;
        let crlf = raw.contains("\r\n");
        let nl = if crlf { "\r\n" } else { "\n" };
        let mut lines: Vec<String> = raw
            .lines()
            .filter(|l| {
                let t = l.trim();
                !t.starts_with("GOOGLE_GEMINI_BASE_URL=") && !t.starts_with("GEMINI_API_KEY=")
            })
            .map(str::to_owned)
            .collect();
        lines.push(format!("GOOGLE_GEMINI_BASE_URL={base}"));
        if target.is_some() {
            let has_key = raw.lines().any(|l| {
                l.trim()
                    .strip_prefix("GEMINI_API_KEY=")
                    .is_some_and(|v| !v.trim().is_empty())
            });
            if has_key {
                if let Some(line) = raw
                    .lines()
                    .find(|l| l.trim().starts_with("GEMINI_API_KEY="))
                {
                    lines.push(line.to_owned());
                }
            } else {
                lines.push("GEMINI_API_KEY=magpie-rust-local".into());
            }
        }
        let mut out = lines.join(nl);
        out.push_str(nl);
        return Ok(out.into_bytes());
    }
    if name == "opencode"
        && let Some(orig_bytes) = original.filter(|b| !b.iter().all(u8::is_ascii_whitespace))
        && serde_json::from_slice::<Value>(orig_bytes).is_err()
    {
        let mut text = std::str::from_utf8(orig_bytes)
            .map_err(|_| io::Error::other("expected UTF-8 JSON/JSONC"))?
            .to_owned();
        let set_jsonc = |src: &str, keys: &[&str], val: Value| -> io::Result<String> {
            crate::mcp_client::jsonc::set_path(src, keys, &val).map_err(io::Error::other)
        };
        for provider in ["openai", "anthropic"] {
            text = set_jsonc(
                &text,
                &["provider", provider, "options", "baseURL"],
                json!(format!("{base}/v1")),
            )?;
        }
        if let Some(m) = target {
            text = set_jsonc(
                &text,
                &["provider", "magpie-rust", "npm"],
                json!("@ai-sdk/openai-compatible"),
            )?;
            text = set_jsonc(
                &text,
                &["provider", "magpie-rust", "name"],
                json!("Magpie-Rust"),
            )?;
            text = set_jsonc(
                &text,
                &["provider", "magpie-rust", "options", "baseURL"],
                json!(format!("{base}/v1")),
            )?;
            text = set_jsonc(
                &text,
                &["provider", "magpie-rust", "options", "apiKey"],
                json!("magpie-rust-local"),
            )?;
            text = set_jsonc(
                &text,
                &["provider", "magpie-rust", "models", m],
                json!({ "name": m }),
            )?;
            text = set_jsonc(&text, &["model"], json!(format!("magpie-rust/{m}")))?;
        }
        return Ok(text.into_bytes());
    }
    let slice = original
        .filter(|b| !b.iter().all(u8::is_ascii_whitespace))
        .unwrap_or(b"{}");
    let mut doc: Value = if name == "gemini" {
        let text = std::str::from_utf8(slice)
            .map_err(|_| io::Error::other("Gemini settings.json must be UTF-8 JSON"))?;
        if text.starts_with('\u{feff}') {
            return Err(io::Error::other(
                "Gemini settings.json starts with an unsupported UTF-8 BOM (line 1, column 1); Gemini CLI cannot read this file",
            ));
        }
        if let Some(offset) = crate::mcp_client::jsonc::trailing_comma_offset(text) {
            let (line, column) = text[..offset].chars().fold((1, 1), |(line, column), ch| {
                if ch == '\n' {
                    (line + 1, 1)
                } else {
                    (line, column + 1)
                }
            });
            return Err(io::Error::other(format!(
                "Gemini settings.json contains an unsupported trailing comma (line {line}, column {column}); Gemini CLI accepts comments but requires valid JSON commas"
            )));
        }
        crate::mcp_client::jsonc::parse_value(text).map_err(|err| {
            io::Error::other(format!(
                "Gemini settings.json is not valid JSON (line and column unavailable: {err}); Gemini CLI cannot read it"
            ))
        })?
    } else {
        serde_json::from_slice(slice)?
    };
    let claude_has_cred = doc.get("env").and_then(Value::as_object).is_some_and(|e| {
        e.contains_key("ANTHROPIC_API_KEY") || e.contains_key("ANTHROPIC_AUTH_TOKEN")
    });
    fn set_path(doc: &mut Value, keys: &[&str], value: Value) -> io::Result<()> {
        let mut node = doc;
        for k in keys {
            node = node
                .as_object_mut()
                .ok_or_else(|| io::Error::other("expected JSON object"))?
                .entry(*k)
                .or_insert(json!({}));
        }
        *node = value;
        Ok(())
    }
    if name == "claude" {
        // Ensure loopback traffic to the local gateway bypasses any shell HTTP_PROXY/HTTPS_PROXY.
        let merged_no_proxy = |existing: Option<&str>| -> String {
            let mut entries: Vec<String> = existing
                .unwrap_or_default()
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
            for host in ["127.0.0.1", "localhost", "::1"] {
                if !entries.iter().any(|e| e.eq_ignore_ascii_case(host)) {
                    entries.push(host.to_owned());
                }
            }
            entries.join(",")
        };
        let existing_upper = doc
            .get("env")
            .and_then(|e| e.get("NO_PROXY"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let existing_lower = doc
            .get("env")
            .and_then(|e| e.get("no_proxy"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        set_path(&mut doc, &["env", "ANTHROPIC_BASE_URL"], json!(base))?;
        set_path(
            &mut doc,
            &["env", "NO_PROXY"],
            json!(merged_no_proxy(existing_upper.as_deref())),
        )?;
        if existing_lower.is_some() {
            set_path(
                &mut doc,
                &["env", "no_proxy"],
                json!(merged_no_proxy(existing_lower.as_deref())),
            )?;
        }
        if let Some(m) = target {
            if !m.ends_with("/*") {
                set_path(&mut doc, &["env", "ANTHROPIC_MODEL"], json!(m))?;
            }
            set_path(
                &mut doc,
                &["env", "CLAUDE_CODE_ENABLE_GATEWAY_MODEL_DISCOVERY"],
                json!("1"),
            )?;
            // When Magpie-Rust injects upstream provider credentials, suppress any
            // external apiKeyHelper while wired so Claude Code does not fail or hit
            // auth conflicts; `.magpie-rust.bak` restores apiKeyHelper byte-for-byte on disconnect.
            if let Some(obj) = doc.as_object_mut() {
                obj.remove("apiKeyHelper");
            }
            if !claude_has_cred {
                set_path(
                    &mut doc,
                    &["env", "ANTHROPIC_AUTH_TOKEN"],
                    json!("magpie-rust-local"),
                )?;
            }
            let lower = m.to_ascii_lowercase();
            let recognized_claude = lower.contains("claude-") || m.ends_with("/*");
            if !recognized_claude {
                set_path(
                    &mut doc,
                    &["env", "CLAUDE_CODE_MAX_CONTEXT_TOKENS"],
                    json!("200000"),
                )?;
                let behaves_as = if lower.contains("haiku") {
                    "claude-haiku-4-5"
                } else if lower.contains("sonnet") {
                    "claude-sonnet-4-6"
                } else {
                    "claude-opus-5-5"
                };
                let new_option = json!({
                    "model": m,
                    "label": m,
                    "description": "Magpie-Rust gateway route",
                    "behavesAs": behaves_as,
                });
                let mut merged_options = vec![new_option];
                if let Some(existing) = doc
                    .get("modelPicker")
                    .and_then(|mp| mp.get("options"))
                    .and_then(Value::as_array)
                {
                    for item in existing {
                        if item.get("model").and_then(Value::as_str) != Some(m) {
                            merged_options.push(item.clone());
                        }
                    }
                }
                set_path(
                    &mut doc,
                    &["modelPicker", "options"],
                    Value::Array(merged_options),
                )?;
            }
        }
    } else if name == "gemini" {
        set_path(
            &mut doc,
            &["security", "auth", "selectedType"],
            json!("gemini-api-key"),
        )?;
        if let Some(m) = target {
            set_path(&mut doc, &["model", "name"], json!(m))?;
        }
    } else {
        for provider in ["openai", "anthropic"] {
            set_path(
                &mut doc,
                &["provider", provider, "options", "baseURL"],
                json!(format!("{base}/v1")),
            )?;
        }
        if let Some(m) = target {
            set_path(
                &mut doc,
                &["provider", "magpie-rust", "npm"],
                json!("@ai-sdk/openai-compatible"),
            )?;
            set_path(
                &mut doc,
                &["provider", "magpie-rust", "name"],
                json!("Magpie-Rust"),
            )?;
            set_path(
                &mut doc,
                &["provider", "magpie-rust", "options", "baseURL"],
                json!(format!("{base}/v1")),
            )?;
            set_path(
                &mut doc,
                &["provider", "magpie-rust", "options", "apiKey"],
                json!("magpie-rust-local"),
            )?;
            set_path(
                &mut doc,
                &["provider", "magpie-rust", "models", m],
                json!({ "name": m }),
            )?;
            set_path(&mut doc, &["model"], json!(format!("magpie-rust/{m}")))?;
        }
    }
    let crlf = original.is_some_and(|b| b.windows(2).any(|w| w == b"\r\n"));
    let out = apply_line_endings(serde_json::to_string_pretty(&doc)?, crlf);
    Ok(out.into_bytes())
}

struct File {
    name: &'static str,
    path: PathBuf,
    write_path: PathBuf,
    is_symlink: bool,
    backup: PathBuf,
    marker: PathBuf,
    before: Option<Vec<u8>>,
    before_mode: Option<u32>,
    saved: Option<Vec<u8>>,
    backup_mode: Option<u32>,
    meta: Option<Value>,
    meta_raw: Option<Vec<u8>>,
    marker_mode: Option<u32>,
    parent_existed: bool,
}
impl File {
    fn load(name: &'static str, path: PathBuf) -> io::Result<Self> {
        Self::load_with_migration(name, path, true)
    }

    fn load_with_migration(name: &'static str, path: PathBuf, migrate: bool) -> io::Result<Self> {
        let file = Self::load_path(name, path, migrate)?;
        if name != "codex" {
            return Ok(file);
        }
        let profile = file.path.with_file_name("magpie-rust.config.toml");
        // Keep tracking the same file even if the user edits the base config.
        if file.meta.is_some() || file.saved.is_some() {
            return Ok(file);
        }
        if profile
            .with_extension("toml.magpie-rust.json")
            .try_exists()?
            || profile
                .with_extension("toml.magpie-rust.bak")
                .try_exists()?
        {
            return Self::load_path("codex-profile", profile, migrate);
        }
        let Some(raw) = file.before.as_deref() else {
            return Ok(file);
        };
        let Some(doc) = std::str::from_utf8(raw)
            .ok()
            .and_then(|s| s.parse::<toml_edit::DocumentMut>().ok())
        else {
            return Ok(file);
        };
        if doc
            .get("model_provider")
            .is_some_and(|p| !matches!(p.as_str(), Some("openai" | "magpie-rust")))
        {
            return Self::load_path("codex-profile", profile, migrate);
        }
        Ok(file)
    }

    fn load_path(name: &'static str, path: PathBuf, migrate: bool) -> io::Result<Self> {
        check_test_path(&path)?;
        if migrate {
            crate::legacy::migrate_client_backup(&path)?;
        }
        let suffix = |s: &str| {
            let mut p = path.as_os_str().to_owned();
            p.push(s);
            PathBuf::from(p)
        };
        let backup = suffix(".magpie-rust.bak");
        let marker = suffix(".magpie-rust.json");
        let saved = read(&backup)?;
        let backup_mode = if saved.is_some() {
            read_mode(&backup)?
        } else {
            None
        };
        let meta_raw = read(&marker)?;
        let marker_mode = if meta_raw.is_some() {
            read_mode(&marker)?
        } else {
            None
        };
        let meta = meta_raw
            .as_deref()
            .map(serde_json::from_slice)
            .transpose()?;
        let parent_existed = path.parent().is_some_and(Path::exists);
        let resolved = crate::paths::resolve_file(&path)?;
        let before = if resolved.exists {
            Some(fs::read(&resolved.write_path)?)
        } else {
            None
        };
        let before_mode = if resolved.exists {
            read_mode(&resolved.write_path)?
        } else {
            None
        };
        Ok(Self {
            name,
            path,
            write_path: resolved.write_path,
            is_symlink: resolved.is_symlink,
            backup,
            marker,
            before,
            before_mode,
            saved,
            backup_mode,
            meta,
            meta_raw,
            marker_mode,
            parent_existed,
        })
    }
    fn verify_unchanged(&self) -> io::Result<()> {
        check_test_path(&self.path)?;
        if read(&self.marker)? != self.meta_raw || read(&self.backup)? != self.saved {
            return Err(io::Error::other("binding sidecars changed"));
        }
        let current = crate::paths::resolve_file(&self.path)?;
        if current.write_path != self.write_path || current.is_symlink != self.is_symlink {
            return Err(io::Error::other("configuration changed"));
        }
        let current_bytes = if current.exists {
            Some(fs::read(&current.write_path)?)
        } else {
            None
        };
        if current_bytes != self.before {
            return Err(io::Error::other("configuration changed"));
        }
        Ok(())
    }
    fn target_mode(&self) -> Option<u32> {
        self.meta
            .as_ref()
            .and_then(|m| m.get("mode"))
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .map(|m| m & 0o777)
            .or(self.before_mode)
    }
    fn intact(&self) -> bool {
        self.meta.as_ref().is_some_and(|m| {
            m["managed"] == "magpie-rust"
                && self
                    .before
                    .as_deref()
                    .is_some_and(|b| digest(b) == m["installed"])
                && self
                    .saved
                    .as_deref()
                    .is_some_and(|b| digest(b) == m["original"])
                && (m["existed"] == true
                    || (m["existed"] == false && self.saved.as_deref() == Some(b"")))
        })
    }
    /// Client settings changed since connect, but the backup and marker are
    /// as written. Rebuilds what connect wrote from the backup and the
    /// marker's listen and target, checks it against the recorded digest, and
    /// returns the file with managed settings put back and other changes kept.
    /// Any check that fails refuses; older markers that cannot be verified too.
    fn drift_restore(&self) -> Result<json_restore::Restored, String> {
        const BACKUP: &str = "configuration or backup changed; review .magpie-rust.bak and run `magpie-rust doctor` before restoring";
        let meta = self.meta.as_ref().ok_or(BACKUP)?;
        let saved = self.saved.as_deref().ok_or(BACKUP)?;
        let existed = meta["existed"].as_bool().ok_or(BACKUP)?;
        if self.name == "codex-profile"
            || (!existed && !saved.is_empty())
            || meta["managed"] != "magpie-rust"
            || digest(saved) != meta["original"]
        {
            return Err(BACKUP.into());
        }
        let Some(current) = self.before.as_deref() else {
            return Err("client configuration was removed after connect; nothing was restored. Review .magpie-rust.bak, then remove the .magpie-rust.* files beside it".into());
        };
        let listen: SocketAddr = meta["listen"]
            .as_str()
            .and_then(|s| s.parse().ok())
            .ok_or(BACKUP)?;
        let target = match meta.get("target").map(Value::as_str) {
            None | Some(Some("passthrough")) => None,
            Some(Some(t)) => Some(t),
            Some(None) => return Err(BACKUP.into()),
        };
        let original = existed.then_some(saved);
        let mut installed = patch(self.name, original, listen, target).map_err(|_| BACKUP)?;
        if digest(&installed) != meta["installed"] {
            installed =
                serialized_patch(self.name, original, listen, target).map_err(|_| BACKUP)?;
        }
        if digest(&installed) != meta["installed"] {
            return Err("client configuration changed since connect and this connection cannot be verified; review .magpie-rust.bak and restore it by hand".into());
        }
        match self.name {
            "claude" | "opencode" | "gemini" => {
                json_restore::restore_client(self.name, target, original, &installed, current)
            }
            "codex" => codex_restore::restore(original, &installed, current),
            "gemini-env" => gemini_env::restore(original, &installed, current),
            _ => Err(BACKUP.into()),
        }
    }
    /// Why a managed file is not intact, for status and doctor.
    fn drift(&self) -> Option<Value> {
        if (self.meta.is_none() && self.saved.is_none()) || self.intact() {
            return None;
        }
        Some(match self.drift_restore() {
            Ok(_) => {
                json!({"state":"modified","message":"disconnect restores Magpie-Rust's settings and keeps your other changes"})
            }
            Err(e) => json!({"state":"conflict","message":e}),
        })
    }
    fn ensure_writable(&self) -> io::Result<()> {
        if self.name == "codex-profile" && self.before.is_some() && self.meta.is_none() {
            return Err(io::Error::other(
                "refusing to overwrite existing magpie-rust.config.toml",
            ));
        }
        if self.before.is_none() {
            return Ok(());
        }
        crate::paths::ensure_writable(&self.write_path).map_err(|err| {
            if matches!(
                err.kind(),
                io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
            ) {
                let fix = format_permission_fix(std::slice::from_ref(&self.write_path));
                io::Error::new(err.kind(), format!("{err}. {fix}"))
            } else {
                err
            }
        })
    }
    fn rebind_error(&self) -> io::Error {
        if self.drift_restore().is_ok() {
            let client = if self.name == "gemini-env" {
                "gemini"
            } else {
                self.name
            };
            io::Error::other(format!(
                "configuration changed since connect. Run `magpie-rust disconnect {client}` first to keep your other changes, then bind again"
            ))
        } else {
            io::Error::other(
                "configuration or backup changed. Review .magpie-rust.bak and run `magpie-rust doctor` before restoring",
            )
        }
    }

    fn check_registry_owner(&self) -> io::Result<()> {
        if let Some(owner) = self.meta.as_ref().and_then(|m| m.get("registry_owner"))
            && owner.as_str() != registry_owner().as_deref()
        {
            return Err(io::Error::other(
                "binding belongs to another gateway registry",
            ));
        }
        Ok(())
    }

    fn preflight_write(&self) -> io::Result<()> {
        self.check_registry_owner()?;
        self.check_codex_profile()?;
        self.verify_unchanged()?;
        self.ensure_writable()?;
        if (self.meta.is_some() || self.saved.is_some()) && !self.intact() {
            return Err(self.rebind_error());
        }
        if self.name == "gemini-env" {
            gemini_env::validate(
                self.saved
                    .as_deref()
                    .or(self.before.as_deref())
                    .unwrap_or_default(),
            )
            .map_err(io::Error::other)?;
        }
        self.preflight_write_dirs()
    }

    fn preflight_write_dirs(&self) -> io::Result<()> {
        let write_dir = self.write_path.parent().unwrap_or(Path::new("."));
        crate::paths::preflight_dir_writable(write_dir)
            .map_err(|e| io::Error::new(e.kind(), crate::paths::display_io_error(&e, write_dir)))?;
        let sidecar_dir = self.path.parent().unwrap_or(Path::new("."));
        if sidecar_dir != write_dir {
            crate::paths::preflight_dir_writable(sidecar_dir).map_err(|e| {
                io::Error::new(e.kind(), crate::paths::display_io_error(&e, sidecar_dir))
            })?;
        }
        Ok(())
    }
    fn preflight_disconnect(&self) -> io::Result<()> {
        self.verify_unchanged()?;
        let existed = self.meta.as_ref().is_some_and(|m| m["existed"] == true);
        if existed {
            self.ensure_writable()?;
            let write_dir = self.write_path.parent().unwrap_or(Path::new("."));
            crate::paths::preflight_dir_writable(write_dir).map_err(|e| {
                io::Error::new(e.kind(), crate::paths::display_io_error(&e, write_dir))
            })?;
            let sidecar_dir = self.path.parent().unwrap_or(Path::new("."));
            if sidecar_dir != write_dir {
                crate::paths::preflight_dir_writable(sidecar_dir).map_err(|e| {
                    io::Error::new(e.kind(), crate::paths::display_io_error(&e, sidecar_dir))
                })?;
            }
        } else {
            if self.is_symlink {
                return Err(io::Error::other("refusing to remove a symlink"));
            }
            let sidecar_dir = self.path.parent().unwrap_or(Path::new("."));
            crate::paths::preflight_dir_writable(sidecar_dir).map_err(|e| {
                io::Error::new(e.kind(), crate::paths::display_io_error(&e, sidecar_dir))
            })?;
        }
        Ok(())
    }
    fn check_codex_profile(&self) -> io::Result<()> {
        if self.name == "codex"
            && self.meta.is_some()
            && self
                .before
                .as_deref()
                .and_then(|b| std::str::from_utf8(b).ok())
                .is_some_and(|s| s.contains("# BEGIN Magpie-Rust managed profile"))
        {
            return Err(io::Error::other(
                "legacy Codex profile detected. Run `magpie-rust disconnect codex` and bind Codex again to create magpie-rust.config.toml",
            ));
        }
        if self.name == "codex-profile" {
            let raw = fs::read_to_string(self.path.with_file_name("config.toml"))?;
            let doc = raw
                .parse::<toml_edit::DocumentMut>()
                .map_err(|_| io::Error::other("invalid Codex TOML"))?;
            if doc.get("profile").and_then(|p| p.as_str()) == Some("magpie-rust")
                || doc
                    .get("profiles")
                    .and_then(|p| p.get("magpie-rust"))
                    .is_some()
            {
                return Err(io::Error::other(
                    "existing legacy Codex profile magpie-rust conflicts with the new profile",
                ));
            }
        }
        Ok(())
    }

    fn plan(&self, connect: bool, addr: SocketAddr, preview: bool) -> io::Result<Option<Vec<u8>>> {
        if connect {
            self.check_codex_profile()?;
        }
        if self.meta.is_some() || self.saved.is_some() {
            if !self.intact() && !connect && self.name != "codex-profile" {
                let restored = self.drift_restore().map_err(io::Error::other)?;
                if !preview {
                    self.preflight_disconnect()?;
                }
                return Ok(Some(match restored {
                    json_restore::Restored::Write(bytes) => {
                        if preview {
                            return Ok(Some(bytes));
                        }
                        self.ensure_writable()?;
                        let dir = self.write_path.parent().unwrap_or(Path::new("."));
                        crate::paths::preflight_dir_writable(dir).map_err(|e| {
                            io::Error::new(e.kind(), crate::paths::display_io_error(&e, dir))
                        })?;
                        bytes
                    }
                    // An empty plan writes the backup back, or removes a file
                    // connect created.
                    json_restore::Restored::Remove => Vec::new(),
                }));
            }
            if !self.intact() {
                return Err(self.rebind_error());
            }
            if connect && self.meta.as_ref().unwrap()["listen"] != addr.to_string() {
                return Err(io::Error::other(
                    "run `magpie-rust disconnect all` before changing the gateway address",
                ));
            }
            if !connect && !preview {
                self.preflight_disconnect()?;
            }
            return Ok((!connect).then(Vec::new));
        }
        if connect {
            self.preflight_write()?;
        }
        connect
            .then(|| patch(self.name, self.before.as_deref(), addr, None))
            .transpose()
    }
    /// `route` is the agent's gateway route before and after this binding.
    fn apply_target(
        &self,
        addr: SocketAddr,
        target: Option<&str>,
        route: Option<(Option<&str>, &str)>,
    ) -> io::Result<()> {
        self.check_codex_profile()?;
        self.ensure_writable()?;
        let owner = registry_owner();
        if self.meta.is_some() || self.saved.is_some() {
            if !self.intact() {
                return Err(self.rebind_error());
            }
            let existed = self.meta.as_ref().unwrap()["existed"] == true;
            let original = self.saved.as_deref().unwrap_or_default();
            let orig_mode = existed.then(|| self.target_mode()).flatten();
            let patched = patch(self.name, existed.then_some(original), addr, target)?;
            let mut meta = json!({
                "managed": "magpie-rust",
                "listen": addr,
                "existed": existed,
                "original": digest(original),
                "installed": digest(&patched),
                "target": target.unwrap_or("passthrough"),
            });
            if let Some(m) = orig_mode {
                meta["mode"] = json!(m);
            }
            let old = self.meta.as_ref().unwrap();
            if let Some(owner) = owner {
                meta["registry_owner"] = json!(owner);
            }
            match (old.get("route"), route) {
                // A repeated binding keeps the route from before the first one.
                (Some(first), Some((_, wrote))) if first.is_object() => {
                    let mut kept = first.clone();
                    kept["wrote"] = json!(wrote);
                    meta["route"] = kept;
                }
                // A file wired by `connect` alone never touched the route,
                // so the route now is still the one from before.
                (None, Some((before, wrote))) if old.get("target").is_none() => {
                    meta["route"] = json!({"before": before, "wrote": wrote});
                }
                // An older binding left no record: there is nothing to go back to.
                _ => {}
            }
            write_with_mode(&self.write_path, &patched, false, orig_mode)?;
            write_with_mode(
                &self.marker,
                &serde_json::to_vec(&meta)?,
                false,
                sidecar_mode(orig_mode),
            )?;
            return Ok(());
        }
        let original = self.before.as_deref().unwrap_or_default();
        let orig_mode = self.before_mode;
        let sidecar = sidecar_mode(orig_mode);
        let patched = patch(self.name, self.before.as_deref(), addr, target)?;
        let mut meta = json!({
            "managed": "magpie-rust",
            "listen": addr,
            "existed": self.before.is_some(),
            "original": digest(original),
            "installed": digest(&patched),
            "target": target.unwrap_or("passthrough"),
        });
        if let Some(m) = orig_mode {
            meta["mode"] = json!(m);
        }
        if let Some(owner) = owner {
            meta["registry_owner"] = json!(owner);
        }
        if let Some((before, wrote)) = route {
            meta["route"] = json!({"before": before, "wrote": wrote});
        }
        write_with_mode(&self.backup, original, true, sidecar)?;
        if let Err(err) = write_with_mode(&self.marker, &serde_json::to_vec(&meta)?, true, sidecar)
        {
            let _ = fs::remove_file(&self.backup);
            return Err(err);
        }
        if let Err(err) =
            write_with_mode(&self.write_path, &patched, self.before.is_none(), orig_mode)
        {
            let _ = fs::remove_file(&self.marker);
            let _ = fs::remove_file(&self.backup);
            return Err(err);
        }
        Ok(())
    }
    fn apply(&self, connect: bool, data: &[u8], addr: SocketAddr) -> io::Result<()> {
        if connect || !data.is_empty() || self.meta.as_ref().is_some_and(|m| m["existed"] == true) {
            self.ensure_writable()?;
        }
        if connect {
            let original = self.before.as_deref().unwrap_or_default();
            let orig_mode = self.before_mode;
            let sidecar = sidecar_mode(orig_mode);
            let mut meta = json!({"managed":"magpie-rust","listen":addr,"existed":self.before.is_some(),"original":digest(original),"installed":digest(data)});
            if let Some(owner) = registry_owner() {
                meta["registry_owner"] = json!(owner);
            }
            if let Some(m) = orig_mode {
                meta["mode"] = json!(m);
            }
            write_with_mode(&self.backup, original, true, sidecar)?;
            if let Err(err) =
                write_with_mode(&self.marker, &serde_json::to_vec(&meta)?, true, sidecar)
            {
                let _ = fs::remove_file(&self.backup);
                return Err(err);
            }
            if let Err(err) =
                write_with_mode(&self.write_path, data, self.before.is_none(), orig_mode)
            {
                let _ = fs::remove_file(&self.marker);
                let _ = fs::remove_file(&self.backup);
                return Err(err);
            }
        } else {
            if !data.is_empty() {
                // Drift-aware restore: managed settings back, other changes kept.
                write_with_mode(&self.write_path, data, false, self.target_mode())?;
            } else if self.meta.as_ref().unwrap()["existed"] == true {
                write_with_mode(
                    &self.write_path,
                    self.saved.as_ref().unwrap(),
                    false,
                    self.target_mode(),
                )?;
            } else {
                if self.is_symlink {
                    return Err(io::Error::other("refusing to remove a symlink"));
                }
                fs::remove_file(&self.path)?;
            }
            fs::remove_file(&self.marker)?;
            fs::remove_file(&self.backup)?;
        }
        Ok(())
    }
}

pub fn run(
    home: Option<PathBuf>,
    action: Option<(Client, bool)>,
    clients_only: bool,
    json_output: bool,
    preview: bool,
) -> Result<(), String> {
    let mode = action.as_ref().map(|(_, connect)| *connect);
    let data = match action {
        Some((client, false)) => crate::registry::reset_with_routes(preview, |routes| {
            report_with(
                home,
                Some((client, false)),
                clients_only,
                preview,
                Some(routes),
            )
        })?,
        action => report(home, action, clients_only, preview)?,
    };
    if json_output {
        println!("{data}");
    } else if let Some(names) = data["would_restore"].as_array() {
        println!("Preview only. No files changed.");
        if names.is_empty() {
            println!("No client bindings to restore.");
        }
        for name in names.iter().filter_map(Value::as_str) {
            println!("  Would restore {name}");
        }
        for note in data["client_notices"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            println!("  {note}");
        }
    } else {
        print!("{}", format_human(&data, mode, clients_only));
    }
    Ok(())
}

/// Runs `doctor`, printing the full checklist or JSON report, and returns
/// `Ok(true)` when no `✗`-level errors were detected or `Ok(false)` when at least
/// one `✗`-level error was found (so the CLI exits non-zero).
pub fn run_doctor(
    home: Option<PathBuf>,
    clients_only: bool,
    json_output: bool,
    preview: bool,
) -> Result<bool, String> {
    // Windows debug builds can exhaust the main thread's stack while
    // probing upstreams. Keep the full report on a sized stack and leave
    // output and exit handling on the calling thread.
    #[cfg(windows)]
    let data = std::thread::Builder::new()
        .name("doctor".into())
        .stack_size(8 * 1024 * 1024)
        .spawn(move || report(home, None, clients_only, preview))
        .map_err(|e| e.to_string())?
        .join()
        .map_err(|_| "doctor report failed".to_owned())??;
    #[cfg(not(windows))]
    let data = report(home, None, clients_only, preview)?;
    if json_output {
        println!("{data}");
    } else {
        print!("{}", format_human(&data, None, clients_only));
    }
    Ok(!doctor_has_errors(&data, clients_only))
}

pub fn doctor_has_errors(data: &Value, clients_only: bool) -> bool {
    if data["client_write_errors"].is_object() {
        return true;
    }
    if clients_only {
        return false;
    }
    let port_conflict =
        data["gateway_pid"].is_null() && data["port_available"].as_bool() == Some(false);
    let unconfigured = data["configured"].as_bool() == Some(false);
    let registry_error = data["registry_error"].is_string();
    let config_dir_error = data["config_dir_error"].is_string();
    let upstream_proxy_error = data["upstream_proxy_error"].is_string();
    let upstream_unreachable = data["upstreams"]
        .as_array()
        .is_some_and(|list| list.iter().any(|u| u["reachable"] == false));
    port_conflict
        || unconfigured
        || registry_error
        || config_dir_error
        || upstream_proxy_error
        || upstream_unreachable
}

fn format_human(data: &Value, mode: Option<bool>, clients_only: bool) -> String {
    let mut out = String::new();
    let listen = data["listen"].as_str().unwrap_or("127.0.0.1:8787");
    let order = ["claude", "codex", "opencode", "gemini"];
    match mode {
        Some(true) => {
            out.push_str(&format!("Magpie-Rust Connect ({listen})\n"));
            if let Some(clients) = data["clients"].as_object() {
                for name in order {
                    if let Some(connected) = clients.get(name).and_then(Value::as_bool) {
                        let mark = if connected { "✓" } else { "✗" };
                        out.push_str(&format!(
                            "  {mark} {name:<9} connected (backup saved to .magpie-rust.bak)\n"
                        ));
                    }
                }
            }
            if let Some(launch) = data["launch"].as_str() {
                out.push_str(&format!("\nLaunch:\n  {launch}\n"));
            }
            if let Some(notices) = data["client_notices"].as_array() {
                for notice in notices.iter().filter_map(Value::as_str) {
                    out.push_str(&format!("  {notice}\n"));
                }
            }
            if data["gateway_running"].as_bool() == Some(true) {
                out.push_str(&format!(
                    "\nGateway is already running on http://{listen} — ready to use.\n\nNext:\n  magpie-rust doctor\n"
                ));
            } else if listen != "127.0.0.1:8787" {
                out.push_str(&format!(
                    "\nNext:\n  magpie-rust up --listen {listen} && magpie-rust doctor\n"
                ));
            } else {
                out.push_str("\nNext:\n  magpie-rust up && magpie-rust doctor\n");
            }
        }
        Some(false) => {
            out.push_str(&format!("Magpie-Rust Disconnect ({listen})\n"));
            if let Some(clients) = data["clients"].as_object() {
                let restored = data["restored"].as_object();
                for name in order {
                    if clients.contains_key(name) {
                        let did_restore = restored
                            .and_then(|r| r.get(name))
                            .and_then(Value::as_bool)
                            .unwrap_or(true);
                        if did_restore && name == "codex" && data["codex_edits_preserved"] == true {
                            out.push_str(&format!(
                                "  ✓ {name:<9} disconnected (later edits preserved)\n"
                            ));
                        } else if did_restore {
                            out.push_str(&format!(
                                "  ✓ {name:<9} disconnected (original config restored)\n"
                            ));
                        } else {
                            out.push_str(&format!("  · {name:<9} not connected (skipped)\n"));
                        }
                    }
                }
            }
            if let Some(notices) = data["client_notices"].as_array() {
                for notice in notices.iter().filter_map(Value::as_str) {
                    out.push_str(&format!("  {notice}\n"));
                }
            }
            out.push_str("\nNext:\n  magpie-rust doctor\n");
        }
        None => {
            out.push_str(&format!("Magpie-Rust Doctor ({listen})\n"));
            if !clients_only {
                out.push_str("\nGateway:\n");
                let port_ok = data["port_available"].as_bool().unwrap_or(false);
                if let Some(pid) = data["gateway_pid"].as_u64() {
                    out.push_str(&format!("  ✓ Gateway running on {listen} (PID {pid})\n"));
                    if data["version_mismatch"].as_bool() == Some(true) {
                        let msg = crate::background::format_version_mismatch_warning(
                            data["daemon_version"].as_str(),
                            data["cli_version"]
                                .as_str()
                                .unwrap_or(crate::background::CLI_VERSION),
                        );
                        out.push_str(&format!("  ⚠ {msg}\n"));
                    }
                } else if port_ok {
                    out.push_str(&format!("  ✓ Port {listen} is available\n"));
                } else {
                    let owner = data["port_owner"]
                        .as_str()
                        .unwrap_or("an unidentified listener.");
                    out.push_str(&format!("  ✗ Port {listen} is already in use by {owner}\n"));
                }
                let totals = &data["usage_ledger"]["totals"];
                if let Some(requests) = totals["requests"].as_u64() {
                    out.push_str(&format!(
                        "  · Persisted usage: {requests} requests, {} successes, {} errors\n",
                        totals["success"], totals["errors"]
                    ));
                }
                if let Some(notice) = data["stale_cleanup_notice"].as_str() {
                    out.push_str(&format!("  · {notice}\n"));
                }
                let configured = data["configured"].as_bool().unwrap_or(false);
                let registry_error = data["registry_error"].as_str();
                if configured {
                    out.push_str("  ✓ Upstream configured\n");
                } else if registry_error.is_none() {
                    out.push_str("  ✗ No upstream or provider configured\n");
                }
                if let Some(err) = registry_error {
                    out.push_str(&format!("  ✗ {err}\n"));
                }
                if let Some(err) = data["config_dir_error"].as_str() {
                    out.push_str(&format!("  ✗ {err}\n"));
                }
                if let Some(err) = data["upstream_proxy_error"].as_str() {
                    out.push_str(&format!("  ✗ {err}\n"));
                } else if let Some(proxy) = data["upstream_proxy"].as_str() {
                    out.push_str(&format!(
                        "  ✓ Upstream proxy: {proxy} (loopback bypassed)\n"
                    ));
                } else if let Some(hint) = data["upstream_proxy_hint"].as_str() {
                    out.push_str(&format!("  · {hint}\n"));
                }
                if data["registry_permissions_insecure"].as_bool() == Some(true) {
                    let mode = data["registry_mode"].as_str().unwrap_or("non-0600");
                    out.push_str(&format!(
                        "  ! magpie.json has insecure permissions ({mode}); expected 0600\n"
                    ));
                }
                if let Some(oauth_list) = data["oauth_providers"].as_array()
                    && !oauth_list.is_empty()
                {
                    out.push_str("\nOAuth Subscriptions:\n");
                    for p in oauth_list {
                        let name = p["name"].as_str().unwrap_or("-");
                        let oa = &p["oauth"];
                        let kind = oa["provider"].as_str().unwrap_or("oauth");
                        let st = oa["status"].as_str().unwrap_or("unknown");
                        let exp =
                            crate::oauth::format_expires_in(oa["expires_in_seconds"].as_i64());
                        let health = oa["refresh_health"]["state"].as_str().unwrap_or("ready");
                        let err_suffix = oa["refresh_health"]["last_error_code"]
                            .as_str()
                            .map(|c| format!(" ({c})"))
                            .unwrap_or_default();
                        let needs_attn = matches!(st, "expired" | "missing" | "refresh_required")
                            || matches!(health, "relogin_required" | "degraded" | "missing");
                        let icon = if p["enabled"].as_bool() == Some(false) {
                            "·"
                        } else if needs_attn {
                            "!"
                        } else {
                            "✓"
                        };
                        out.push_str(&format!(
                            "  {icon} {name:<16} {kind:<8} status:{st:<15} exp:{exp:<12} refresh:{health}{err_suffix}\n"
                        ));
                    }
                }
                if let Some(upstreams) = data["upstreams"].as_array()
                    && !upstreams.is_empty()
                {
                    out.push_str("\nUpstreams:\n");
                    for u in upstreams {
                        let url = u["url"].as_str().unwrap_or("(unknown)");
                        let label = u["provider"]
                            .as_str()
                            .map(|p| format!("{p}  {url}"))
                            .unwrap_or_else(|| url.to_owned());
                        let missing_env = u["missing_api_key_env"].as_str();
                        if u["reachable"] == true {
                            let ms = u["connect_ms"]
                                .as_f64()
                                .map(|v| format!(" ({v:.1} ms)"))
                                .unwrap_or_default();
                            let via = u["via_proxy"]
                                .as_str()
                                .map(|p| format!(" via {p}"))
                                .unwrap_or_default();
                            if let Some(env_name) = missing_env {
                                out.push_str(&format!(
                                    "  ! {label}{via}{ms} (missing env var {env_name})\n"
                                ));
                            } else {
                                out.push_str(&format!("  ✓ {label}{via}{ms}\n"));
                            }
                        } else {
                            let err = u["error"].as_str().unwrap_or("unreachable");
                            if let Some(env_name) = missing_env {
                                out.push_str(&format!(
                                    "  ✗ {label} ({err}; missing env var {env_name})\n"
                                ));
                            } else {
                                out.push_str(&format!("  ✗ {label} ({err})\n"));
                            }
                        }
                    }
                }
            }
            if let Some(clients) = data["clients"].as_object() {
                let mismatches = data
                    .get("client_port_mismatches")
                    .and_then(Value::as_object);
                let paths = data.get("client_paths").and_then(Value::as_object);
                out.push_str("\nClients:\n");
                for name in order {
                    if let Some(active) = clients.get(name).and_then(Value::as_bool) {
                        let path_suffix = paths
                            .and_then(|p| p.get(name))
                            .and_then(Value::as_str)
                            .map(|p| format!(" ({p})"))
                            .unwrap_or_default();
                        if active {
                            out.push_str(&format!("  ✓ {name:<9} connected{path_suffix}\n"));
                        } else if let Some(wired) =
                            mismatches.and_then(|m| m.get(name)).and_then(Value::as_str)
                        {
                            if data["gateway_running"].as_bool() == Some(false) {
                                out.push_str(&format!(
                                    "  ! {name:<9} points to http://{wired} (gateway not running; default is http://{listen}){path_suffix}\n"
                                ));
                            } else {
                                out.push_str(&format!(
                                    "  ! {name:<9} points to http://{wired} (gateway is on http://{listen}){path_suffix}\n"
                                ));
                            }
                        } else if let Some(c) = data["client_conflicts"].get(name) {
                            let mark = if c["state"] == "conflict" { "✗" } else { "!" };
                            out.push_str(&format!(
                                "  {mark} {name:<9} {} since connect: {}{path_suffix}\n",
                                if c["state"] == "conflict" {
                                    "conflict"
                                } else {
                                    "modified"
                                },
                                c["message"].as_str().unwrap_or_default()
                            ));
                        } else {
                            out.push_str(&format!("  ✗ {name:<9} not connected\n"));
                        }
                    }
                }
                if let Some(errors) = data["client_write_errors"].as_object() {
                    for (name, error) in errors {
                        out.push_str(&format!(
                            "  ✗ {name}: {}\n",
                            error.as_str().unwrap_or_default()
                        ));
                    }
                }
                if let Some(notices) = data["client_notices"].as_array() {
                    for notice in notices.iter().filter_map(Value::as_str) {
                        out.push_str(&format!("  {notice}\n"));
                    }
                }
            }
            let fixes: Vec<&str> = data["fixes"]
                .as_array()
                .map(|a| a.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            if fixes.is_empty() {
                out.push_str("\nAll checks passed.\n");
            } else {
                out.push_str("\nNext steps:\n");
                for fix in fixes {
                    out.push_str(&format!("  {fix}\n"));
                }
            }
        }
    }
    out
}

type ClientPaths = [(&'static str, PathBuf); 5];

fn has_magpie_sidecars(path: &Path) -> bool {
    let suffix = |s: &str| {
        let mut p = path.as_os_str().to_owned();
        p.push(s);
        PathBuf::from(p)
    };
    suffix(".magpie-rust.json").symlink_metadata().is_ok()
        || suffix(".magpie-rust.bak").symlink_metadata().is_ok()
}

fn resolve_opencode_path(dir: &Path) -> (PathBuf, Option<String>) {
    let jsonc_path = dir.join("opencode.jsonc");
    let json_path = dir.join("opencode.json");
    let jsonc_exists = jsonc_path.exists();
    let json_exists = json_path.exists();
    // A removed managed file must still be reported by doctor and disconnect.
    if !jsonc_exists && has_magpie_sidecars(&jsonc_path) && !has_magpie_sidecars(&json_path) {
        return (jsonc_path, None);
    }
    if !json_exists && has_magpie_sidecars(&json_path) && !has_magpie_sidecars(&jsonc_path) {
        return (json_path, None);
    }
    if jsonc_exists && json_exists {
        if !has_magpie_sidecars(&jsonc_path) && has_magpie_sidecars(&json_path) {
            let note = format!(
                "Note: both {} and {} exist; keeping already-managed {} (set OPENCODE_CONFIG to override).",
                jsonc_path.display(),
                json_path.display(),
                json_path.display()
            );
            return (json_path, Some(note));
        }
        let note = format!(
            "Note: both {} and {} exist; using {} to match OpenCode/MCP priority (set OPENCODE_CONFIG to override).",
            jsonc_path.display(),
            json_path.display(),
            jsonc_path.display()
        );
        return (jsonc_path, Some(note));
    }
    if jsonc_exists {
        (jsonc_path, None)
    } else {
        (json_path, None)
    }
}

fn client_files(
    home: Option<PathBuf>,
    explicit_listen: Option<SocketAddr>,
) -> Result<(SocketAddr, ClientPaths, Option<String>), String> {
    let isolated = home.is_some();
    let var = |key: &str| {
        env::var_os(key)
            .filter(|p| !p.is_empty() && !isolated)
            .map(PathBuf::from)
    };
    let root = home
        .or_else(|| var("HOME"))
        .or_else(|| var("USERPROFILE"))
        .ok_or("set --home")?;
    let addr = match explicit_listen {
        Some(listen) => listen,
        None => env::var("MAGPIE_RUST_LISTEN")
            .unwrap_or_else(|_| "127.0.0.1:8787".into())
            .parse::<SocketAddr>()
            .map_err(|_| "invalid MAGPIE_RUST_LISTEN")?,
    };
    let gemini_dir = var("GEMINI_CONFIG_DIR").unwrap_or_else(|| root.join(".gemini"));
    let (opencode_path, opencode_notice) = if let Some(explicit) = var("OPENCODE_CONFIG") {
        (explicit, None)
    } else {
        let dir = var("OPENCODE_CONFIG_DIR").unwrap_or_else(|| {
            var("XDG_CONFIG_HOME")
                .unwrap_or_else(|| root.join(".config"))
                .join("opencode")
        });
        resolve_opencode_path(&dir)
    };
    let files = [
        (
            "claude",
            var("CLAUDE_CONFIG_DIR")
                .unwrap_or_else(|| root.join(".claude"))
                .join("settings.json"),
        ),
        (
            "codex",
            var("CODEX_HOME")
                .unwrap_or_else(|| root.join(".codex"))
                .join("config.toml"),
        ),
        ("opencode", opencode_path),
        ("gemini", gemini_dir.join("settings.json")),
        ("gemini-env", gemini_dir.join(".env")),
    ];
    Ok((addr, files, opencode_notice))
}

fn matches_client(entry_name: &str, client: &str) -> bool {
    client == "all" || entry_name == client || (client == "gemini" && entry_name == "gemini-env")
}

/// Snapshot of a client config file and its `.magpie-rust.*` sidecars captured
/// before a mutation so any failure in a multi-file wire, disconnect, or
/// registry persist can roll every touched client back byte-for-byte.
struct FileSnapshot {
    path: PathBuf,
    write_path: PathBuf,
    is_symlink: bool,
    backup: PathBuf,
    marker: PathBuf,
    before: Option<Vec<u8>>,
    before_mode: Option<u32>,
    saved: Option<Vec<u8>>,
    backup_mode: Option<u32>,
    meta_raw: Option<Vec<u8>>,
    marker_mode: Option<u32>,
    parent_existed: bool,
}

impl FileSnapshot {
    // Never roll back a file that failed verification before our first write.
    fn verified(file: &File) -> io::Result<Self> {
        file.verify_unchanged()?;
        Ok(Self {
            path: file.path.clone(),
            write_path: file.write_path.clone(),
            is_symlink: file.is_symlink,
            backup: file.backup.clone(),
            marker: file.marker.clone(),
            before: file.before.clone(),
            before_mode: file.before_mode,
            saved: file.saved.clone(),
            backup_mode: file.backup_mode,
            meta_raw: file.meta_raw.clone(),
            marker_mode: file.marker_mode,
            parent_existed: file.parent_existed,
        })
    }

    fn rollback(&self) {
        match &self.before {
            Some(bytes) => {
                let _ = write_with_mode(&self.write_path, bytes, false, self.before_mode);
            }
            None => {
                if !self.is_symlink {
                    let _ = fs::remove_file(&self.path);
                }
            }
        }
        match &self.saved {
            Some(bytes) => {
                let _ = write_with_mode(&self.backup, bytes, false, self.backup_mode);
            }
            None => {
                let _ = fs::remove_file(&self.backup);
            }
        }
        match &self.meta_raw {
            Some(bytes) => {
                let _ = write_with_mode(&self.marker, bytes, false, self.marker_mode);
            }
            None => {
                let _ = fs::remove_file(&self.marker);
            }
        }
        if !self.parent_existed
            && let Some(parent) = self.path.parent()
        {
            let _ = fs::remove_dir(parent);
        }
    }
}

/// Holds client file locks and rollback snapshots for a pending client wiring
/// batch. Dropping the transaction without calling [`Self::commit`] restores
/// every touched client file and removes any newly created `.magpie-rust.*`
/// sidecars.
pub(crate) struct ClientWireTransaction {
    _locks: Vec<ClientLockGuard>,
    snapshots: Vec<FileSnapshot>,
    notices: Vec<String>,
    committed: bool,
}

impl ClientWireTransaction {
    pub(crate) fn commit(mut self) {
        self.committed = true;
        for notice in &self.notices {
            println!("{notice}");
        }
    }

    pub(crate) fn rollback(mut self) {
        self.rollback_in_place();
        self.committed = true;
    }

    fn apply_file(
        &mut self,
        file: &File,
        apply: impl FnOnce() -> io::Result<()>,
    ) -> Result<(), String> {
        self.snapshots
            .push(FileSnapshot::verified(file).map_err(|err| format!("{}: {err}", file.name))?);
        apply().map_err(|err| format!("{}: {err}", file.name))
    }

    fn rollback_in_place(&mut self) {
        for snap in self.snapshots.iter().rev() {
            snap.rollback();
        }
    }
}

impl Drop for ClientWireTransaction {
    fn drop(&mut self) {
        if !self.committed {
            self.rollback_in_place();
        }
    }
}

/// Losslessly wires (or re-wires) one agent's config to point at the gateway
/// and select `target` (`<provider>/<model>` or `group/<name>`).
#[allow(dead_code)]
pub fn wire_target(home: Option<PathBuf>, agent: &str, target: &str) -> Result<(), String> {
    let tx = wire_batch_with_rollback(home, &[(agent, Some(target))], None)?;
    tx.commit();
    Ok(())
}

/// Losslessly wires one agent's base URL to the gateway without overriding its
/// model selection (for same-agent subscription passthrough mode).
#[allow(dead_code)]
pub fn wire_passthrough(home: Option<PathBuf>, agent: &str) -> Result<(), String> {
    let tx = wire_batch_with_rollback(home, &[(agent, None)], None)?;
    tx.commit();
    Ok(())
}

/// Preflights and wires one or more `(agent, target)` bindings under exclusive
/// client locks, returning a [`ClientWireTransaction`] that rolls back every
/// modified client file (and removes newly created `.magpie-rust.*` sidecars)
/// unless [`ClientWireTransaction::commit`] is called.
/// The gateway's agent routes just before and just after the registry change
/// a client binding belongs to. A binding records, in the client's marker,
/// the route it replaced, so reset can put that route back.
pub(crate) struct RouteChange<'a> {
    pub(crate) before: &'a std::collections::BTreeMap<String, String>,
    pub(crate) after: &'a std::collections::BTreeMap<String, String>,
}

/// The agent a client file belongs to.
fn agent_of(name: &str) -> &str {
    match name {
        "codex-profile" => "codex",
        "gemini-env" => "gemini",
        other => other,
    }
}

// Acquire client locks in deterministic canonical-path order (deduplicated)
// to prevent AB-BA deadlocks across concurrent multi-agent bindings.
fn lock_wire_targets<'a>(
    home: Option<&Path>,
    files: impl Iterator<Item = (&'static str, &'a PathBuf)>,
) -> Result<Vec<ClientLockGuard>, String> {
    let mut targets: Vec<_> = files
        .map(|(name, path)| (name, normalize_for_lock(path), path))
        .collect();
    targets.sort_by(|a, b| a.1.cmp(&b.1));
    targets.dedup_by(|a, b| a.1 == b.1);
    targets
        .into_iter()
        .map(|(name, key, path)| {
            lock_client_path(home, path, &key).map_err(|e| format!("{name}: {e}"))
        })
        .collect()
}

pub(crate) fn wire_batch_with_rollback(
    home: Option<PathBuf>,
    bindings: &[(&str, Option<&str>)],
    routes: Option<&RouteChange<'_>>,
) -> Result<ClientWireTransaction, String> {
    let lock_home = home.clone();
    let (configured_addr, files, opencode_notice) = client_files(home, None)?;
    let addr = resolve_listen(None, configured_addr, true)?;
    if !addr.ip().is_loopback() || addr.port() == 0 {
        return Err("wiring requires a fixed loopback address".into());
    }
    let mut matched: Vec<(&'static str, PathBuf, Option<&str>)> = Vec::new();
    for &(agent, target) in bindings {
        let mut found = false;
        for (name, path) in &files {
            if matches_client(name, agent) {
                found = true;
                matched.push((*name, path.clone(), target));
            }
        }
        if !found {
            return Err(format!("unknown agent '{agent}'"));
        }
    }
    let locks = lock_wire_targets(
        lock_home.as_deref(),
        matched.iter().map(|(name, path, _)| (*name, path)),
    )?;
    // Load and preflight every target file before mutating any of them.
    let mut loaded: Vec<(File, Option<&str>)> = Vec::with_capacity(matched.len());
    let mut destinations = std::collections::BTreeSet::new();
    for (name, path, target) in matched {
        let file = File::load(name, path).map_err(|e| format!("{name}: {e}"))?;
        if !destinations.insert(normalize_for_lock(&file.write_path)) {
            return Err("client bindings share a configuration file".into());
        }
        file.preflight_write().map_err(|e| format!("{name}: {e}"))?;
        loaded.push((file, target));
    }
    let mut tx = ClientWireTransaction {
        _locks: locks,
        snapshots: Vec::with_capacity(loaded.len()),
        notices: Vec::new(),
        committed: false,
    };
    let mut opencode_noticed = false;
    for (file, target) in loaded {
        let agent = agent_of(file.name);
        let route = routes.and_then(|r| {
            r.after
                .get(agent)
                .map(|wrote| (r.before.get(agent).map(String::as_str), wrote.as_str()))
        });
        tx.apply_file(&file, || file.apply_target(addr, target, route))?;
        if file.name == "codex-profile" {
            tx.notices
                .push("Launch: codex --profile magpie-rust".into());
        }
        if file.name == "opencode"
            && !opencode_noticed
            && let Some(note) = &opencode_notice
        {
            tx.notices.push(note.clone());
            opencode_noticed = true;
        }
    }
    Ok(tx)
}

pub(crate) fn resolve_listen(
    explicit_listen: Option<SocketAddr>,
    configured_addr: SocketAddr,
    reject_ambiguous: bool,
) -> Result<SocketAddr, String> {
    if let Some(listen) = explicit_listen {
        return Ok(listen);
    }
    if is_explicit_listen_env() {
        return Ok(configured_addr);
    }
    match crate::background::detect_active_gateway_listen() {
        crate::background::ActiveGatewayListen::Single(addr) => Ok(addr),
        crate::background::ActiveGatewayListen::None => Ok(configured_addr),
        crate::background::ActiveGatewayListen::Multiple(addrs) => {
            if reject_ambiguous {
                let list = addrs
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                let example = addrs[0];
                Err(format!(
                    "multiple running gateways detected ({list}); specify one with `--listen {example}` or `MAGPIE_RUST_LISTEN={example}`"
                ))
            } else {
                Ok(configured_addr)
            }
        }
    }
}

fn common_wired_addr(
    any_client_connected: bool,
    mismatched_clients: &std::collections::BTreeMap<String, String>,
    current_addr: SocketAddr,
) -> Option<SocketAddr> {
    if any_client_connected || mismatched_clients.is_empty() {
        return None;
    }
    let mut iter = mismatched_clients.values();
    let first = iter.next()?;
    if iter.all(|v| v == first) {
        let parsed = first.parse::<SocketAddr>().ok()?;
        (parsed != current_addr).then_some(parsed)
    } else {
        None
    }
}

struct ConfigWritabilityIssue {
    message: String,
    paths: Vec<String>,
    fix: String,
}

#[cfg(unix)]
fn quoted_path(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "'\\''"))
}

fn format_permission_fix(paths: &[PathBuf]) -> String {
    #[cfg(unix)]
    {
        let joined = paths
            .iter()
            .map(|p| quoted_path(p))
            .collect::<Vec<_>>()
            .join(" ");
        format!("Check permissions and restore write access: chmod u+w {joined}")
    }
    #[cfg(not(unix))]
    {
        let joined = paths
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "Check permissions and restore write access on {joined} or select a writable MAGPIE_RUST_HOME"
        )
    }
}

fn check_config_writability(home: Option<&Path>) -> Result<(), ConfigWritabilityIssue> {
    let config_path = match home {
        Some(h) => Some(crate::paths::config_path_in_config_dir(&h.join(".config"))),
        None => crate::setup::config_path(),
    };
    let Some(config_path) = config_path else {
        return Ok(());
    };
    let Some(config_dir) = config_path.parent().filter(|p| !p.as_os_str().is_empty()) else {
        return Ok(());
    };
    if let Err(err) = crate::paths::preflight_dir_writable(config_dir) {
        return Err(ConfigWritabilityIssue {
            message: format!(
                "Config directory {} is not writable ({err})",
                config_dir.display()
            ),
            paths: vec![config_dir.display().to_string()],
            fix: format_permission_fix(&[config_dir.to_path_buf()]),
        });
    }
    let live_dir = config_dir.join("live-gateways");
    if live_dir.symlink_metadata().is_ok()
        && let Err(err) = crate::paths::preflight_dir_writable(&live_dir)
    {
        return Err(ConfigWritabilityIssue {
            message: format!(
                "Live-gateways directory {} is not writable ({err})",
                live_dir.display()
            ),
            paths: vec![live_dir.display().to_string()],
            fix: format_permission_fix(&[live_dir]),
        });
    }
    let mut unwritable_paths: Vec<PathBuf> = Vec::new();
    let mut details: Vec<String> = Vec::new();
    let registry_path = config_dir.join("magpie.json");
    let mut candidates: Vec<(&str, PathBuf)> = vec![
        ("Config file", config_path.clone()),
        ("Registry file", registry_path.clone()),
        ("Ledger file", config_dir.join("usage.jsonl")),
        ("Ledger file", config_dir.join("usage-state.json")),
        ("Ledger file", config_dir.join("usage.lock")),
    ];
    if let Some(runtime_paths) = crate::background::managed_runtime_paths_for_config(&config_path) {
        for p in runtime_paths {
            candidates.push(("Gateway runtime file", p));
        }
    }
    for (label, path) in candidates {
        if path.symlink_metadata().is_err() {
            continue;
        }
        let writable = if path == config_path || path == registry_path {
            crate::paths::resolve_for_write(&path).map(|_| ())
        } else {
            crate::paths::ensure_writable(&path)
        };
        if let Err(err) = writable {
            let err_str = err.to_string();
            let path_str = path.display().to_string();
            if err_str.contains(&path_str) {
                details.push(format!("{label} {err_str}"));
            } else {
                details.push(format!("{label} {path_str} is not writable ({err_str})"));
            }
            unwritable_paths.push(path);
        }
    }
    if !unwritable_paths.is_empty() {
        let message = if details.len() == 1 {
            details.remove(0)
        } else {
            format!(
                "Config/ledger files are not writable: {}",
                unwritable_paths
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        let fix = format_permission_fix(&unwritable_paths);
        let paths = unwritable_paths
            .into_iter()
            .map(|p| p.display().to_string())
            .collect();
        return Err(ConfigWritabilityIssue {
            message,
            paths,
            fix,
        });
    }
    Ok(())
}

fn enabled_providers_by_priority(
    reg: &crate::registry::Registry,
) -> Vec<&crate::registry::Provider> {
    let mut enabled: Vec<&crate::registry::Provider> =
        reg.providers.values().filter(|p| p.enabled).collect();
    enabled.sort_by(|a, b| {
        a.priority
            .cmp(&b.priority)
            .then_with(|| a.name.cmp(&b.name))
    });
    enabled
}

/// `provider/model` of the highest-priority enabled provider, as suggested by
/// `doctor` (and `status`) when no client is connected.
pub(crate) fn first_bind_target(reg: &crate::registry::Registry) -> Option<String> {
    enabled_providers_by_priority(reg)
        .first()
        .map(|p| match p.models.first() {
            Some(model) => format!("{}/{model}", p.name),
            None => format!("{}/<model>", p.name),
        })
}

/// One-line bind hint shared by `doctor` and `status`.
pub(crate) fn bind_hint(target: &str) -> String {
    format!("magpie-rust claude {target}  # or codex / opencode / gemini")
}

pub fn report(
    home: Option<PathBuf>,
    action: Option<(Client, bool)>,
    clients_only: bool,
    preview: bool,
) -> Result<Value, String> {
    report_with(home, action, clients_only, preview, None).map(|(data, _)| data)
}

/// What a reset did to client files, kept so the registry step can undo it.
pub(crate) struct ResetApplied {
    /// The client locks stay held until the registry is written or rolled back.
    _locks: Vec<ClientLockGuard>,
    snapshots: Vec<FileSnapshot>,
    /// Agent routes to put back: agent and the route from before the first
    /// binding, or None where there was none.
    pub(crate) routes: std::collections::BTreeMap<String, Option<String>>,
}
impl ResetApplied {
    pub(crate) fn rollback(&self) {
        for snap in self.snapshots.iter().rev() {
            snap.rollback();
        }
    }
}

/// The route a restored client's marker records: `before` is the route from
/// before the first binding (None when there was none) and `wrote` the one
/// the latest binding set. Markers without a record give None.
fn recorded_route(meta: Option<&Value>) -> Result<Option<(Option<String>, String)>, String> {
    let Some(route) = meta.and_then(|m| m.get("route")) else {
        return Ok(None);
    };
    const BAD: &str = "the recorded gateway route in .magpie-rust.json is not readable; review it before resetting";
    let route = route.as_object().ok_or(BAD)?;
    if route.keys().any(|k| k != "before" && k != "wrote") {
        return Err(BAD.into());
    }
    let wrote = route
        .get("wrote")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or(BAD)?
        .to_owned();
    // A missing "before" is damage; an explicit null means there was no route.
    let before = match route.get("before").ok_or(BAD)? {
        Value::Null => None,
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        _ => return Err(BAD.into()),
    };
    Ok(Some((before, wrote)))
}

/// `report` for connect, disconnect and reset. With `routes`, the gateway's
/// current agent routes under the registry lock, a reset also checks and
/// returns the routes its bindings wrote.
pub(crate) fn report_with(
    home: Option<PathBuf>,
    action: Option<(Client, bool)>,
    clients_only: bool,
    preview: bool,
    routes: Option<&std::collections::BTreeMap<String, String>>,
) -> Result<(Value, Option<ResetApplied>), String> {
    let lock_home = home.clone();
    let explicit_listen = action.as_ref().and_then(|(c, _)| c.listen);
    let reject_ambiguous = matches!(action, Some((_, true)));
    let (configured_addr, files, opencode_notice) = client_files(home, explicit_listen)?;
    let addr = resolve_listen(explicit_listen, configured_addr, reject_ambiguous)?;
    let mut report = json!({"clients":{},"client_paths":{},"listen":addr,"fixes":[]});
    if matches!(action, Some((_, true))) && crate::background::is_active_gateway_listen(addr) {
        report["gateway_running"] = json!(true);
    }
    // Share the sorted, deduplicated lock order with bind and rewire.
    let locks = if !preview && let Some((client, _)) = &action {
        lock_wire_targets(
            lock_home.as_deref(),
            files
                .iter()
                .filter(|(name, _)| matches_client(name, &client.client))
                .map(|(name, path)| (*name, path)),
        )?
    } else {
        Vec::new()
    };
    let mut destinations = std::collections::BTreeSet::new();
    let mut plans = Vec::new();
    let mut restored_clients = std::collections::BTreeSet::new();
    let mut restored_listens = std::collections::BTreeSet::new();
    let mut any_client_connected = false;
    let mut opencode_included = false;
    let mut mismatched_clients = std::collections::BTreeMap::<String, String>::new();
    let mut mismatched_targets = std::collections::BTreeMap::<String, Option<String>>::new();
    for (name, path) in files {
        if let Some((client, _)) = &action
            && !matches_client(name, &client.client)
        {
            continue;
        }
        if name == "opencode" {
            opencode_included = true;
        }
        let file = File::load(name, path).map_err(|e| format!("{name}: {e}"))?;
        if action.is_some() && !destinations.insert(normalize_for_lock(&file.write_path)) {
            return Err("client bindings share a configuration file".into());
        }
        if action.is_none()
            && !preview
            && file.before.is_some()
            && let Err(err) = crate::paths::ensure_writable(&file.write_path)
            && matches!(
                err.kind(),
                io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
            )
        {
            report["client_write_errors"][name] = json!(err.to_string());
            report["fixes"]
                .as_array_mut()
                .unwrap()
                .push(json!(format_permission_fix(std::slice::from_ref(
                    &file.write_path
                ))));
        }
        if name != "gemini-env" {
            report["client_paths"][name] = json!(file.path.display().to_string());
        }
        if file.name == "codex-profile" && matches!(action, Some((_, true))) {
            report["launch"] = json!("codex --profile magpie-rust");
        }
        if let Some((_, connect)) = &action {
            if *connect && (!addr.ip().is_loopback() || addr.port() == 0) {
                return Err("connect requires a fixed loopback address".into());
            }
            if let Some(data) = file
                .plan(*connect, addr, preview)
                .map_err(|e| format!("{name}: {e}"))?
            {
                if !*connect {
                    let logical = if name == "gemini-env" { "gemini" } else { name };
                    restored_clients.insert(logical);
                    if let Some(wired) = file
                        .meta
                        .as_ref()
                        .and_then(|m| m["listen"].as_str())
                        .filter(|s| !s.is_empty())
                    {
                        restored_listens.insert(wired.to_owned());
                    }
                }
                plans.push((file, *connect, data));
            }
            if name != "gemini-env" {
                report["clients"][name] = json!(connect);
            }
        } else if name == "gemini-env" {
            if let Some(drift) = file.drift() {
                if report["client_conflicts"]["gemini"]["state"] != "conflict" {
                    report["client_conflicts"]["gemini"] = drift;
                }
                report["clients"]["gemini"] = json!(false);
            }
        } else {
            let bound_listen = file
                .intact()
                .then(|| {
                    file.meta
                        .as_ref()
                        .and_then(|m| m["listen"].as_str())
                        .map(str::to_owned)
                })
                .flatten();
            let active = bound_listen.as_deref() == Some(&addr.to_string());
            if let Some(drift) = file.drift() {
                report["client_conflicts"][name] = drift;
            }
            if active {
                any_client_connected = true;
            } else if let Some(wired_addr) = bound_listen {
                let target = file
                    .meta
                    .as_ref()
                    .and_then(|m| m["target"].as_str())
                    .map(str::to_owned);
                mismatched_clients.insert(name.to_owned(), wired_addr);
                mismatched_targets.insert(name.to_owned(), target);
            }
            report["clients"][name] = json!(active);
        }
    }
    if opencode_included && let Some(note) = opencode_notice {
        report["client_notices"] = json!([note]);
    }
    if plans.iter().any(|(file, connect, data)| {
        file.name == "codex" && !connect && !data.is_empty() && file.saved.as_deref() != Some(data)
    }) {
        let mut notices = report["client_notices"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        notices.push(json!(
            "Codex config.toml differs from the original because later user edits are preserved."
        ));
        report["client_notices"] = json!(notices);
        report["codex_edits_preserved"] = json!(true);
    }
    if restored_clients.contains("claude") {
        let mut notices = report["client_notices"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        notices.push(json!("After restoring Claude settings, let active turns finish, then restart the Claude Code process and resume your chat. Running sessions may still use the previous gateway credentials."));
        report["client_notices"] = json!(notices);
    }
    if !mismatched_clients.is_empty() {
        report["client_port_mismatches"] = json!(mismatched_clients);
    }
    // The routes the restored clients' bindings wrote must still be in place.
    // Any change since then stops the whole reset before a file is touched.
    let mut route_restores = std::collections::BTreeMap::<String, Option<String>>::new();
    if let Some(current) = routes {
        let mut untracked = std::collections::BTreeSet::new();
        for (file, connect, _) in &plans {
            if *connect {
                continue;
            }
            let agent = agent_of(file.name);
            let Some((before, wrote)) = recorded_route(file.meta.as_ref())? else {
                untracked.insert(agent);
                continue;
            };
            if current.get(agent) != Some(&wrote) {
                return Err(format!(
                    "{agent}: the gateway route for {agent} changed since it was bound; nothing was reset. Bind it again or set the route by hand, then retry"
                ));
            }
            match route_restores.get(agent) {
                Some(seen) if *seen != before => {
                    return Err(format!(
                        "{agent}: the recorded gateway routes for {agent} disagree; nothing was reset"
                    ));
                }
                _ => {
                    route_restores.insert(agent.to_owned(), before);
                }
            }
        }
        let mut notices = report["client_notices"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for agent in untracked {
            if route_restores.contains_key(agent) {
                return Err(format!(
                    "{agent}: inconsistent gateway route records. Nothing was reset."
                ));
            }
            if current.contains_key(agent) {
                notices.push(json!(format!("{agent}: keeping the existing gateway route because this binding has no saved route history.")));
            }
        }
        for name in route_restores.keys() {
            let label = if preview { "Would restore" } else { "Restored" };
            notices.push(json!(format!(
                "{label} the previous gateway routing for {name}."
            )));
        }
        if !notices.is_empty() {
            report["client_notices"] = json!(notices);
        }
        report["routes_restored"] = json!(route_restores.keys().collect::<Vec<_>>());
    }
    if preview && action.is_some() {
        return Ok((
            json!({"dry_run":true, "would_restore": restored_clients, "client_notices":report["client_notices"], "would_restore_routes": route_restores.keys().collect::<Vec<_>>()}),
            None,
        ));
    }
    let mut applied_snapshots = Vec::with_capacity(plans.len());
    for (file, connect, data) in plans {
        if let Err(err) = FileSnapshot::verified(&file).and_then(|snapshot| {
            applied_snapshots.push(snapshot);
            file.apply(connect, &data, addr)
        }) {
            for snap in applied_snapshots.iter().rev() {
                snap.rollback();
            }
            return Err(format!("{}: {err}", file.name));
        }
    }
    let applied = routes.map(|_| ResetApplied {
        _locks: locks,
        snapshots: applied_snapshots,
        routes: route_restores,
    });
    if matches!(action, Some((_, false))) {
        if explicit_listen.is_none() && !restored_listens.is_empty() {
            let actual = if restored_listens.len() == 1 {
                restored_listens.into_iter().next().unwrap()
            } else {
                restored_listens.into_iter().collect::<Vec<_>>().join(", ")
            };
            report["listen"] = json!(actual);
        }
        let mut restored = serde_json::Map::new();
        if let Some(clients_map) = report["clients"].as_object() {
            for name in clients_map.keys() {
                restored.insert(
                    name.clone(),
                    json!(restored_clients.contains(name.as_str())),
                );
            }
        }
        report["restored"] = Value::Object(restored);
    }
    if action.is_none() && clients_only {
        let fixes = report["fixes"].as_array_mut().unwrap();
        let common_nondefault = (!is_explicit_listen_env()
            && crate::background::active_gateway_listen().is_none())
        .then(|| common_wired_addr(any_client_connected, &mismatched_clients, addr))
        .flatten();
        if let Some(common_addr) = common_nondefault {
            fixes.push(json!(format!("magpie-rust up --listen {common_addr}")));
        } else {
            for (client_name, wired_addr) in &mismatched_clients {
                let target_hint = mismatched_targets
                    .get(client_name)
                    .and_then(Option::as_deref)
                    .filter(|t| !t.is_empty() && *t != "passthrough")
                    .unwrap_or("<provider/model>");
                fixes.push(json!(format!(
                    "Client {client_name} points to http://{wired_addr} instead of http://{addr}; re-bind with `MAGPIE_RUST_LISTEN={addr} magpie-rust {client_name} {target_hint}`"
                )));
            }
        }
        if !any_client_connected && mismatched_clients.is_empty() {
            fixes.push(json!("magpie-rust setup"));
            fixes.push(json!(
                "magpie-rust claude <provider/model>  # or codex / opencode / gemini"
            ));
        }
    }
    if action.is_none() && !clients_only {
        let mut config_dir_writable = true;
        if !preview {
            if let Some(totals) = crate::ledger::doctor_usage_totals() {
                report["usage_ledger"] = json!({"totals": {
                    "requests": totals.requests, "success": totals.success, "errors": totals.errors
                }});
            }
            let stale_cleanup = crate::background::cleanup_stale_runtime_state();
            if let Some(notice) = stale_cleanup.notice() {
                report["stale_cleanup_notice"] = json!(notice);
            }
            match check_config_writability(lock_home.as_deref()) {
                Ok(()) => {
                    report["config_dir_writable"] = json!(true);
                }
                Err(issue) => {
                    config_dir_writable = false;
                    report["config_dir_writable"] = json!(false);
                    report["config_dir_error"] = json!(issue.message);
                    report["unwritable_paths"] = json!(issue.paths);
                    report["fixes"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!(issue.fix));
                }
            }
        }
        let (effective_proxy, upstream_proxy_error) =
            match crate::upstream_proxy::UpstreamProxy::load_effective() {
                Ok(proxy) => (proxy, None),
                Err(err) => (crate::upstream_proxy::UpstreamProxy::Off, Some(err)),
            };
        if let Some(err) = upstream_proxy_error {
            report["upstream_proxy_error"] = json!(err);
            report["fixes"].as_array_mut().unwrap().push(json!(
                "Set MAGPIE_RUST_UPSTREAM_PROXY to 'env', 'off', or an http:// / https:// proxy URL"
            ));
        } else if effective_proxy.is_enabled() {
            report["upstream_proxy"] = json!(effective_proxy.redacted_display());
        } else {
            report["upstream_proxy"] = Value::Null;
            let shell_vars = crate::upstream_proxy::detected_shell_proxy_vars();
            if !shell_vars.is_empty() {
                let joined = shell_vars.join(", ");
                report["shell_proxy_detected"] = json!(shell_vars);
                report["upstream_proxy_hint"] = json!(format!(
                    "Shell proxy detected ({joined}), but gateway connects directly by default. Enable with `magpie-rust up --upstream-proxy env` or `MAGPIE_RUST_UPSTREAM_PROXY=<url>`."
                ));
            }
        }
        let registry_result = crate::registry::load();
        let (share_enabled, registry_error) = match &registry_result {
            Ok(reg) => (reg.share.enabled, None),
            Err(err) => (false, Some(err.clone())),
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let mut port_available = std::net::TcpListener::bind(addr).is_ok();
        let managed_info = if !port_available || share_enabled {
            let managed =
                runtime.block_on(crate::background::managed_gateway_info(addr, share_enabled));
            match managed {
                Some(info) => Some(info),
                None if !port_available => {
                    runtime.block_on(crate::background::live_gateway_info(addr))
                }
                None => None,
            }
        } else {
            None
        };
        let managed_pid = managed_info.as_ref().map(|info| info.pid);
        let daemon_version = managed_info
            .as_ref()
            .and_then(|info| info.daemon_version.clone());
        let version_mismatch = managed_info
            .as_ref()
            .is_some_and(|info| info.version_mismatch);
        if managed_pid.is_some() {
            port_available = false;
        }
        if !port_available && managed_pid.is_none() && !preview {
            report["port_owner"] = json!(runtime.block_on(crate::background::port_owner(addr)));
        }
        report["port_available"] = json!(port_available);
        report["gateway_running"] = json!(managed_pid.is_some());
        report["gateway_pid"] = json!(managed_pid);
        report["cli_version"] = json!(crate::background::CLI_VERSION);
        report["daemon_version"] = json!(daemon_version);
        report["version_mismatch"] = json!(version_mismatch);
        if version_mismatch && config_dir_writable {
            report["fixes"]
                .as_array_mut()
                .unwrap()
                .push(json!("magpie-rust down && magpie-rust up"));
        }
        if let Some(err) = &registry_error {
            report["registry_error"] = json!(err);
            let fix = crate::registry::registry_path().map_or_else(
                || "Fix magpie.json or restore it from a backup".to_owned(),
                |p| format!("Fix {} or restore magpie.json from a backup", p.display()),
            );
            report["fixes"].as_array_mut().unwrap().push(json!(fix));
        }
        #[cfg(unix)]
        if !preview
            && let Some(reg_path) = crate::registry::registry_path()
            && let Ok(meta) = fs::metadata(&reg_path)
            && meta.is_file()
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = meta.permissions().mode() & 0o777;
            if (mode & 0o077) != 0 {
                report["registry_permissions_insecure"] = json!(true);
                report["registry_mode"] = json!(format!("{mode:04o}"));
                report["fixes"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(format!("chmod 600 {}", quoted_path(&reg_path))));
            }
        }
        if !preview
            && let Ok(reg) = &registry_result
            && reg
                .providers
                .values()
                .any(|p| p.auth == crate::registry::AuthMode::Oauth)
        {
            let live_providers: std::collections::BTreeMap<String, Value> =
                crate::ledger::query_live_status()
                    .and_then(|st| {
                        let expected_state = crate::ledger::ledger_dir()
                            .map(|d| d.join("usage-state.json").display().to_string());
                        let matches_home = expected_state.is_some()
                            && st
                                .get("usage_ledger")
                                .and_then(|ul| ul.get("state_path"))
                                .and_then(Value::as_str)
                                == expected_state.as_deref();
                        if !matches_home {
                            return None;
                        }
                        st.get("providers")?.as_array().map(|arr| {
                            arr.iter()
                                .filter_map(|p| {
                                    Some((p.get("name")?.as_str()?.to_owned(), p.clone()))
                                })
                                .collect()
                        })
                    })
                    .unwrap_or_default();
            let now_s = crate::oauth::now_unix_s();
            let mut oauth_reports = Vec::new();
            let mut oauth_provs: Vec<&crate::registry::Provider> = reg
                .providers
                .values()
                .filter(|p| p.auth == crate::registry::AuthMode::Oauth)
                .collect();
            oauth_provs.sort_by(|a, b| {
                a.priority
                    .cmp(&b.priority)
                    .then_with(|| a.name.cmp(&b.name))
            });
            for p in oauth_provs {
                let mut pub_p = p.public_json();
                if let Some(live_oa) = live_providers
                    .get(&p.name)
                    .and_then(|lp| lp.get("oauth"))
                    .filter(|v| v.is_object())
                {
                    pub_p["oauth"] = live_oa.clone();
                } else if let Some(cfg) = p.oauth.as_ref() {
                    pub_p["oauth"]["refresh_health"] =
                        crate::oauth::OAuthRefreshHealth::default().to_json(cfg, now_s);
                }
                if p.enabled {
                    let st = pub_p["oauth"]["status"].as_str().unwrap_or("missing");
                    let h_state = pub_p["oauth"]["refresh_health"]["state"]
                        .as_str()
                        .unwrap_or("ready");
                    let relogin_hint = p
                        .oauth
                        .as_ref()
                        .map(|c| c.provider.relogin_hint())
                        .unwrap_or("Re-import OAuth credentials with `magpie-rust auth import`.");
                    if h_state == "relogin_required"
                        || st == "missing"
                        || (st == "expired"
                            && pub_p["oauth"]["has_refresh_token"].as_bool() != Some(true))
                    {
                        report["fixes"].as_array_mut().unwrap().push(json!(format!(
                            "OAuth provider '{}' requires re-authentication: {relogin_hint}",
                            p.name
                        )));
                    } else if h_state == "degraded" {
                        let code = pub_p["oauth"]["refresh_health"]["last_error_code"]
                            .as_str()
                            .unwrap_or("refresh_failed");
                        report["fixes"].as_array_mut().unwrap().push(json!(format!(
                            "OAuth provider '{}' refresh degraded ({code}); verify with `magpie-rust auth refresh {}`",
                            p.name, p.name
                        )));
                    } else if st == "expired" {
                        report["fixes"].as_array_mut().unwrap().push(json!(format!(
                            "OAuth provider '{}' access token is expired; refresh with `magpie-rust auth refresh {}`",
                            p.name, p.name
                        )));
                    }
                }
                oauth_reports.push(pub_p);
            }
            if !oauth_reports.is_empty() {
                report["oauth_providers"] = json!(oauth_reports);
            }
        }
        let common_nondefault_wired = (managed_pid.is_none() && !is_explicit_listen_env())
            .then(|| common_wired_addr(any_client_connected, &mismatched_clients, addr))
            .flatten();
        let common_wired_port_available =
            common_nondefault_wired.is_some_and(|a| std::net::TcpListener::bind(a).is_ok());
        if !port_available
            && managed_pid.is_none()
            && config_dir_writable
            && !common_wired_port_available
        {
            report["fixes"]
                .as_array_mut()
                .unwrap()
                .push(json!(crate::background::port_hint(
                    addr,
                    crate::background::ListenCommand::Up {
                        share: share_enabled,
                    },
                )));
        }
        struct DoctorTarget {
            provider: Option<String>,
            url: reqwest::Url,
            api_key_env: Option<(String, bool)>,
        }
        let mut targets: Vec<DoctorTarget> = Vec::new();
        let mut missing_env_vars: Vec<String> = Vec::new();
        let mut first_target_hint: Option<String> = None;
        if !preview && let Ok(reg) = &registry_result {
            first_target_hint = first_bind_target(reg);
            for p in enabled_providers_by_priority(reg) {
                let api_key_env_info = if p.auth == crate::registry::AuthMode::ApiKey {
                    p.api_key_env
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|env_name| {
                            let is_set = env::var(env_name)
                                .ok()
                                .is_some_and(|v| !v.trim().is_empty());
                            if !is_set && !missing_env_vars.iter().any(|v| v == env_name) {
                                missing_env_vars.push(env_name.to_owned());
                            }
                            (env_name.to_owned(), is_set)
                        })
                } else {
                    None
                };
                if let Some(url) = p.parsed_url() {
                    targets.push(DoctorTarget {
                        provider: Some(p.name.clone()),
                        url,
                        api_key_env: api_key_env_info,
                    });
                }
            }
        }
        if let Ok(Cli {
            command: Command::Serve(config),
            ..
        }) = Cli::try_parse_from(["magpie-rust", "serve"])
        {
            for url in config.targets(None) {
                if !targets.iter().any(|existing| &existing.url == url) {
                    targets.push(DoctorTarget {
                        provider: None,
                        url: url.clone(),
                        api_key_env: None,
                    });
                }
            }
        }
        if !missing_env_vars.is_empty() {
            report["missing_api_key_envs"] = json!(missing_env_vars);
        }
        let push_mismatch_fixes = |report: &mut Value| {
            if common_nondefault_wired.is_some() {
                return;
            }
            for (client_name, wired_addr) in &mismatched_clients {
                let target_hint = mismatched_targets
                    .get(client_name)
                    .and_then(Option::as_deref)
                    .filter(|t| !t.is_empty() && *t != "passthrough")
                    .or_else(|| {
                        registry_result
                            .as_ref()
                            .ok()
                            .and_then(|r| r.agent_routes.get(client_name))
                            .map(String::as_str)
                            .filter(|t| !t.is_empty() && *t != "passthrough")
                    })
                    .or(first_target_hint.as_deref())
                    .unwrap_or("<provider/model>");
                report["fixes"].as_array_mut().unwrap().push(json!(format!(
                    "Client {client_name} points to http://{wired_addr} instead of http://{addr}; re-bind with `MAGPIE_RUST_LISTEN={addr} magpie-rust {client_name} {target_hint}`"
                )));
            }
        };
        if !targets.is_empty() {
            let proxy_for_probes = &effective_proxy;
            let checks = runtime.block_on(async {
                futures_util::future::join_all(targets.into_iter().map(|target| async move {
                    let mut value = status::probe_with_proxy(&target.url, proxy_for_probes).await;
                    value["url"] = json!(target.url.as_str());
                    if let Some(name) = target.provider {
                        value["provider"] = json!(name);
                    }
                    if let Some((env_name, is_set)) = target.api_key_env {
                        value["api_key_env"] = json!(env_name);
                        value["api_key_env_set"] = json!(is_set);
                        if !is_set {
                            value["missing_api_key_env"] = json!(env_name);
                        }
                    }
                    value
                }))
                .await
            });
            for env_name in &missing_env_vars {
                report["fixes"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(format!("export {env_name}=<your-api-key>")));
            }
            if checks.iter().any(|v| v["reachable"] == false) {
                report["fixes"].as_array_mut().unwrap().push(json!(
                    "Check unreachable upstream URL or network connectivity"
                ));
            }
            push_mismatch_fixes(&mut report);
            if !any_client_connected && mismatched_clients.is_empty() {
                let target_hint = first_target_hint.as_deref().unwrap_or("<provider/model>");
                report["fixes"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!(bind_hint(target_hint)));
            }
            if managed_pid.is_none() && config_dir_writable {
                if let Some(common_addr) = common_nondefault_wired {
                    if common_wired_port_available {
                        report["fixes"]
                            .as_array_mut()
                            .unwrap()
                            .push(json!(format!("magpie-rust up --listen {common_addr}")));
                    } else {
                        report["fixes"].as_array_mut().unwrap().push(json!(format!(
                            "Port {common_addr} (configured in clients) is already in use; free it before running `magpie-rust up --listen {common_addr}`"
                        )));
                    }
                } else if port_available {
                    report["fixes"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!("magpie-rust up"));
                }
            }
            report["upstreams"] = json!(checks);
            report["configured"] = json!(true);
        } else {
            report["configured"] = json!(false);
            push_mismatch_fixes(&mut report);
            if registry_error.is_none() {
                report["fixes"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("magpie-rust setup"));
                report["fixes"].as_array_mut().unwrap().push(json!(
                    "magpie-rust provider add deepseek --api-key-env DEEPSEEK_API_KEY"
                ));
            }
        }
    }
    Ok((report, applied))
}

#[cfg(test)]
#[test]
fn changed_files_never_enter_the_rollback_set() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    for suffix in ["", ".magpie-rust.bak", ".magpie-rust.json"] {
        let file = File::load("codex", path.clone()).unwrap();
        let changed = dir.path().join(format!("config.toml{suffix}"));
        fs::write(&changed, "later edit").unwrap();
        let mut tx = ClientWireTransaction {
            _locks: vec![],
            snapshots: vec![],
            notices: vec![],
            committed: false,
        };
        assert!(tx.apply_file(&file, || Ok(())).is_err());
        drop(tx);
        assert_eq!(fs::read_to_string(&changed).unwrap(), "later edit");
        fs::remove_file(changed).unwrap();
    }
}
