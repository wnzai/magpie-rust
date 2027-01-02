//! Single-provider updates use the registry lock and atomic writer, but retain
//! the original JSON for every field outside the patch, including extensions.
use super::*;
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};

pub(super) mod codex_catalog;

type Object = BTreeMap<String, Box<RawValue>>;

#[derive(Args)]
pub struct UpdateArgs {
    name: String,
    /// Import capabilities for listed models from a local /v1/models JSON response.
    #[arg(long, value_name = "FILE", conflicts_with = "clear_model_catalog")]
    model_catalog: Option<PathBuf>,
    /// Forget saved model capabilities without changing the model list.
    #[arg(long)]
    clear_model_catalog: bool,
    #[command(flatten)]
    patch: Patch,
}

#[derive(Args, Deserialize)]
#[serde(deny_unknown_fields)]
struct Patch {
    // File access is CLI-only. Never deserialize a local path from editor requests.
    #[arg(skip)]
    #[serde(skip)]
    capabilities: Option<BTreeMap<String, crate::model_caps::ModelCaps>>,
    /// Upstream URL without /v1. Changing origin requires a new, distinct key.
    #[arg(long)]
    base_url: Option<String>,
    #[arg(long, value_enum)]
    protocol: Option<Protocol>,
    /// Replace the primary inline key. A blank value leaves it unchanged.
    #[arg(long, conflicts_with = "api_key_env")]
    api_key: Option<String>,
    /// Replace a single primary key with an environment variable. Rejects multiple credentials.
    #[arg(long)]
    api_key_env: Option<String>,
    /// Comma-separated model IDs.
    #[arg(long, value_delimiter = ',')]
    models: Option<Vec<String>>,
    /// Lower numbers have higher priority.
    #[arg(long)]
    priority: Option<u32>,
    /// Relative routing weight (1–100).
    #[arg(long, value_parser = clap::value_parser!(u32).range(1..=100))]
    weight: Option<u32>,
    /// Enable or disable this provider.
    #[arg(long)]
    enabled: Option<bool>,
    /// Use the gateway User-Agent instead of the caller's.
    #[arg(long)]
    magpie_user_agent: Option<bool>,
    /// Per-provider privacy policy (`inherit` follows global privacy; `off` exempts a trusted provider).
    #[arg(long, value_enum)]
    privacy: Option<ProviderPrivacy>,
    /// Token allowance per reset window for pace groups.
    #[arg(long)]
    quota_limit: Option<u64>,
    /// Reset cadence for the token allowance.
    #[arg(long, value_enum)]
    quota_reset: Option<QuotaReset>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateSpec {
    #[serde(default)]
    preset: Option<String>,
    #[serde(default)]
    protocol: Option<Protocol>,
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    api_key_env: Option<String>,
    #[serde(default)]
    models: Vec<String>,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    List {},
    Read {
        name: String,
    },
    Create {
        name: String,
        #[serde(flatten)]
        spec: CreateSpec,
    },
    Update {
        name: String,
        revision: String,
        patch: Patch,
    },
}

#[derive(Clone, Copy)]
enum Error {
    Read,
    Write,
    Missing,
    Exists,
    Stale,
    Invalid,
    Credentials,
    MultipleKeys,
    Destination,
    Unchanged,
    NoMatch,
}

impl Error {
    fn code(self) -> &'static str {
        match self {
            Self::Read => "providerReadError",
            Self::Write => "providerWriteError",
            Self::Missing => "providerMissing",
            Self::Exists => "providerExists",
            Self::Stale => "providerStale",
            Self::Invalid => "providerInvalid",
            Self::Credentials => "providerCredentials",
            Self::MultipleKeys => "providerMultipleKeys",
            Self::Destination => "providerDestination",
            Self::NoMatch => "providerCatalogMismatch",
            Self::Unchanged => "providerUnchanged",
        }
    }

    fn message(self) -> &'static str {
        match self {
            Self::Read => "Cannot read magpie.json. Check its JSON and permissions.",
            Self::Write => {
                "Cannot lock or write magpie.json. Check file and directory permissions."
            }
            Self::Missing => "Provider not found. Run magpie-rust provider list.",
            Self::Exists => {
                "Provider already exists. Choose another name or edit the existing provider."
            }
            Self::Stale => "Provider changed. Reopen it before saving.",
            Self::Invalid => "Invalid update. Check the base URL, models, weight and quota.",
            Self::Credentials => {
                "Check the key and authentication mode. Use --api-key-env for environment-backed keys. OAuth and passthrough endpoints are fixed."
            }
            Self::MultipleKeys => {
                "This provider has multiple credentials. Use a separate provider to switch to an environment key."
            }
            Self::Destination => {
                "Changing origin requires a distinct new key. For an environment key, key pool, OAuth or passthrough, create a separate provider."
            }
            Self::NoMatch => {
                "No model IDs with usable capabilities matched this provider. Check --models and the catalog IDs."
            }
            Self::Unchanged => "No changes.",
        }
    }
}

type Result<T> = std::result::Result<T, Error>;

fn read(path: &Path) -> Result<(Registry, Object)> {
    read_registry_document(path).map_err(|_| Error::Read)
}

fn providers(document: &Object) -> Result<Object> {
    let raw = document.get("providers").ok_or(Error::Missing)?;
    serde_json::from_str(raw.get()).map_err(|_| Error::Read)
}

fn revision(raw: &RawValue) -> String {
    format!("{:x}", Sha256::digest(raw.get().as_bytes()))
}

fn view(registry: &Registry, document: &Object, name: &str) -> Result<Value> {
    let p = registry.providers.get(name).ok_or(Error::Missing)?;
    let entries = providers(document)?;
    let raw = entries.get(name).ok_or(Error::Missing)?;
    // Only send editable fields. Never send key material, environment values,
    // quota headers, OAuth payloads or unknown extensions to the WebView.
    Ok(json!({
        "name": name,
        "revision": revision(raw),
        "base_url": p.parsed_url().map(|_| &p.base_url),
        "protocol": p.protocol,
        "models": p.models,
        "priority": p.priority,
        "weight": p.weight,
        "enabled": p.enabled,
        "magpie_user_agent": p.magpie_user_agent,
        "privacy": p.privacy,
        "auth": p.auth,
        "uses_env": p.api_key_env.is_some(),
        "fixed_origin": fixed_origin(p),
    }))
}

fn nonblank(input: Option<String>) -> Option<String> {
    input.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

fn fixed_origin(p: &Provider) -> bool {
    // Environment references and pools can retain old credentials even when
    // the primary inline key changes. Their destinations must stay pinned.
    let old = p.api_key.as_deref().unwrap_or_default().trim();
    p.api_key_env.is_some()
        || !p.api_keys.is_empty()
        || p.oauth.is_some()
        || old.starts_with("env:")
        || old.starts_with('$')
}

impl Patch {
    fn apply(self, p: &Provider) -> Result<BTreeMap<&'static str, Value>> {
        let mut changes = BTreeMap::new();
        let key = nonblank(self.api_key);
        let env = nonblank(self.api_key_env);
        let url = nonblank(self.base_url).filter(|s| s != &p.base_url);
        let protocol = self.protocol.filter(|v| *v != p.protocol);
        if p.auth != AuthMode::ApiKey
            && (key.is_some() || env.is_some() || url.is_some() || protocol.is_some())
        {
            return Err(Error::Credentials);
        }
        if let Some(url) = url {
            let target = normalize_upstream_url(&url).map_err(|_| Error::Invalid)?;
            let original = p.parsed_url().ok_or(Error::Destination)?;
            if target.origin() != original.origin()
                && (fixed_origin(p)
                    || key
                        .as_deref()
                        .is_none_or(|k| p.api_key.as_deref().is_some_and(|old| old.trim() == k)))
            {
                return Err(Error::Destination);
            }
            let normalized = target.as_str().trim_end_matches('/');
            if normalized != p.base_url {
                changes.insert("base_url", json!(normalized));
            }
        }
        if let Some(key) = key {
            if env.is_some()
                || p.api_key_env.is_some()
                || key.starts_with("env:")
                || key.starts_with('$')
                || !key.bytes().all(|b| b.is_ascii_graphic())
            {
                return Err(Error::Credentials);
            }
            if p.api_key.as_deref() != Some(&key) {
                changes.insert("api_key", json!(key));
            }
        }
        if let Some(env) = env {
            if !p.api_keys.is_empty() || (p.api_key_env.is_some() && p.api_key.is_some()) {
                return Err(Error::MultipleKeys);
            }
            if !env.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || env.as_bytes()[0].is_ascii_digit()
            {
                return Err(Error::Credentials);
            }
            if p.api_key_env.as_deref() != Some(&env) {
                changes.insert("api_key_env", json!(env));
            }
        }
        if let Some(protocol) = protocol {
            changes.insert("protocol", json!(protocol));
        }
        let mut caps = p.model_caps.clone();
        if changes.contains_key("base_url") || changes.contains_key("protocol") {
            caps.clear();
        }
        let models = self.models.as_ref().unwrap_or(&p.models);
        if !caps.is_empty() || self.capabilities.is_some() {
            let ids: std::collections::HashSet<_> = models.iter().map(|id| id.trim()).collect();
            caps.retain(|id, _| ids.contains(id.as_str()));
            if let Some(mut rows) = self.capabilities {
                if rows.is_empty() {
                    caps.clear();
                } else {
                    rows.retain(|id, _| ids.contains(id.as_str()));
                    if rows.is_empty() {
                        return Err(Error::NoMatch);
                    }
                    caps.extend(rows);
                }
            }
            if caps != p.model_caps {
                changes.insert("model_caps", json!(caps));
            }
        }
        if let Some(models) = self.models {
            let models: Vec<_> = models.iter().map(|s| s.trim()).collect();
            if models.is_empty()
                || models
                    .iter()
                    .any(|s| s.is_empty() || s.chars().any(char::is_control))
            {
                return Err(Error::Invalid);
            }
            if models != p.models {
                changes.insert("models", json!(models));
            }
        }
        if let Some(priority) = self.priority.filter(|v| *v != p.priority) {
            changes.insert("priority", json!(priority));
        }
        if let Some(weight) = self.weight.filter(|v| *v != p.weight) {
            if !(1..=100).contains(&weight) {
                return Err(Error::Invalid);
            }
            changes.insert("weight", json!(weight));
        }
        if let Some(value) = self.magpie_user_agent.filter(|v| *v != p.magpie_user_agent) {
            changes.insert("magpie_user_agent", json!(value));
        }
        if let Some(privacy) = self.privacy.filter(|v| *v != p.privacy) {
            changes.insert("privacy", json!(privacy));
        }
        if let Some(enabled) = self.enabled.filter(|v| *v != p.enabled) {
            changes.insert("enabled", json!(enabled));
        }
        if let Some(limit) = self.quota_limit.filter(|v| Some(*v) != p.quota_limit) {
            if limit == 0 {
                return Err(Error::Invalid);
            }
            changes.insert("quota_limit", json!(limit));
        }
        if let Some(reset) = self.quota_reset.filter(|v| Some(*v) != p.quota_reset) {
            if self.quota_limit.or(p.quota_limit).is_none() {
                return Err(Error::Invalid);
            }
            changes.insert("quota_reset", json!(reset));
        }
        if changes.is_empty() {
            return Err(Error::Unchanged);
        }
        Ok(changes)
    }
}

fn update(path: &Path, name: &str, expected: Option<&str>, patch: Patch) -> Result<bool> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let _lock = lock_registry_dir(dir, path).map_err(|_| Error::Write)?;
    let (mut registry, document) = read(path)?;
    let p = registry.providers.get(name).ok_or(Error::Missing)?;
    let entries = providers(&document)?;
    let raw = entries.get(name).ok_or(Error::Missing)?;
    if expected.is_some_and(|rev| revision(raw) != rev) {
        return Err(Error::Stale);
    }
    let changes = patch.apply(p)?;
    if let Some(scope) = registry.imported_scopes.get(name)
        && (changes.contains_key("api_key")
            || changes.contains_key("api_key_env")
            || changes.contains_key("base_url")
            || changes.contains_key("protocol")
            || changes
                .get("models")
                .and_then(Value::as_array)
                .is_some_and(|models| {
                    models
                        .iter()
                        .any(|m| m.as_str().is_none_or(|id| !scope.models.contains(id)))
                }))
    {
        return Err(Error::Invalid);
    }
    let mut fields: Object = serde_json::from_str(raw.get()).map_err(|_| Error::Read)?;
    // A primary environment key replaces the inline source. Leaving it in
    // the document would let the gateway fall back to it on a missing var or 401.
    if changes.contains_key("api_key_env") {
        fields.remove("api_key");
    }
    for (field, value) in changes {
        // Preserve the original spelling. Writing both aliases makes the
        // registration unreadable as a duplicate field.
        let field = if field == "magpie_user_agent" && fields.contains_key("magpieUserAgent") {
            "magpieUserAgent"
        } else {
            field
        };
        fields.insert(
            field.into(),
            serde_json::value::to_raw_value(&value).map_err(|_| Error::Invalid)?,
        );
    }
    let updated = serde_json::value::to_raw_value(&fields).map_err(|_| Error::Invalid)?;
    let provider = serde_json::from_str(updated.get()).map_err(|_| Error::Invalid)?;
    let previous = registry.primary_provider().map(|p| p.base_url.clone());
    registry.providers.insert(name.into(), provider);
    let restart = previous.as_ref() != registry.primary_provider().map(|p| &p.base_url);
    write_provider(path, document, entries, name, updated)?;
    Ok(restart)
}

fn write_provider(
    path: &Path,
    mut document: Object,
    mut entries: Object,
    name: &str,
    updated: Box<RawValue>,
) -> Result<()> {
    entries.insert(name.into(), updated);
    document.insert(
        "providers".into(),
        serde_json::value::to_raw_value(&entries).map_err(|_| Error::Invalid)?,
    );
    write_document(path, &document).map_err(|_| Error::Write)?;
    Ok(())
}

fn catalog(
    path: &Path,
) -> std::result::Result<BTreeMap<String, crate::model_caps::ModelCaps>, String> {
    const BAD: &str = "Expected a regular /v1/models JSON file up to 4 MiB with unique model IDs and usable capabilities.";
    const LIMIT: u64 = 4 * 1024 * 1024;
    if !path
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= LIMIT)
    {
        return Err(BAD.into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take(LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|_| BAD)?;
    if bytes.len() as u64 > LIMIT {
        return Err(BAD.into());
    }
    let body: Value = serde_json::from_slice(&bytes).map_err(|_| BAD)?;
    let mut seen = std::collections::HashSet::new();
    let mut rows = BTreeMap::new();
    for row in body["data"].as_array().ok_or(BAD)? {
        let id = row["id"]
            .as_str()
            .map(str::trim)
            .filter(|id| !id.is_empty() && !id.chars().any(char::is_control))
            .ok_or(BAD)?;
        if !seen.insert(id) {
            return Err(BAD.into());
        }
        if let Some(caps) = crate::model_caps::ModelCaps::from_row(row) {
            rows.insert(id.to_owned(), caps);
        }
    }
    if rows.is_empty() {
        return Err(BAD.into());
    }
    Ok(rows)
}

pub fn run(mut args: UpdateArgs) -> std::result::Result<(), String> {
    args.patch.capabilities = if args.clear_model_catalog {
        Some(BTreeMap::new())
    } else {
        args.model_catalog.as_deref().map(catalog).transpose()?
    };
    let path = registry_path().ok_or("Cannot find the registry directory.")?;
    let primary_changed = update(&path, &args.name, None, args.patch).map_err(|e| e.message())?;
    println!(
        "Updated provider '{}'. Named routes reload on the next request.",
        args.name
    );
    if primary_changed {
        println!(
            "Registry-only gateways refresh the primary health probe on the next request or status check."
        );
    }
    Ok(())
}

fn create_provider_at(path: &Path, name: &str, spec: CreateSpec) -> Result<Value> {
    let name = name.trim();
    validate_name("provider", name).map_err(|_| Error::Invalid)?;
    let preset_name = spec
        .preset
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "custom");
    let preset_defaults = match preset_name {
        Some(p) => Some(preset_spec(p).ok_or(Error::Invalid)?),
        None => preset_spec(name),
    };
    let protocol = spec
        .protocol
        .or_else(|| preset_defaults.map(|p| p.protocol))
        .unwrap_or(Protocol::Openai);
    let base_url = match nonblank(spec.base_url) {
        Some(raw) => normalize_upstream_url(&raw)
            .map_err(|_| Error::Invalid)?
            .as_str()
            .trim_end_matches('/')
            .to_owned(),
        None => preset_defaults
            .map(|p| p.base_url.to_owned())
            .ok_or(Error::Invalid)?,
    };
    let api_key = nonblank(spec.api_key);
    let api_key_env = nonblank(spec.api_key_env);
    if api_key.is_some() && api_key_env.is_some() {
        return Err(Error::Credentials);
    }
    if let Some(ref key) = api_key
        && (key.starts_with("env:")
            || key.starts_with('$')
            || !key.bytes().all(|b| b.is_ascii_graphic()))
    {
        return Err(Error::Credentials);
    }
    if let Some(ref env_name) = api_key_env
        && (!env_name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || env_name.as_bytes()[0].is_ascii_digit())
    {
        return Err(Error::Credentials);
    }
    if spec.models.len() > 64 {
        return Err(Error::Invalid);
    }
    let mut models = Vec::with_capacity(spec.models.len());
    for raw in spec.models {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed.len() > 128
            || trimmed.starts_with('-')
            || trimmed
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || c == ',')
        {
            return Err(Error::Invalid);
        }
        models.push(trimmed.to_owned());
    }
    if models.is_empty()
        && let Some(preset_info) = preset_defaults
    {
        models.push(preset_info.default_model.to_owned());
    }

    let dir = path.parent().unwrap_or(Path::new("."));
    let _lock = lock_registry_dir(dir, path).map_err(|_| Error::Write)?;
    let (mut registry, mut document) = read(path)?;
    if registry.providers.contains_key(name) {
        return Err(Error::Exists);
    }
    let entries: Object = match document.get("providers") {
        Some(raw) => serde_json::from_str(raw.get()).map_err(|_| Error::Read)?,
        None => Object::new(),
    };
    if entries.contains_key(name) {
        return Err(Error::Exists);
    }
    if name == "plugin" && !registry.plugin_routes.is_empty() {
        return Err(Error::Exists);
    }

    let provider = Provider {
        name: name.to_owned(),
        protocol,
        base_url,
        auth: AuthMode::ApiKey,
        magpie_user_agent: false,
        user_agent: None,
        api_key,
        api_keys: Vec::new(),
        api_key_env,
        oauth: None,
        models,
        model_caps: BTreeMap::new(),
        priority: default_priority(),
        weight: default_weight(),
        enabled: default_enabled(),
        quota_limit: None,
        quota_reset: None,
        quota_groups: Vec::new(),
        privacy: ProviderPrivacy::Inherit,
    };
    let created_raw = serde_json::value::to_raw_value(&provider).map_err(|_| Error::Invalid)?;
    let previous = registry.primary_provider().map(|p| p.base_url.clone());
    registry.providers.insert(name.to_owned(), provider);
    let restart = previous.as_ref() != registry.primary_provider().map(|p| &p.base_url);
    if !document.contains_key("schema_version") {
        document.insert(
            "schema_version".into(),
            serde_json::value::to_raw_value(&SCHEMA_VERSION).map_err(|_| Error::Invalid)?,
        );
    }
    write_provider(path, document, entries, name, created_raw)?;
    Ok(json!({
        "ok": true,
        "name": name,
        "created": true,
        "restart": restart,
    }))
}

fn handle(request: Request) -> Result<Value> {
    let path = registry_path().ok_or(Error::Read)?;
    handle_at(&path, request)
}

fn handle_at(path: &Path, request: Request) -> Result<Value> {
    match request {
        Request::Create { name, spec } => create_provider_at(path, &name, spec),
        Request::Update {
            name,
            revision,
            patch,
        } => {
            let restart = update(path, &name, Some(&revision), patch)?;
            Ok(json!({"restart": restart}))
        }
        Request::List {} | Request::Read { .. } => {
            let _shared = path.parent().and_then(try_lock_shared_registry_dir);
            let (registry, document) = read(path)?;
            match request {
                Request::Read { name } => view(&registry, &document, &name),
                _ => Ok(json!(registry.providers.keys().collect::<Vec<_>>())),
            }
        }
    }
}

const MAX_EDITOR_STDIN_BYTES: usize = 256 * 1024;

fn read_editor_request<R: Read>(reader: R) -> Result<Request> {
    let mut buf = Vec::new();
    reader
        .take((MAX_EDITOR_STDIN_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|_| Error::Invalid)?;
    if buf.len() > MAX_EDITOR_STDIN_BYTES {
        return Err(Error::Invalid);
    }
    serde_json::from_slice(&buf).map_err(|_| Error::Invalid)
}

/// Desktop sidecar protocol. Credentials travel over stdin, never argv.
pub fn editor() -> std::result::Result<(), String> {
    let response = read_editor_request(io::stdin().lock()).and_then(handle);
    match response {
        Ok(value) => println!("{value}"),
        Err(err) => println!("{}", json!({"error": err.code()})),
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn editor_for_test(path: &Path, request: Value) -> Value {
    let response = serde_json::from_value::<Request>(request)
        .map_err(|_| Error::Invalid)
        .and_then(|req| handle_at(path, req));
    match response {
        Ok(value) => value,
        Err(err) => json!({"error": err.code()}),
    }
}

#[cfg(test)]
pub(super) fn editor_bytes_for_test(path: &Path, raw: &[u8]) -> Value {
    let response = read_editor_request(raw).and_then(|req| handle_at(path, req));
    match response {
        Ok(value) => value,
        Err(err) => json!({"error": err.code()}),
    }
}
