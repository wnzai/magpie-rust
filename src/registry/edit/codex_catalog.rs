use super::*;
mod first_import;
use crate::oauth::{
    CODEX_DEFAULT_BASE_URL, CODEX_DEFAULT_CLIENT_ID, CODEX_DEFAULT_TOKEN_URL, CachedOAuthEntry,
    OAuthProviderKind, decode_jwt_payload, extract_jwt_exp, now_unix_s,
};
pub(crate) use first_import::import_codex;
use reqwest::{StatusCode, header};
use std::collections::HashSet;

// The upstream filters model listings by the asking client's version.
// Original Magpie documents 0.177.0 as the version that can list GPT-6.3 Astra.
const DEFAULT_CLIENT_VERSION: &str = "0.177.0";
const BAD_CATALOG: &str = "The Codex account returned an invalid or empty model catalog.";
const STALE: &str = "The Codex catalog update has changed. Preview it again before applying.";
const INVALID_UNDO: &str = "The undo receipt does not match the current Codex catalog.";

#[derive(Args)]
pub struct SyncArgs {
    /// Canonical ID of an existing official Codex OAuth provider.
    name: String,
    /// Model slugs to append. Omit to list choices.
    #[arg(long, value_delimiter = ',', conflicts_with = "undo")]
    models: Vec<String>,
    /// Codex client version to query, in major.minor.patch form.
    #[arg(long, default_value = DEFAULT_CLIENT_VERSION, value_parser = client_version)]
    client_version: String,
    /// Apply the exact change from a preview. Omit to preview.
    #[arg(
        long,
        value_name = "REVISION",
        requires = "models",
        conflicts_with = "undo"
    )]
    apply: Option<String>,
    /// Remove the additions identified by an apply receipt.
    #[arg(long, value_name = "RECEIPT")]
    undo: Option<String>,
}

fn client_version(value: &str) -> std::result::Result<String, &'static str> {
    if value.len() <= 24
        && value.split('.').count() == 3
        && value.split('.').all(|part| {
            part.parse::<u32>().is_ok() && part.bytes().all(|byte| byte.is_ascii_digit())
        })
    {
        Ok(value.to_owned())
    } else {
        Err("use a numeric Codex client version in major.minor.patch form")
    }
}

#[derive(Deserialize)]
struct Catalog {
    models: Vec<Row>,
}

#[derive(Deserialize)]
struct Row {
    slug: String,
    visibility: String,
    #[serde(default)]
    supported_reasoning_levels: Value,
}

#[derive(Debug, Default)]
struct Listed {
    models: Vec<String>,
    levels: BTreeMap<String, Vec<String>>,
}

impl Catalog {
    fn listed(bytes: &[u8]) -> std::result::Result<Listed, String> {
        let catalog: Self = serde_json::from_slice(bytes).map_err(|_| BAD_CATALOG)?;
        let mut seen = HashSet::new();
        let mut listed = Listed::default();
        for row in catalog.models {
            let slug = row.slug;
            if slug.is_empty()
                || slug.len() > 128
                || !slug.as_bytes()[0].is_ascii_alphanumeric()
                || !slug
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
                || !seen.insert(slug.clone())
            {
                return Err(BAD_CATALOG.into());
            }
            if row.visibility == "list" {
                if let Some(levels) = crate::model_caps::levels(&row.supported_reasoning_levels) {
                    listed.levels.insert(slug.clone(), levels);
                }
                listed.models.push(slug);
            }
        }
        if listed.models.is_empty() {
            return Err(BAD_CATALOG.into());
        }
        Ok(listed)
    }
}

fn provider<'a>(registry: &'a Registry, name: &str) -> std::result::Result<&'a Provider, String> {
    let p = registry
        .providers
        .get(name)
        .filter(|p| {
            p.name == name && p.auth == AuthMode::Oauth && p.protocol == Protocol::OpenaiResponses
        })
        .ok_or("Specify the canonical ID of an existing Codex OAuth provider.")?;
    let oauth = p
        .oauth
        .as_ref()
        .ok_or("The provider has no saved OAuth credentials.")?;
    if oauth.provider != OAuthProviderKind::Codex
        || oauth.effective_client_id() != Some(CODEX_DEFAULT_CLIENT_ID)
        || oauth.effective_token_url() != CODEX_DEFAULT_TOKEN_URL
        || !p
            .parsed_url()
            .is_some_and(|url| url.as_str().trim_end_matches('/') == CODEX_DEFAULT_BASE_URL)
    {
        return Err("Catalog sync requires the official Codex OAuth client and endpoints.".into());
    }
    Ok(p)
}

fn principal(p: &Provider) -> std::result::Result<(String, String), &'static str> {
    const BAD_IDENTITY: &str = "Cannot establish the saved Codex OAuth workspace and user.";
    let oauth = p.oauth.as_ref().ok_or(BAD_IDENTITY)?;
    let payload = decode_jwt_payload(oauth.effective_access_token().ok_or(BAD_IDENTITY)?)
        .ok_or(BAD_IDENTITY)?;
    let claims = payload
        .get("https://api.openai.com/auth")
        .ok_or(BAD_IDENTITY)?;
    // The forwarding account and the access token must identify the same
    // workspace. Also bind the user because members can share a workspace ID.
    let workspace = claims
        .get("chatgpt_account_id")
        .and_then(Value::as_str)
        .ok_or(BAD_IDENTITY)?;
    let user = claims
        .get("chatgpt_user_id")
        .and_then(Value::as_str)
        .ok_or(BAD_IDENTITY)?;
    let account_id = oauth.effective_account_id().ok_or(BAD_IDENTITY)?;
    if workspace != account_id || workspace.is_empty() || user.trim().is_empty() {
        return Err(BAD_IDENTITY);
    }
    Ok((account_id, user.to_owned()))
}

fn fetch_official(p: &Provider, version: &str) -> std::result::Result<Listed, String> {
    Catalog::listed(&official_bytes(p, version)?)
}

fn official_bytes(p: &Provider, version: &str) -> std::result::Result<Vec<u8>, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "Cannot start the Codex catalog HTTP client.")?;
    runtime.block_on(fetch_bytes(
        p,
        version,
        &format!("{CODEX_DEFAULT_BASE_URL}/models"),
    ))
}

#[cfg(test)]
async fn fetch_at(p: &Provider, version: &str, url: &str) -> std::result::Result<Listed, String> {
    Catalog::listed(&fetch_bytes(p, version, url).await?)
}

async fn fetch_bytes(
    p: &Provider,
    version: &str,
    url: &str,
) -> std::result::Result<Vec<u8>, String> {
    const MAX_BYTES: usize = 16 * 1024 * 1024;
    const UNAVAILABLE: &str = "Cannot read the official Codex model catalog.";
    let oauth = p.oauth.as_ref().ok_or(UNAVAILABLE)?;
    let now = now_unix_s();
    if !oauth.effective_expires_at().is_some_and(|exp| exp > now)
        || oauth
            .effective_access_token()
            .and_then(extract_jwt_exp)
            .is_some_and(|exp| exp <= now)
    {
        return Err("The saved Codex access token is expired or has no known expiry. Catalog sync does not refresh it.".into());
    }
    // Reuse the existing Codex request authentication without entering the
    // OAuth manager, whose forwarding path can refresh stored credentials.
    let entry = CachedOAuthEntry::from_config(oauth.clone());
    let mut headers = header::HeaderMap::new();
    crate::apply_oauth_headers(&mut headers, &entry).map_err(|_| UNAVAILABLE)?;
    for name in [
        header::CONTENT_TYPE,
        header::HeaderName::from_static("openai-beta"),
    ] {
        headers.remove(name);
    }
    headers.insert(
        header::ACCEPT,
        header::HeaderValue::from_static("application/json"),
    );
    headers.insert(
        "version",
        header::HeaderValue::from_str(version).map_err(|_| UNAVAILABLE)?,
    );
    headers.insert(
        header::USER_AGENT,
        header::HeaderValue::from_str(&format!("codex_cli_rs/{version}"))
            .map_err(|_| UNAVAILABLE)?,
    );
    for name in [header::AUTHORIZATION.as_str(), "chatgpt-account-id"] {
        if let Some(value) = headers.get_mut(name) {
            value.set_sensitive(true);
        }
    }
    let client = reqwest::Client::builder()
        .https_only(!cfg!(test))
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|_| UNAVAILABLE)?;
    let mut response = client
        .get(url)
        .query(&[("client_version", version)])
        .headers(headers)
        .send()
        .await
        .map_err(|_| UNAVAILABLE)?;
    if response.status() != StatusCode::OK {
        return Err(format!(
            "The official Codex model catalog returned HTTP {}.",
            response.status().as_u16()
        ));
    }
    if response
        .content_length()
        .is_some_and(|size| size > MAX_BYTES as u64)
    {
        return Err(BAD_CATALOG.into());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| UNAVAILABLE)? {
        if chunk.len() > MAX_BYTES - body.len() {
            return Err(BAD_CATALOG.into());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

fn fingerprint(
    operation: &str,
    p: &Provider,
    principal: &(String, String),
    scope: Option<&ImportScope>,
    models: &[String],
    added: &[String],
) -> String {
    let state = serde_json::to_vec(&(
        operation,
        &p.name,
        principal,
        ImportScope::identity(p),
        scope,
        models,
        added,
        &p.model_caps,
    ))
    .expect("serializable catalog state");
    format!("{:x}", Sha256::digest(state))
}

// Keep unrecognized fields and exact user values in every pre-existing row.
fn raw_caps(document: &Object, name: &str) -> Result<Option<Object>> {
    let entries = providers(document)?;
    let entry = entries.get(name).ok_or(Error::Missing)?;
    let fields: Object = serde_json::from_str(entry.get()).map_err(|_| Error::Read)?;
    fields
        .get("model_caps")
        .map(|v| serde_json::from_str(v.get()).map_err(|_| Error::Read))
        .transpose()
}

fn save_models(
    path: &Path,
    document: Object,
    name: &str,
    models: &[String],
    caps: Option<Object>,
) -> Result<()> {
    let entries = providers(&document)?;
    let entry = entries.get(name).ok_or(Error::Missing)?;
    let mut fields: Object = serde_json::from_str(entry.get()).map_err(|_| Error::Read)?;
    fields.insert(
        "models".into(),
        serde_json::value::to_raw_value(models).map_err(|_| Error::Invalid)?,
    );
    if let Some(caps) = caps {
        fields.insert(
            "model_caps".into(),
            serde_json::value::to_raw_value(&caps).map_err(|_| Error::Invalid)?,
        );
    } else {
        fields.remove("model_caps");
    }
    let updated = serde_json::value::to_raw_value(&fields).map_err(|_| Error::Invalid)?;
    write_provider(path, document, entries, name, updated)
}

fn undo(path: &Path, name: &str, receipt: &str) -> std::result::Result<Value, String> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let _lock = lock_registry_dir(dir, path).map_err(|_| Error::Write.message())?;
    let (registry, document) = read(path).map_err(Error::message)?;
    let p = provider(&registry, name)?;
    let principal = principal(p)?;
    let (count, digest) = receipt.split_once(':').ok_or(INVALID_UNDO)?;
    let count: usize = count.parse().map_err(|_| INVALID_UNDO)?;
    let mut caps = raw_caps(&document, name).map_err(Error::message)?;
    // Old receipts were just count:digest. New ones identify only the rows
    // inserted by this apply, including a levels-only backfill (count zero).
    let (operation, digest) = if let Some((metadata, digest)) = digest.rsplit_once(':') {
        let (present, ids) = metadata.split_once(':').ok_or(INVALID_UNDO)?;
        let rows = caps.as_mut().ok_or(INVALID_UNDO)?;
        for id in ids.split(',') {
            let raw = rows.remove(id).ok_or(INVALID_UNDO)?;
            // Typed deserialization drops unknown fields and normalizes levels.
            // Refuse to delete even an extension or an unrecognized user level.
            if serde_json::from_str::<Value>(raw.get()).map_err(|_| INVALID_UNDO)?
                != json!(p.model_caps.get(id))
            {
                return Err(INVALID_UNDO.into());
            }
        }
        if present == "new" && rows.is_empty() {
            caps = None;
        }
        (format!("undo/{count}/{metadata}"), digest)
    } else if count > 0 {
        ("undo".to_owned(), digest)
    } else {
        return Err(INVALID_UNDO.into());
    };
    let split = p.models.len().checked_sub(count).ok_or(INVALID_UNDO)?;
    let (before, added) = p.models.split_at(split);
    if fingerprint(
        &operation,
        p,
        &principal,
        registry.imported_scopes.get(name),
        &p.models,
        added,
    ) != digest
    {
        return Err(INVALID_UNDO.into());
    }
    save_models(path, document, name, before, caps).map_err(Error::message)?;
    Ok(json!({"status": "undone", "removed": added}))
}

fn run_at(
    args: SyncArgs,
    path: &Path,
    fetch: impl FnOnce(&Provider, &str) -> std::result::Result<Listed, String>,
) -> std::result::Result<Value, String> {
    if let Some(receipt) = &args.undo {
        return undo(path, &args.name, receipt);
    }
    let dir = path.parent().unwrap_or(Path::new("."));
    // Release both the lock and the old registry before waiting on the network.
    let (fetched_for, listed) = {
        let registry = {
            let _shared = try_lock_shared_registry_dir(dir);
            read(path).map_err(Error::message)?.0
        };
        let saved = provider(&registry, &args.name)?;
        let identity = principal(saved)?;
        let listed = fetch(saved, &args.client_version)?;
        (identity, listed)
    };

    // A list or preview for a previous member is misleading even when a later
    // apply would reject it. Check the current identity and scope on all paths.
    let _lock = if args.apply.is_some() {
        Some(lock_registry_dir(dir, path).map_err(|_| Error::Write.message())?)
    } else {
        try_lock_shared_registry_dir(dir)
    };
    let (registry, document) = read(path).map_err(Error::message)?;
    let p = provider(&registry, &args.name)?;
    let principal = principal(p)?;
    if principal != fetched_for {
        return Err(STALE.into());
    }
    let scope = registry.imported_scopes.get(&args.name);
    if scope.is_some_and(|s| !s.enabled || !s.matches(p)) {
        return Err("The saved import scope does not authorize this Codex account.".into());
    }
    let available: Vec<_> = listed
        .models
        .into_iter()
        .filter(|id| scope.is_none_or(|s| s.models.contains(id)))
        .collect();
    if args.models.is_empty() {
        return Ok(json!({"status": "listed", "available": available}));
    }
    let mut selected = HashSet::new();
    if args
        .models
        .iter()
        .any(|id| !available.contains(id) || !selected.insert(id))
    {
        return Err("Select unique model slugs listed for this account and allowed by its saved import scope.".into());
    }
    let levels: BTreeMap<_, _> = listed
        .levels
        .into_iter()
        .filter(|(id, _)| selected.contains(id) && !p.model_caps.contains_key(id))
        .collect();
    let added: Vec<_> = args
        .models
        .into_iter()
        .filter(|id| !p.models.contains(id))
        .collect();
    // Adding a slug may change unqualified requests even though no agent
    // binding was edited. Tie the preview to these competing routes as well.
    let competing: Vec<_> = registry
        .providers
        .values()
        .filter(|other| other.enabled && other.name != p.name)
        .flat_map(|other| {
            added
                .iter()
                .filter(|id| other.models.contains(id))
                .map(move |id| (id, &other.name, other.protocol, other.priority))
        })
        .collect();
    let conflicts: Vec<_> = added
        .iter()
        .filter(|id| competing.iter().any(|(slug, ..)| slug == id))
        .collect();
    let routing = serde_json::to_string(&(&args.client_version, p.priority, &competing, &levels))
        .map_err(|_| STALE)?;
    let revision = fingerprint(
        &format!("apply/{routing}"),
        p,
        &principal,
        scope,
        &p.models,
        &added,
    );
    if args
        .apply
        .as_ref()
        .is_some_and(|expected| *expected != revision)
    {
        return Err(STALE.into());
    }
    if added.is_empty() && levels.is_empty() {
        return Ok(json!({"status": "unchanged", "added": []}));
    }
    if args.apply.is_none() {
        return Ok(
            json!({"status": "preview", "added": added, "levels": levels, "revision": revision, "bare_model_conflicts": conflicts}),
        );
    }
    let mut models = p.models.clone();
    models.extend(added.iter().cloned());
    let mut caps = raw_caps(&document, &args.name).map_err(Error::message)?;
    let mut updated = p.clone();
    let count = added.len();
    let (operation, prefix) = if levels.is_empty() {
        ("undo".to_owned(), count.to_string())
    } else {
        let presence = if caps.is_some() { "existing" } else { "new" };
        let rows = caps.get_or_insert_with(Object::new);
        for (id, values) in &levels {
            let row = json!({"levels": values});
            rows.insert(
                id.clone(),
                serde_json::value::to_raw_value(&row).map_err(|_| STALE)?,
            );
            updated
                .model_caps
                .insert(id.clone(), serde_json::from_value(row).map_err(|_| STALE)?);
        }
        let ids = levels.keys().cloned().collect::<Vec<_>>().join(",");
        let metadata = format!("{presence}:{ids}");
        (
            format!("undo/{count}/{metadata}"),
            format!("{count}:{metadata}"),
        )
    };
    let digest = fingerprint(&operation, &updated, &principal, scope, &models, &added);
    let receipt = format!("{prefix}:{digest}");
    save_models(path, document, &args.name, &models, caps).map_err(Error::message)?;
    Ok(json!({"status": "applied", "added": added, "undo": receipt}))
}

pub fn run(args: SyncArgs) -> std::result::Result<(), String> {
    let path = registry_path().ok_or("Cannot find the registry directory.")?;
    println!("{}", run_at(args, &path, fetch_official)?);
    Ok(())
}

#[cfg(test)]
mod tests;
