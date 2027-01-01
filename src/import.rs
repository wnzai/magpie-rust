//! One-click migration from original Magpie (`~/.config/magpie/providers.json`
//! and `~/.config/magpie/logins.json`).
//!
//! Imports Anthropic, OpenAI Chat, and OpenAI Responses providers, merges and
//! deduplicates `key` + `keys` into multi-key failover pools, preserves model
//! lists and `quotaGroups` upstream quota probes, imports official OAuth
//! subscription accounts from `logins.json` (unless `--no-logins`), and writes
//! `magpie.json` with strict `0600` permissions on Unix. Raw API keys, OAuth
//! tokens, emails, and account IDs are never echoed to stdout, stderr, or `--json`.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use clap::Args;
use reqwest::Url;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{
    registry::{self, AuthMode, Protocol, Provider, QuotaGroup},
    upstream_url,
};

#[derive(Args)]
pub struct ImportMagpieArgs {
    /// Path to original Magpie `providers.json` (defaults to `~/.config/magpie/providers.json`).
    #[arg(long)]
    pub from: Option<PathBuf>,
    /// Optional explicit path to original Magpie `logins.json` (defaults to sibling `logins.json`).
    #[arg(long)]
    pub logins: Option<PathBuf>,
    /// Skip importing OAuth subscription logins from `logins.json`.
    #[arg(long)]
    pub no_logins: bool,
    /// Skip sibling settings.json model picker preferences.
    #[arg(long)]
    pub no_visibility: bool,
    /// Preview providers that would be imported without writing `magpie.json`.
    #[arg(long)]
    pub dry_run: bool,
    /// Refuse to write if any requested entry is blocked or skipped.
    #[arg(long)]
    pub reject_partial: bool,
    /// Overwrite existing providers in `magpie.json` when names collide.
    #[arg(long)]
    pub overwrite: bool,
    /// Preview an online first import from one enabled Codex login. Select exact slugs.
    #[arg(long, value_delimiter = ',', requires = "logins", conflicts_with_all = ["from", "no_logins", "no_visibility", "overwrite"])]
    pub codex_models: Vec<String>,
    /// Recheck the official catalog and commit the previewed Codex import.
    #[arg(
        long,
        requires = "codex_models",
        conflicts_with = "dry_run",
        value_name = "REVISION"
    )]
    pub apply: Option<String>,
    /// Undo an unchanged first Codex import offline.
    #[arg(long, conflicts_with_all = ["codex_models", "apply", "from", "logins", "no_logins", "no_visibility", "overwrite", "dry_run"], value_name = "RECEIPT")]
    pub undo: Option<String>,
    /// Print redacted machine-readable JSON output.
    #[arg(long)]
    pub json: bool,
}

fn default_magpie_providers_path(home: Option<&Path>) -> Option<PathBuf> {
    if let Some(h) = home {
        return Some(h.join(".config").join("magpie").join("providers.json"));
    }
    let get = |key: &str| {
        std::env::var_os(key)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    };
    get("XDG_CONFIG_HOME")
        .or_else(|| get("HOME").map(|p| p.join(".config")))
        .or_else(|| if cfg!(windows) { get("APPDATA") } else { None })
        .or_else(|| get("USERPROFILE").map(|p| p.join(".config")))
        .map(|base| base.join("magpie").join("providers.json"))
}

/// Normalizes an upstream base URL from original Magpie by stripping trailing
/// `/` and trailing `/v1` segments so it matches Magpie-Rust's `base_url` rules.
pub fn normalize_base_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let mut url = Url::parse(trimmed).map_err(|e| format!("invalid URL '{trimmed}': {e}"))?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(format!(
            "unsupported URL '{trimmed}': expected http:// or https:// without credentials, query, or fragment"
        ));
    }
    let stripped_path = url
        .path()
        .trim_end_matches('/')
        .strip_suffix("/v1")
        .unwrap_or_else(|| url.path().trim_end_matches('/'))
        .trim_end_matches('/')
        .to_owned();
    url.set_path(&stripped_path);
    let normalized = url.as_str().trim_end_matches('/').to_owned();
    upstream_url(&normalized)?;
    Ok(normalized)
}

fn sanitize_provider_name(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if registry::validate_name("provider", trimmed).is_ok() {
        return Ok(trimmed.to_owned());
    }
    let mut cleaned = String::with_capacity(trimmed.len());
    for ch in trimmed.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
            cleaned.push(ch);
        } else if !cleaned.ends_with('-') {
            cleaned.push('-');
        }
    }
    let cleaned = cleaned.trim_matches('-').to_owned();
    let candidate = if cleaned.len() > 64 {
        cleaned[..64].trim_end_matches('-').to_owned()
    } else {
        cleaned
    };
    registry::validate_name("provider", &candidate)?;
    Ok(candidate)
}

fn non_empty_str<'a>(obj: &'a serde_json::Map<String, Value>, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| {
        obj.get(*k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    })
}

fn parse_protocol_and_url(
    obj: &serde_json::Map<String, Value>,
) -> Result<(Protocol, String), String> {
    let base_api = non_empty_str(obj, &["baseAPI", "baseApi", "base_api", "protocol"])
        .map(str::to_ascii_lowercase);
    let ant_url = non_empty_str(obj, &["anthropic"]);
    let resp_url = non_empty_str(obj, &["responses", "openaiResponses", "openai_responses"]);
    let oai_url = non_empty_str(obj, &["openai", "chat"]);
    let generic_url = non_empty_str(obj, &["baseURL", "baseUrl", "base_url", "url"]);

    let (protocol, raw_url) = match base_api.as_deref() {
        Some("anthropic" | "messages") => (
            Protocol::Anthropic,
            ant_url.or(generic_url).or(resp_url).or(oai_url),
        ),
        Some("responses" | "openai-responses" | "openai_responses") => (
            Protocol::OpenaiResponses,
            resp_url.or(generic_url).or(oai_url).or(ant_url),
        ),
        Some("openai" | "chat" | "openai-chat" | "chat_completions") => (
            Protocol::Openai,
            oai_url.or(generic_url).or(resp_url).or(ant_url),
        ),
        Some(other) => {
            return Err(format!(
                "unsupported baseAPI '{other}' (expected anthropic, openai, or responses)"
            ));
        }
        None => {
            if let Some(u) = ant_url {
                (Protocol::Anthropic, Some(u))
            } else if let Some(u) = resp_url {
                (Protocol::OpenaiResponses, Some(u))
            } else if let Some(u) = oai_url.or(generic_url) {
                (Protocol::Openai, Some(u))
            } else {
                (Protocol::Openai, None)
            }
        }
    };
    let raw_url = raw_url.ok_or_else(|| "missing upstream URL".to_owned())?;
    let base_url = normalize_base_url(raw_url)?;
    Ok((protocol, base_url))
}

fn extract_keys(obj: &serde_json::Map<String, Value>) -> Vec<String> {
    let mut keys = Vec::new();
    let mut push_unique = |raw: &str| {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && !keys.iter().any(|k| k == trimmed) {
            keys.push(trimmed.to_owned());
        }
    };
    if let Some(primary) = non_empty_str(obj, &["key", "apiKey", "api_key"]) {
        push_unique(primary);
    }
    if let Some(arr) = obj.get("keys").and_then(Value::as_array) {
        for item in arr {
            match item {
                Value::String(s) => push_unique(s),
                Value::Object(map) => {
                    let explicitly_disabled = map.get("off") == Some(&Value::Bool(true))
                        || map.get("enabled").and_then(Value::as_bool) == Some(false)
                        || map.get("disabled").and_then(Value::as_bool) == Some(true);
                    if !explicitly_disabled
                        && let Some(k) = non_empty_str(map, &["key", "apiKey", "api_key"])
                    {
                        push_unique(k);
                    }
                }
                _ => {}
            }
        }
    }
    keys
}

type Capabilities = BTreeMap<String, crate::model_caps::ModelCaps>;

fn extract_models(obj: &serde_json::Map<String, Value>) -> (Vec<String>, Capabilities) {
    let mut caps = BTreeMap::new();
    let mut models = Vec::new();
    if let Some(arr) = obj.get("models").and_then(Value::as_array) {
        for item in arr {
            let name = match item {
                Value::String(s) => Some(s.as_str()),
                Value::Object(m) => non_empty_str(m, &["id", "name", "model"]),
                _ => None,
            };
            if let Some(m) = name.map(str::trim).filter(|s| !s.is_empty())
                && !models.iter().any(|existing| existing == m)
            {
                if let Some(info) =
                    crate::model_caps::ModelCaps::imported(item, m, obj.get("contexts"))
                {
                    caps.insert(m.to_owned(), info);
                }
                models.push(m.to_owned());
            }
        }
    }
    (models, caps)
}

fn extract_quota_groups(obj: &serde_json::Map<String, Value>) -> Vec<QuotaGroup> {
    let mut groups = Vec::new();
    let arr = obj
        .get("quotaGroups")
        .or_else(|| obj.get("quota_groups"))
        .and_then(Value::as_array);
    let Some(arr) = arr else {
        return groups;
    };
    for item in arr {
        let Some(map) = item.as_object() else {
            continue;
        };
        let Some(raw_url) = non_empty_str(map, &["url"]) else {
            continue;
        };
        let Ok(parsed) = Url::parse(raw_url) else {
            continue;
        };
        if !matches!(parsed.scheme(), "http" | "https")
            || parsed.host().is_none()
            || !parsed.username().is_empty()
            || parsed.password().is_some()
        {
            continue;
        }
        let name = non_empty_str(map, &["name"]).unwrap_or("quota").to_owned();
        let used = non_empty_str(map, &["used"]).map(str::to_owned);
        let limit = non_empty_str(map, &["limit"]).map(str::to_owned);
        let remaining = non_empty_str(map, &["remaining"]).map(str::to_owned);
        let unit = non_empty_str(map, &["unit"]).map(str::to_owned);
        let method = non_empty_str(map, &["method"]).map(|m| m.to_ascii_uppercase());
        let mut headers = BTreeMap::new();
        if let Some(hdrs) = map.get("headers").and_then(Value::as_object) {
            for (k, v) in hdrs {
                if let Some(val) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    headers.insert(k.trim().to_owned(), val.to_owned());
                }
            }
        }
        groups.push(QuotaGroup {
            name,
            url: raw_url.to_owned(),
            used,
            limit,
            remaining,
            unit,
            method,
            headers,
        });
    }
    groups
}

/// Magpie keys are addressed by the first five bytes of SHA-256, never by
/// their array index or display label (internal/provider/keys.go, keyID).
fn constrain(
    obj: &serde_json::Map<String, Value>,
    keys: &[String],
    models: &mut Vec<String>,
) -> Result<(), &'static str> {
    if ["off", "enabled", "disabled", "noModels"]
        .iter()
        .any(|k| obj.get(*k).is_some_and(|v| !v.is_boolean()))
    {
        return Err("malformed provider state");
    }
    if obj
        .get("noModels")
        .is_some_and(|v| !v.is_null() && v != false)
    {
        return Err("noModels: explicit empty scope");
    }
    if obj
        .get("models")
        .and_then(Value::as_array)
        .is_some_and(|list| {
            list.iter().any(|m| {
                ["off", "disabled", "enabled", "accountModels", "noModels"]
                    .iter()
                    .any(|k| m.get(*k).is_some())
            })
        })
    {
        return Err("unresolved per-model state");
    }
    if models.is_empty() {
        return Err("dynamic catalog without a static model source");
    }
    if [
        "agentAccounts",
        "agentModels",
        "accountCaps",
        "accountCapsPermille",
        "accountWindowCapsPermille",
        "accountConcurrency",
        "keySpendCaps",
        "keyAccessKeys",
        "accessKeyID",
        "quotaLimit",
        "accountWindowCaps",
        "accountWindowAmounts",
        "accountProxies",
        "keyProtocol",
        "offUntil",
        "modelIDs",
        "disabledModels",
        "fallback",
        "routing",
        "maxAccounts",
        "keepLogin",
        "switchOnly",
        "modelsURL",
        "freeOnly",
        "hiddenApiModels",
    ]
    .iter()
    .any(|k| {
        obj.get(*k).is_some_and(|v| {
            !v.is_null() && v != false && v != "" && v != &json!({}) && v != &json!([])
        })
    }) {
        return Err("unsupported account, dynamic or routing constraints");
    }
    if obj
        .get("keys")
        .is_some_and(|v| !v.is_null() && !v.is_array())
    {
        return Err("malformed key pool");
    }
    if obj.get("keys").and_then(Value::as_array).is_some_and(|a| {
        a.iter().any(|k| {
            k.get("protocol").is_some_and(|p| p != "")
                || k.get("noModels").is_some_and(|v| v != false)
                || k.get("models").is_some_and(|v| !v.is_null())
                || k.get("accountModels").is_some_and(|v| !v.is_null())
                || k.get("offUntil").is_some_and(|v| v != "")
                || ["disabled", "enabled"]
                    .iter()
                    .any(|field| k.get(*field).is_some_and(|v| !v.is_boolean()))
                || k.get("off").is_some_and(|v| !v.is_boolean())
        })
    }) {
        return Err("unsupported key protocol or malformed key state");
    }
    if keys
        .iter()
        .any(|k| k.starts_with('$') || k.starts_with("env:"))
    {
        return Err("indirect key identity");
    }
    if keys.is_empty() {
        return Err("no active key");
    }
    if obj
        .get("keys")
        .and_then(Value::as_array)
        .is_some_and(|pool| {
            pool.iter().any(|entry| {
                entry.get("off") == Some(&Value::Bool(true))
                    && entry
                        .get("key")
                        .and_then(Value::as_str)
                        .is_some_and(|secret| keys.iter().any(|k| k == secret.trim()))
            })
        })
    {
        return Err("conflicting enabled states for one key");
    }
    let Some(raw) = obj.get("accountModels").filter(|v| !v.is_null()) else {
        return Ok(());
    };
    let map = raw.as_object().ok_or("malformed accountModels")?;
    if map.is_empty() {
        return Ok(());
    }

    let mut common = None;
    let mut ids = std::collections::BTreeSet::new();
    for key in keys {
        let id = format!("{:x}", Sha256::digest(key.as_bytes()));
        if !ids.insert(id[..10].to_owned()) {
            return Err("ambiguous key identifier");
        }
        let mut allowed = models.clone();
        if let Some(list) = map.get(&id[..10]) {
            let entries = list.as_array().ok_or("malformed accountModels list")?;
            if entries.is_empty() || entries.iter().any(|m| !m.is_string()) {
                return Err("empty or invalid account permission");
            }
            allowed.retain(|m| entries.iter().any(|v| v == m));
        }
        if allowed.is_empty() {
            return Err("empty account intersection");
        }
        if common.as_ref().is_some_and(|prev| prev != &allowed) {
            return Err("different account permissions in one failover pool");
        }
        common = Some(allowed);
    }
    if map.keys().any(|id| !ids.contains(id)) {
        return Err("unresolved account reference");
    }
    *models = common.unwrap_or_default();
    Ok(())
}

/// Parses an original Magpie `providers.json` document into Magpie-Rust `Provider`s.
fn parse_magpie_providers(
    text: &str,
    names: &mut crate::visibility::Names,
) -> Result<(Vec<Provider>, Vec<String>), String> {
    let root: Value = serde_json::from_str(text).map_err(|_| "invalid providers.json")?;
    if root
        .get("disabledModels")
        .is_some_and(|v| !v.is_null() && !v.as_array().is_some_and(Vec::is_empty))
    {
        return Err("Migration blocked: global disabledModels cannot be represented".into());
    }
    let list = match &root {
        Value::Array(arr) => arr.as_slice(),
        Value::Object(map) => map
            .get("providers")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .ok_or_else(|| {
                "providers.json must be an array or an object with a 'providers' array".to_owned()
            })?,
        _ => {
            return Err(
                "providers.json must be an array or an object with a 'providers' array".into(),
            );
        }
    };

    let mut providers = Vec::new();
    let mut warnings = Vec::new();
    let mut seen_names = Vec::new();

    for (idx, item) in list.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            warnings.push(format!("entry #{}: skipped non-object provider", idx + 1));
            continue;
        };
        let raw_name = non_empty_str(obj, &["id", "name"])
            .ok_or_else(|| format!("entry #{}: missing provider id/name", idx + 1))?;
        let name = match sanitize_provider_name(raw_name) {
            Ok(n) => n,
            Err(_) => {
                warnings.push(format!("entry #{} blocked: invalid identifier", idx + 1));
                continue;
            }
        };
        if seen_names.iter().any(|existing| existing == &name) {
            return Err("Migration blocked: duplicate normalized provider identifiers".into());
        }
        seen_names.push(name.clone());
        let (protocol, base_url) = match parse_protocol_and_url(obj) {
            Ok(v) => v,
            Err(_) => {
                warnings.push(format!(
                    "entry #{} blocked: invalid endpoint or protocol",
                    idx + 1
                ));
                continue;
            }
        };
        let mut keys = extract_keys(obj);
        let (mut models, mut model_caps) = extract_models(obj);
        if let Err(reason) = constrain(obj, &keys, &mut models) {
            warnings.push(format!("entry #{} blocked: {reason}", idx + 1));
            continue;
        }
        model_caps.retain(|m, _| models.contains(m));
        let api_key = Some(keys.remove(0));

        let quota_groups = extract_quota_groups(obj);
        let enabled = !(obj.get("enabled").and_then(Value::as_bool) == Some(false)
            || obj.get("disabled").and_then(Value::as_bool) == Some(true)
            || obj.get("off").and_then(Value::as_bool) == Some(true));

        names.record(raw_name, &name, non_empty_str(obj, &["family"]));

        providers.push(Provider {
            name,
            protocol,
            base_url,
            auth: AuthMode::ApiKey,
            api_key,
            api_keys: keys,
            api_key_env: None,
            oauth: None,
            model_caps,
            models,
            priority: 100,
            weight: 1,
            enabled,
            quota_limit: None,
            quota_reset: None,
            privacy: crate::registry::ProviderPrivacy::Inherit,
            magpie_user_agent: obj
                .get("magpieUserAgent")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            user_agent: obj
                .get("headers")
                .and_then(Value::as_object)
                .and_then(|headers| {
                    headers
                        .iter()
                        .find(|(k, _)| k.eq_ignore_ascii_case("user-agent"))
                        .and_then(|(_, v)| v.as_str())
                        .map(str::to_owned)
                }),
            quota_groups,
        });
    }

    Ok((providers, warnings))
}

pub fn run(args: ImportMagpieArgs, home: Option<PathBuf>) -> Result<(), String> {
    if !args.codex_models.is_empty() || args.undo.is_some() {
        return registry::import_codex(args);
    }
    let source_path = match args.from {
        Some(p) => p,
        None => default_magpie_providers_path(home.as_deref())
            .ok_or("cannot locate ~/.config/magpie/providers.json; pass --from <path>")?,
    };
    let logins_path = args.logins.clone().or_else(|| {
        source_path
            .parent()
            .map(|dir| dir.join("logins.json"))
            .filter(|p| p.is_file())
    });
    let has_oauth_logins = logins_path.as_deref().is_some_and(Path::is_file);

    let mut names = crate::visibility::Names::default();
    let (mut parsed, mut warnings) = if source_path.is_file() {
        let text = fs::read_to_string(&source_path)
            .map_err(|e| format!("cannot read providers.json: {:?}", e.kind()))?;
        parse_magpie_providers(&text, &mut names)?
    } else if !args.no_logins && has_oauth_logins {
        (Vec::new(), Vec::new())
    } else {
        return Err("cannot read providers.json: file not found".into());
    };

    let blocked_logins = !warnings.is_empty();
    let mut login_count = 0usize;
    let mut dynamic_scope = None;
    let mut existing_subscription = None;
    let mut oauth_logins_parsed = 0usize;
    if !args.no_logins && args.logins.is_some() && !has_oauth_logins {
        return Err("Explicit logins.json was not found. No changes written.".into());
    }
    if !args.no_logins
        && let Some(lp) = logins_path.as_deref().filter(|p| p.is_file())
    {
        let logins_text = fs::read_to_string(lp)
            .map_err(|e| format!("cannot read logins.json: {:?}", e.kind()))?;
        let (login_providers, login_warnings) = crate::oauth::parse_magpie_logins(&logins_text)
            .map_err(|_| "unreadable login document")?;
        if !login_warnings.is_empty() {
            warnings.push("Unrecognized subscription entries skipped".into());
        }
        let raw: Value = serde_json::from_str(&logins_text).map_err(|_| "invalid login data")?;
        let entries = raw
            .as_array()
            .or_else(|| raw["logins"].as_array())
            .ok_or("invalid login data")?;
        login_count = entries.len();
        let (login_models, login_caps) = entries
            .first()
            .and_then(Value::as_object)
            .map(extract_models)
            .unwrap_or_default();
        let ambiguous = login_models.is_empty()
            || entries.iter().any(|item| {
                item.get("models")
                    .and_then(Value::as_array)
                    .is_none_or(|ms| ms.iter().any(|m| !m.is_string()))
            })
            || blocked_logins
            || entries.len() != 1
            || entries.iter().any(|v| {
                v.get("on").is_some_and(|on| on != true)
                    || [
                        "off",
                        "disabled",
                        "offUntil",
                        "noModels",
                        "accountModels",
                        "enabled",
                        "providerID",
                        "lapsed",
                        "paused",
                        "until",
                    ]
                    .iter()
                    .any(|k| v.get(*k).is_some())
            });
        if entries.len() == 1
            && entries[0].get("models").is_none()
            && let [dynamic] = login_providers.as_slice()
            && dynamic
                .oauth
                .as_ref()
                .and_then(|o| o.effective_account_id())
                .is_some()
        {
            dynamic_scope = Some(registry::ImportScope::new(dynamic));
        }
        if ambiguous && !entries.is_empty() {
            warnings.push("Subscription migration blocked: missing static models, ambiguous account ownership or unsupported login scope; import separately with verified permissions.".into());
        }
        for mut lp_prov in login_providers.into_iter().filter(|_| !ambiguous) {
            lp_prov.models = login_models.clone();
            lp_prov.model_caps = login_caps.clone();
            if parsed.iter().any(|existing| existing.name == lp_prov.name) {
                warnings.push(format!(
                    "OAuth login '{}' collided with a provider name in providers.json and was skipped",
                    lp_prov.name
                ));
                continue;
            }
            oauth_logins_parsed += 1;
            parsed.push(lp_prov);
        }
    }

    let rules = if !source_path.is_file() && !has_oauth_logins {
        Default::default()
    } else {
        crate::visibility::read(
            &source_path.with_file_name("settings.json"),
            &names,
            args.no_visibility,
        )?
    };

    let mut picker_changes = Vec::new();
    let mut imported = Vec::new();
    let mut overwritten = Vec::new();
    let mut skipped = Vec::new();
    let mut oauth_imported = Vec::new();
    let mut summaries = Vec::new();
    let mut partial = !warnings.is_empty();
    let requested_entries = partial || !parsed.is_empty() || login_count > 0;
    let mut matching_routes = 0usize;

    // Preview and commit must make the same decisions. Commit under the registry lock.
    let apply = |reg: &mut registry::Registry| -> Result<(bool, ()), String> {
        // A matching local subscription is useful for migration planning only.
        // Never replace an existing login or assume its catalog matches a dynamic one.
        if let Some(scope) = dynamic_scope.as_ref() {
            let mut matches = reg
                .providers
                .values()
                .filter(|p| p.enabled && p.oauth.is_some() && scope.matches(p));
            if let Some(p) = matches.next()
                && matches.next().is_none()
            {
                existing_subscription = Some(p.models.len());
            }
        }
        let before_picker = warnings.len();
        picker_changes =
            crate::visibility::merge(&mut reg.model_pickers, rules, args.overwrite, &mut warnings);
        partial |= warnings.len() != before_picker;
        let mut dirty = !picker_changes.is_empty();
        for (index, provider) in parsed.into_iter().enumerate() {
            let name = provider.name.clone();
            let is_oauth = provider.auth == AuthMode::Oauth;
            let label = if args.dry_run && !is_oauth {
                format!("route-{}", index + 1)
            } else {
                name.clone()
            };
            let existed = reg.providers.contains_key(&name);
            let scope = registry::ImportScope::new(&provider);
            let conflict = reg.provider_aliases.contains_key(&name)
                || name == "group"
                || reg.providers.get(&name).is_some_and(|prev| {
                    !scope.matches(prev)
                        || prev.models != provider.models
                        || prev.enabled != provider.enabled
                        || reg
                            .imported_scopes
                            .get(&name)
                            .is_some_and(|old| old != &scope)
                });
            if existed && !conflict {
                matching_routes += 1;
            }
            if conflict {
                warnings.push("Existing route blocked: account, endpoint, enabled state or manual catalog differs; registry entry preserved.".into());
            }
            if provider.configured_key_count() > 1 && !existed {
                warnings.push(format!("Route #{} uses equivalent-scope key failover. Use a verified single-key fixture for slot attribution.",index+1));
            }
            let action = if conflict || (existed && !args.overwrite) {
                skipped.push(label.clone());
                "skipped"
            } else if existed {
                overwritten.push(label.clone());
                if is_oauth {
                    oauth_imported.push(name.clone());
                }
                "overwritten"
            } else {
                imported.push(label.clone());
                if is_oauth {
                    oauth_imported.push(name.clone());
                }
                "imported"
            };

            let entry = json!({
                "name": label,
                "action": action,
                "protocol": provider.protocol.as_str(),
                "auth": provider.auth.as_str(),
                "base_url": "redacted",
                "api_key_count": provider.configured_key_count(),
                "models": provider.models,
                "quota_groups": vec!["redacted";provider.quota_groups.len()],
                "enabled": provider.enabled,
            });

            summaries.push(entry);
            if action != "skipped" {
                reg.imported_scopes.insert(name.clone(), scope);
                reg.providers.insert(provider.name.clone(), provider);
                dirty = true;
            }
        }
        partial |= !skipped.is_empty() || login_count != oauth_imported.len();
        if args.reject_partial && partial && !args.dry_run {
            return Err("Import stopped before writing: requested entries were blocked or skipped. Review import-magpie --dry-run --json.".into());
        }
        Ok((dirty, ()))
    };
    let saved_path = if args.dry_run {
        apply(&mut registry::load()?)?;
        registry::registry_path()
    } else {
        Some(registry::update(apply)?.0)
    };

    // A matching route is an idempotent skip. Keep the normal report available
    // on stdout even when every requested entry was blocked.
    let outcome = if !args.dry_run
        && requested_entries
        && matching_routes == 0
        && imported.is_empty()
        && overwritten.is_empty()
        && picker_changes.is_empty()
    {
        Err("All requested entries were blocked. Nothing was written. Review the warnings with import-magpie --dry-run --json before retrying.".into())
    } else {
        Ok(())
    };
    if args.json {
        let out = json!({
            "source": "providers.json",
            "logins_source": logins_path.as_ref().map(|_| "logins.json"),
            "target": saved_path.as_ref().map(|_| "magpie.json"),
            "dry_run": args.dry_run,
            "overwrite": args.overwrite,
            "no_logins": args.no_logins,
            "model_picker_changes": picker_changes,
            "imported": imported,
            "overwritten": overwritten,
            "skipped": skipped,
            "warnings": warnings,
            "oauth_logins_detected": has_oauth_logins,
            "oauth_logins_found": login_count,
            "oauth_logins_eligible": oauth_logins_parsed,
            "matching_existing_routes": matching_routes,
            "dynamic_login_existing_model_count": existing_subscription,
            "partial": partial,
            "oauth_logins_imported": oauth_imported,
            "providers": summaries,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?
        );
        return outcome;
    }

    let mode = if args.dry_run { " (dry run)" } else { "" };
    println!("Magpie-Rust import-magpie{mode}: providers.json");
    if partial {
        println!("  Partial import: some entries were blocked or skipped.");
    }
    if let Some(n) = existing_subscription {
        println!(
            "  Existing subscription account matches ({n} local models). Dynamic model availability is unverified. No login replaced."
        );
    }
    if summaries.is_empty() {
        println!("  (no importable providers found)");
    } else {
        for item in &summaries {
            let action = item["action"].as_str().unwrap_or("imported");
            let name = item["name"].as_str().unwrap_or_default();
            let proto = item["protocol"].as_str().unwrap_or_default();
            let url = item["base_url"].as_str().unwrap_or_default();
            let auth = item["auth"].as_str().unwrap_or("api-key");
            let model_count = item["models"].as_array().map_or(0, Vec::len);
            if auth == "oauth" {
                println!(
                    "  [{action:<11}] {name:<16} {proto:<16} {url}  (oauth: configured, {model_count} model(s))"
                );
            } else {
                let key_count = item["api_key_count"].as_u64().unwrap_or(0);
                let qg_count = item["quota_groups"].as_array().map_or(0, Vec::len);
                let key_label = if key_count == 1 {
                    "1 key".to_owned()
                } else {
                    format!("{key_count} keys")
                };
                let qg_label = if qg_count > 0 {
                    format!(", {qg_count} quota group(s)")
                } else {
                    String::new()
                };
                println!(
                    "  [{action:<11}] {name:<16} {proto:<16} {url}  ({key_label}, {model_count} model(s){qg_label})"
                );
            }
        }
    }
    if !picker_changes.is_empty() {
        println!("  Model picker changes for {}", picker_changes.join(", "));
    }
    for warn in &warnings {
        println!("  warning: {warn}");
    }
    if !skipped.is_empty() {
        println!(
            "  Skipped existing routes. Review account and catalog conflicts before retrying."
        );
    }
    if !args.dry_run && (!imported.is_empty() || !overwritten.is_empty()) && saved_path.is_some() {
        println!(
            "Saved {} provider(s) to magpie.json (mode 0600, raw keys and OAuth tokens never echoed).",
            imported.len() + overwritten.len()
        );
    }
    if has_oauth_logins && args.no_logins {
        println!(
            "Note: logins.json was detected and skipped due to --no-logins (import anytime with `magpie-rust auth import magpie`)."
        );
    } else if !args.dry_run && !oauth_imported.is_empty() {
        println!(
            "Imported {} official OAuth subscription account(s) from logins.json (pure-Rust auto-refresh enabled; check `magpie-rust auth status`).",
            oauth_imported.len()
        );
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permissions_follow_actual_key_identity_and_never_join_different_scopes() {
        let id = |key: &str| format!("{:x}", Sha256::digest(key.as_bytes()))[..10].to_string();
        let mut src = json!({"keys":[{"key":"second"},{"key":"first"}],"models":["shared","extra"],
            "accountModels":{(id("first")):["shared"],(id("second")):["shared"]}});
        let check = |source: &Value| {
            let object = source.as_object().unwrap();
            let mut models = extract_models(object).0;
            constrain(object, &extract_keys(object), &mut models)?;
            Ok::<_, &str>(models)
        };
        assert_eq!(check(&src).unwrap(), ["shared"]);
        src["keys"].as_array_mut().unwrap().reverse();
        assert_eq!(check(&src).unwrap(), ["shared"]);
        src["accountModels"][id("first")] = json!(["extra"]);
        assert!(check(&src).unwrap_err().contains("pool"));
        src["accountModels"][id("first")] = json!([]);
        assert!(check(&src).is_err());
        src["accountModels"] = json!({(id("second")):["shared"]});
        src["keys"][0]["off"] = json!(true);
        assert_eq!(check(&src).unwrap(), ["shared"]);
        src["keys"][1]["off"] = json!(true);
        assert!(check(&src).is_err());
    }

    #[test]
    fn normalizes_trailing_v1_and_slashes() {
        assert_eq!(
            normalize_base_url("https://api.example.invalid/v1").unwrap(),
            "https://api.example.invalid"
        );
        assert_eq!(
            normalize_base_url("https://api.example.invalid/v1/").unwrap(),
            "https://api.example.invalid"
        );
        assert_eq!(
            normalize_base_url("https://api.example.invalid/sub/v1").unwrap(),
            "https://api.example.invalid/sub"
        );
        assert_eq!(
            normalize_base_url("https://api.example.invalid/").unwrap(),
            "https://api.example.invalid"
        );
    }

    #[test]
    fn parses_anthropic_responses_multi_keys_and_quota_groups_without_duplicates() {
        let sample = json!({
            "providers": [
                {
                    "id": "mock-responses",
                    "magpieUserAgent": true,
                    "headers": {"uSeR-aGeNt": "custom/1", "Authorization": "ignored"},
                    "name": "mock-responses",
                    "key": "sk-key-one",
                    "keys": [
                        {"key": "sk-key-one"},
                        {"key": "sk-key-two"},
                        {"key": "sk-key-disabled", "disabled": true},
                        "sk-key-three"
                    ],
                    "responses": "https://responses.example.invalid/v1",
                    "baseAPI": "responses",
                    "models": ["gpt-mock-a", "gpt-mock-b", "gpt-mock-a"]
                },
                {
                    "id": "mock-claude",
                    "name": "mock-claude",
                    "key": "sk-ant-only",
                    "anthropic": "https://anthropic.example.invalid/",
                    "baseAPI": "anthropic",
                    "models": ["claude-mock-1"],
                    "quotaGroups": [
                        {
                            "name": "DailyBudget",
                            "url": "https://anthropic.example.invalid/key/info",
                            "used": "$info.spend",
                            "limit": "$info.max_budget"
                        }
                    ]
                }
            ]
        });

        let (providers, warnings) =
            parse_magpie_providers(&sample.to_string(), &mut Default::default()).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(providers.len(), 2);

        let resp = &providers[0];
        assert_eq!(resp.name, "mock-responses");
        assert!(resp.magpie_user_agent);
        assert_eq!(resp.user_agent.as_deref(), Some("custom/1"));
        assert_eq!(resp.protocol, Protocol::OpenaiResponses);
        assert_eq!(resp.base_url, "https://responses.example.invalid");
        assert_eq!(
            resp.resolve_api_keys(),
            vec!["sk-key-one", "sk-key-two", "sk-key-three"]
        );
        assert_eq!(resp.models, vec!["gpt-mock-a", "gpt-mock-b"]);
        let resp_pub = resp.public_json().to_string();
        assert!(!resp_pub.contains("sk-key-one"));
        assert!(!resp_pub.contains("sk-key-two"));
        assert!(!resp_pub.contains("sk-key-three"));

        let ant = &providers[1];
        assert_eq!(ant.name, "mock-claude");
        assert_eq!(ant.protocol, Protocol::Anthropic);
        assert_eq!(ant.base_url, "https://anthropic.example.invalid");
        assert_eq!(ant.resolve_api_keys(), vec!["sk-ant-only"]);
        assert_eq!(ant.quota_groups.len(), 1);
        assert_eq!(ant.quota_groups[0].name, "DailyBudget");
        assert_eq!(ant.quota_groups[0].used.as_deref(), Some("$info.spend"));
        assert_eq!(
            ant.quota_groups[0].limit.as_deref(),
            Some("$info.max_budget")
        );
    }
}
