//! A separate, all-or-nothing import. Never mix the network operation with
//! offline provider migration or infer permission from OAuth defaults.
use super::*;
use crate::{import::ImportMagpieArgs, oauth};
use std::result::Result as StdResult;

const SOURCE: &str = "Expected one enabled, unrestricted official Codex login with matching identity and a valid access token.";
const CONFLICT: &str = "Cannot safely add a first Codex account to this registry.";
const NAME: &str = "codex-oauth";
const AUTH: &str = "https://api.openai.com/auth";

fn unique(bytes: &[u8]) -> Option<Value> {
    let (value, duplicate) = crate::block_patterns::parse_json_checking_duplicates(bytes).ok()?;
    (!duplicate).then_some(value)
}

fn only(value: &Value, fields: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|o| o.keys().all(|key| fields.contains(&key.as_str())))
}

fn claims(token: &str) -> Option<Value> {
    let mut parts = token.split('.');
    let header = parts.next()?;
    let payload = parts.next()?;
    let signature = parts.next()?;
    if header.is_empty() || signature.is_empty() || parts.next().is_some() {
        return None;
    }
    unique(&oauth::base64url_decode(payload)?)
}

// Only accept an unambiguous export. An unsupported sibling document may
// constrain this login even if the selected slug is listed by the vendor.
fn source(path: &Path) -> Option<(Provider, [u8; 32])> {
    if path.file_name()? != "logins.json" || !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    for name in ["providers.json", "settings.json"] {
        let sibling = path.with_file_name(name);
        match sibling.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Ok(m) if m.is_file() => (),
            _ => return None,
        }
        let doc = unique(&fs::read(sibling).ok()?)?;
        if doc != json!({})
            && !(name == "providers.json" && (doc == json!([]) || doc == json!({"providers":[]})))
        {
            return None;
        }
    }
    let bytes = fs::read(path).ok()?;
    let root = unique(&bytes)?;
    let [entry] = root.as_array()?.as_slice() else {
        return None;
    };
    if !only(
        entry,
        &[
            "agent",
            "id",
            "user",
            "on",
            "auth",
            "plan",
            "seen",
            "order",
            "renewed",
            "accessSku",
            "accessOnly",
        ],
    ) || entry["agent"] != "codex"
        || entry["on"] != true
    {
        return None;
    }
    let auth = &entry["auth"];
    let tokens = &auth["tokens"];
    if !only(
        auth,
        &["auth_mode", "OPENAI_API_KEY", "tokens", "last_refresh"],
    ) || !auth["OPENAI_API_KEY"].is_null()
        || auth.get("auth_mode").is_some_and(|v| v != "chatgpt")
        || !only(
            tokens,
            &[
                "access_token",
                "account_id",
                "id_token",
                "refresh_token",
                "client_id",
            ],
        )
        || tokens
            .get("client_id")
            .is_some_and(|v| v != CODEX_DEFAULT_CLIENT_ID)
    {
        return None;
    }
    let access = tokens["access_token"].as_str()?;
    let payload = claims(access)?;
    let workspace = tokens["account_id"].as_str()?;
    let member = payload[AUTH]["chatgpt_user_id"].as_str()?;
    let email = payload["https://api.openai.com/profile"]["email"].as_str()?;
    if [workspace, member, email]
        .iter()
        .any(|v| v.is_empty() || v.trim() != *v)
        || access.trim() != access
        || payload["exp"].as_u64()? <= now_unix_s()
        || payload["client_id"] != CODEX_DEFAULT_CLIENT_ID
        || payload
            .get("iss")
            .is_some_and(|v| v != "https://auth.openai.com")
        || payload
            .get("nbf")
            .is_some_and(|v| v.as_u64().is_none_or(|t| t > now_unix_s()))
        || payload.get("email").is_some_and(|v| v != email)
        || payload[AUTH]["chatgpt_account_id"] != workspace
        || entry["user"] != email
        || payload[AUTH].get("user_id").is_some_and(|id| id != member)
    {
        return None;
    }
    if let Some(id) = tokens.get("id_token") {
        let id = claims(id.as_str()?)?;
        if id[AUTH]["chatgpt_account_id"] != workspace
            || id[AUTH]["chatgpt_user_id"] != member
            || id["email"] != email
            || id[AUTH].get("user_id").is_some_and(|v| v != member)
            || id.get("aud").is_some_and(|v| v != CODEX_DEFAULT_CLIENT_ID)
            || id
                .get("iss")
                .is_some_and(|v| v != "https://auth.openai.com")
        {
            return None;
        }
    }
    // The official GET authenticates the token. Never retain an unverified
    // refresh credential, ID token, or the parser's default model list.
    let mut config = oauth::parse_codex_auth_value(auth).ok()?;
    config.refresh_token = None;
    config.id_token = None;
    config.import_source = Some("magpie".into());
    let mut p = oauth::provider_from_oauth(NAME.into(), config, None, None).ok()?;
    p.models.clear();
    principal(&p).ok()?;
    Some((p, hash_bytes(&bytes)))
}

fn release(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.split('.');
    let mut numbers = [0; 3];
    for number in &mut numbers {
        let part = parts.next()?;
        *number = part.parse().ok()?;
        if part != number.to_string() {
            return None;
        }
    }
    parts.next().is_none().then_some(numbers)
}

// Discovery lists explicit choices. Never select one, or accept a model
// requiring Daybreak (advertised without a standard alternative).
fn standard_access(value: &Value) -> bool {
    if value.as_object().is_some_and(|o| o.is_empty()) {
        return true;
    }
    let Some(programs) = value["cyber"].as_array() else {
        return false;
    };
    only(value, &["cyber", "daybreak_availability"])
        && value.get("daybreak_availability").is_none_or(|v| {
            matches!(
                v.as_str(),
                Some("default" | "available" | "enrollment_required" | "unavailable_for_model")
            )
        })
        && programs.iter().all(|v| {
            matches!(
                v.as_str(),
                Some("standard" | "daybreak_blue" | "daybreak_red")
            )
        })
        && (programs.is_empty() || programs.iter().any(|v| v == "standard"))
}

// Validate client options only. They do not configure tools, request
// parameters, access programs, or capabilities on the imported provider.
fn catalog_field(key: &str, value: &Value) -> bool {
    match key {
        "minimal_client_version" => value
            .as_str()
            .and_then(release)
            .zip(release(DEFAULT_CLIENT_VERSION))
            .is_some_and(|(min, client)| min <= client),
        "available_access_programs" => standard_access(value),
        "supported_in_api" => value == true,
        "additional_speed_tiers" => value
            .as_array()
            .is_some_and(|tiers| tiers.iter().all(Value::is_string)),
        "comp_hash" => value.is_string(),
        "include_apps_usage_instructions"
        | "include_plugin_usage_instructions"
        | "include_skills_usage_instructions"
        | "support_verbosity"
        | "supports_experimental_context"
        | "supports_reasoning_effort_updates"
        | "use_responses_lite"
        | "node_repl_auto_review_required"
        | "node_repl_disabled" => value.is_boolean(),
        "tool_mode" => matches!(
            value.as_str(),
            Some("direct" | "code_mode" | "code_mode_only")
        ),
        "multi_agent_version" => matches!(value.as_str(), Some("disabled" | "v1" | "v2" | "v3")),
        "multi_agent_reasoning_effort" => matches!(
            value.as_str(),
            Some(
                "none"
                    | "minimal"
                    | "low"
                    | "medium"
                    | "high"
                    | "xhigh"
                    | "max"
                    | "ultra"
                    | "persistent"
            )
        ),
        "slug"
        | "visibility"
        | "display_name"
        | "description"
        | "base_instructions"
        | "model_messages"
        | "shell_type"
        | "upgrade"
        | "availability_nux"
        | "supports_reasoning_summaries"
        | "default_reasoning_summary"
        | "supports_verbosity"
        | "default_verbosity"
        | "apply_patch_tool_type"
        | "web_search_tool_type"
        | "truncation_policy"
        | "supports_parallel_tool_calls"
        | "supports_image_detail_original"
        | "auto_compact_token_limit"
        | "effective_context_window_percent"
        | "experimental_supported_tools"
        | "supports_search_tool"
        | "supports_websockets"
        | "prefer_websockets"
        | "priority"
        | "context_window"
        | "max_context_window"
        | "max_output_tokens"
        | "input_modalities"
        | "supported_reasoning_levels"
        | "default_reasoning_level"
        | "service_tiers" => true,
        _ => false,
    }
}

fn select(p: &mut Provider, models: &[String], body: &[u8]) -> Option<()> {
    let catalog = unique(body)?;
    let listed = Catalog::listed(body).ok()?;
    if !only(&catalog, &["models"]) || models.is_empty() {
        return None;
    }
    for model in models {
        if !listed.models.contains(model) || p.models.contains(model) {
            return None;
        }
        let row = catalog["models"]
            .as_array()?
            .iter()
            .find(|row| row["slug"] == model.as_str())?;
        if !row
            .as_object()?
            .iter()
            .all(|(key, value)| catalog_field(key, value))
            || row
                .get("input_modalities")
                .is_some_and(|v| !v.as_array().is_some_and(|a| a.contains(&json!("text"))))
        {
            return None;
        }
        p.models.push(model.clone());
        if let Some(caps) = crate::model_caps::ModelCaps::from_row(row) {
            p.model_caps.insert(model.clone(), caps);
        }
    }
    Some(())
}

fn snapshot(path: &Path) -> Option<(Registry, Object, [u8; 32])> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Ok(m) if m.is_file() => (),
        _ => return None,
    }
    let raw = read_registry_text(path)
        .ok()?
        .unwrap_or_else(|| "{}".into());
    unique(raw.as_bytes())?;
    Some((
        parse_registry(path, &raw).ok()?,
        serde_json::from_str(&raw).ok()?,
        hash_bytes(raw.as_bytes()),
    ))
}

fn vacant(reg: &Registry) -> bool {
    !reg.providers.contains_key(NAME)
        && !reg.imported_scopes.contains_key(NAME)
        && !reg
            .provider_aliases
            .keys()
            .any(|key| key.split('/').next() == Some(NAME))
        && !reg.provider_aliases.values().any(|v| v == NAME)
        && !reg.providers.values().any(|p| {
            p.name == NAME
                || p.oauth
                    .as_ref()
                    .is_some_and(|o| o.provider == OAuthProviderKind::Codex)
        })
}

// Preserve raw values outside the two inserted rows, including extensions.
fn patch(doc: &mut Object, field: &str, value: Option<&impl Serialize>) -> Option<()> {
    let mut map: Object = match doc.get(field) {
        Some(raw) => serde_json::from_str(raw.get()).ok()?,
        None => Object::new(),
    };
    if let Some(value) = value {
        if map
            .insert(NAME.into(), serde_json::value::to_raw_value(value).ok()?)
            .is_some()
        {
            return None;
        }
    } else {
        map.remove(NAME)?;
    }
    doc.insert(field.into(), serde_json::value::to_raw_value(&map).ok()?);
    Some(())
}

fn digest(value: impl Serialize) -> String {
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&value).expect("serializable import state"))
    )
}

fn run(
    args: &ImportMagpieArgs,
    path: &Path,
    fetch: impl FnOnce(&Provider, &str) -> StdResult<Vec<u8>, String>,
) -> StdResult<Value, String> {
    let dir = path.parent().ok_or(CONFLICT)?;
    if let Some(receipt) = &args.undo {
        let _guard = lock_registry_dir(dir, path).map_err(|_| CONFLICT)?;
        let (reg, mut doc, state) = snapshot(path).ok_or(CONFLICT)?;
        let p = provider(&reg, NAME)?;
        let scope = reg.imported_scopes.get(NAME).ok_or(INVALID_UNDO)?;
        if scope.checked_token.is_none()
            || !scope.matches(p)
            || digest(("undo-first", state)) != *receipt
        {
            return Err(INVALID_UNDO.into());
        }
        patch(&mut doc, "providers", None::<&Provider>).ok_or(INVALID_UNDO)?;
        patch(&mut doc, "imported_scopes", None::<&ImportScope>).ok_or(INVALID_UNDO)?;
        write_document(path, &doc).map_err(|_| CONFLICT)?;
        return Ok(json!({"status":"undone"}));
    }
    let login = args.logins.as_deref().ok_or(SOURCE)?;
    let (mut p, original) = source(login).ok_or(SOURCE)?;
    let (reg, _, before) = snapshot(path).ok_or(CONFLICT)?;
    if !vacant(&reg) {
        return Err(CONFLICT.into());
    }
    let body = fetch(&p, DEFAULT_CLIENT_VERSION)?;
    select(&mut p, &args.codex_models, &body).ok_or(BAD_CATALOG)?;
    let revision = digest(("first", original, before, hash_bytes(&body), &p.models));
    let _guard = if let Some(expected) = &args.apply {
        if *expected != revision {
            return Err(STALE.into());
        }
        Some(lock_registry_dir(dir, path).map_err(|_| CONFLICT)?)
    } else {
        None
    };
    let (_, mut doc, current) = snapshot(path).ok_or(CONFLICT)?;
    if current != before || source(login).ok_or(SOURCE)?.1 != original {
        return Err(STALE.into());
    }
    if args.apply.is_none() {
        return Ok(
            json!({"status":"preview","models":p.models,"model_caps":p.model_caps,"revision":revision}),
        );
    }
    let mut scope = ImportScope::new(&p);
    scope.checked_token = Some(hash_bytes(
        p.oauth
            .as_ref()
            .and_then(|o| o.effective_access_token())
            .ok_or(SOURCE)?
            .as_bytes(),
    ));
    patch(&mut doc, "providers", Some(&p)).ok_or(CONFLICT)?;
    patch(&mut doc, "imported_scopes", Some(&scope)).ok_or(CONFLICT)?;
    let mut bytes = serde_json::to_vec_pretty(&doc).map_err(|_| CONFLICT)?;
    bytes.push(b'\n');
    let receipt = digest(("undo-first", hash_bytes(&bytes)));
    write_document(path, &doc).map_err(|_| CONFLICT)?;
    Ok(json!({"status":"applied","models":p.models,"receipt":receipt}))
}

pub(crate) fn import_codex(args: ImportMagpieArgs) -> StdResult<(), String> {
    let result = run(&args, &registry_path().ok_or(CONFLICT)?, official_bytes)?;
    println!("{result}");
    Ok(())
}

#[cfg(test)]
mod tests;
