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

// Go settings.Visible and PickedModels can restrict even when a named
// agent's list is empty. Only accept maps with no agents at all.
fn harmless_settings(doc: &Value) -> bool {
    doc.as_object().is_some_and(|settings| {
        settings.iter().all(|(key, v)| match key.as_str() {
            "theme" | "accent" | "lang" | "language" => v.is_string(),
            "colorblind" => v.is_boolean(),
            "visible" | "hiddenModels" | "pickedModels" => {
                v.as_object().is_some_and(|m| m.is_empty())
            }
            "disabledModels" | "ownModelsHidden" | "picksJoin" => {
                v.as_array().is_some_and(|a| a.is_empty())
            }
            _ => false,
        })
    })
}

fn official_provenance(v: &Value) -> bool {
    only(v, &["issuer", "client_id"])
        && v["issuer"] == "https://auth.openai.com"
        && v["client_id"] == CODEX_DEFAULT_CLIENT_ID
}

// Mirror Go codexUser, without treating a label as an account or plan claim.
fn matches_user(user: &Value, email: &str, plan: Option<&str>) -> bool {
    if user == email {
        return true;
    }
    let label = match plan {
        Some("team") => "Team",
        Some("business") => "Business",
        Some("enterprise") => "Enterprise",
        Some("edu") => "Edu",
        _ => return false,
    };
    user.as_str() == Some(format!("{email} · {label}").as_str())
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
        let safe = match name {
            "settings.json" => harmless_settings(&doc),
            "providers.json" => {
                doc == json!({}) || doc == json!([]) || doc == json!({"providers":[]})
            }
            _ => false,
        };
        if !safe {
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
            "authPlan",
            "seen",
            "order",
            "renewed",
            "accessSku",
            "accessOnly",
        ],
    ) || entry["agent"] != "codex"
        || entry["on"] != true
        || entry.get("authPlan").is_some_and(|v| !v.is_string())
    {
        return None;
    }
    let auth = &entry["auth"];
    let tokens = &auth["tokens"];
    if !only(
        auth,
        &[
            "auth_mode",
            "OPENAI_API_KEY",
            "tokens",
            "last_refresh",
            "oauth_provenance",
        ],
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
                "expires_at",
                "oauth_provenance",
                "login_owner_id",
            ],
        )
        // Codex records the login instance separately from account identity.
        // Bind it through the source digest, but never store or use it as a grant.
        || tokens.get("login_owner_id").is_some_and(|id| {
            !id.is_null() && !id.as_str().is_some_and(|s| !s.trim().is_empty())
        })
        || tokens
            .get("client_id")
            .is_some_and(|v| v != CODEX_DEFAULT_CLIENT_ID)
    {
        return None;
    }
    for doc in [auth, tokens] {
        if doc
            .get("oauth_provenance")
            .is_some_and(|v| !official_provenance(v))
        {
            return None;
        }
    }
    let access = tokens["access_token"].as_str()?;
    let payload = claims(access)?;
    let plan = payload[AUTH]
        .get("chatgpt_plan_type")
        .and_then(Value::as_str);
    let mut expiry = payload["exp"].as_u64()?;
    if expiry > 100_000_000_000 {
        return None; // JWT exp is in seconds, never milliseconds.
    }
    if let Some(value) = tokens.get("expires_at") {
        // Same epoch seconds/milliseconds convention as the OAuth parser.
        let raw = value.as_u64()?;
        expiry = expiry.min(if raw > 100_000_000_000 {
            raw / 1000
        } else {
            raw
        });
    }
    let workspace = tokens["account_id"].as_str()?;
    let member = payload[AUTH]["chatgpt_user_id"].as_str()?;
    let email = payload["https://api.openai.com/profile"]["email"].as_str()?;
    if [workspace, member, email]
        .iter()
        .any(|v| v.is_empty() || v.trim() != *v)
        || access.trim() != access
        || expiry <= now_unix_s()
        || payload["client_id"] != CODEX_DEFAULT_CLIENT_ID
        || payload
            .get("iss")
            .is_some_and(|v| v != "https://auth.openai.com")
        || payload
            .get("nbf")
            .is_some_and(|v| v.as_u64().is_none_or(|t| t > now_unix_s()))
        || payload.get("email").is_some_and(|v| v != email)
        || payload[AUTH]["chatgpt_account_id"] != workspace
        || payload[AUTH]
            .get("chatgpt_account_is_fedramp")
            .is_some_and(|v| v != false)
        || payload[AUTH].get("user_id").is_some_and(|id| id != member)
    {
        return None;
    }
    let mut display_plan = plan.map(str::to_owned);
    if let Some(id) = tokens.get("id_token") {
        let id = claims(id.as_str()?)?;
        if id[AUTH]["chatgpt_account_id"] != workspace
            || id[AUTH]["chatgpt_user_id"] != member
            || id["email"] != email
            || id[AUTH]
                .get("chatgpt_account_is_fedramp")
                .is_some_and(|v| v != false)
            || id["https://api.openai.com/profile"]
                .get("email")
                .is_some_and(|v| v != email)
            || id[AUTH].get("user_id").is_some_and(|v| v != member)
            || id.get("aud").is_some_and(|v| v != CODEX_DEFAULT_CLIENT_ID)
            || id
                .get("iss")
                .is_some_and(|v| v != "https://auth.openai.com")
        {
            return None;
        }
        if let Some(value) = id[AUTH].get("chatgpt_plan_type") {
            let id_plan = value.as_str()?;
            if plan.is_some_and(|p| p != id_plan) {
                return None;
            }
            display_plan = Some(id_plan.to_owned());
        }
    }
    if !matches_user(&entry["user"], email, display_plan.as_deref()) {
        return None;
    }
    // The official GET authenticates the token. Never retain an unverified
    // refresh credential, ID token, or the parser's default model list.
    let mut config = oauth::parse_codex_auth_value(auth).ok()?;
    config.expires_at_unix_s = Some(expiry);
    // Discard the parser's ID-token fallback and normalized labels. A
    // plan-gated row needs the exact plan of the authenticated access token.
    config.plan = plan.filter(|p| KNOWN_PLANS.contains(p)).map(str::to_owned);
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

// Raw plan IDs in Codex 0.172.0 KnownPlan and its bundled catalog.
// An unknown restriction, empty list or missing access claim fails closed.
const KNOWN_PLANS: &[&str] = &[
    "business",
    "edu",
    "edu_plus",
    "edu_pro",
    "education",
    "ent26",
    "enterprise",
    "enterprise_cbp_automation",
    "enterprise_cbp_trial",
    "enterprise_cbp_usage_based",
    "finserv",
    "free",
    "free_workspace",
    "go",
    "hc",
    "hc_consumption",
    "k12",
    "law",
    "plus",
    "pro",
    "prolite",
    "promax",
    "quorum",
    "rosalind_academic",
    "sci",
    "sci_plus",
    "self_serve_business_prolite",
    "self_serve_business_usage_based",
    "team",
];

fn permits_plan(value: &Value, plan: Option<&str>) -> bool {
    value.as_array().is_some_and(|plans| {
        plan.is_some_and(|p| plans.iter().any(|v| v == p))
            && plans
                .iter()
                .all(|v| v.as_str().is_some_and(|s| KNOWN_PLANS.contains(&s)))
    })
}

// Check eligibility and validate discovery metadata. Do not configure
// tools, review policies, request parameters or access programs from it.
fn catalog_field(key: &str, value: &Value, plan: Option<&str>) -> bool {
    match key {
        "allow_only_chatgpt_workspace_executor"
        | "allow_only_codex_cloud_agent_orchestrator"
        | "requires_sandboxed_review" => value == false,
        // No Guardian policy, review delegation or specialized execution.
        "guardian" | "auto_review_model_override" | "model_specialty" => value.is_null(),
        "available_in_plans" => permits_plan(value, plan),
        "default_service_tier" => value.is_null() || value == "priority" || value == "default",
        "supports_reasoning_summary_parameter" => value.is_boolean(),
        "tool_mode"
        | "multi_agent_version"
        | "multi_agent_reasoning_effort"
        | "comp_hash"
        | "available_access_programs"
            if value.is_null() =>
        {
            true
        }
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
    let plan = p.oauth.as_ref()?.plan.as_deref();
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
            .all(|(key, value)| catalog_field(key, value, plan))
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

fn snapshot(path: &Path) -> Option<(Registry, String, [u8; 32])> {
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Ok(m) if m.is_file() => (),
        _ => return None,
    }
    let raw = read_registry_text(path)
        .ok()?
        .unwrap_or_else(|| "{}".into());
    unique(raw.as_bytes())?;
    let hash = hash_bytes(raw.as_bytes());
    Some((parse_registry(path, &raw).ok()?, raw, hash))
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

// Insert the new member immediately after the opening brace. No unrelated
// key, whitespace, or value is reserialized. The receipt records only which
// maps were created and a digest, never a copy of the old registry.
fn insert_row(raw: &mut String, field: &str, value: &impl Serialize) -> Option<bool> {
    let root = crate::inspect_json_object(raw.as_bytes()).ok()?;
    let existing = root.entries.iter().find(|(key, _)| key == field);
    let row = format!(r#""{NAME}":{}"#, serde_json::to_string(value).ok()?);
    let (start, mut entry) = match existing {
        Some((_, range)) => (range.start, row),
        None => (raw.find('{')?, format!(r#""{field}":{{{row}}}"#)),
    };
    let rest = raw.get(start..)?.strip_prefix('{')?;
    if !rest.trim_start().starts_with('}') {
        entry.push(',');
    }
    raw.insert_str(start + 1, &entry);
    Some(existing.is_none())
}

fn undo_row(raw: &mut String, field: &str, created: bool) -> Option<()> {
    let (start, key) = if created {
        (raw.find('{')?, field)
    } else {
        let root = crate::inspect_json_object(raw.as_bytes()).ok()?;
        let (_, range) = root.entries.iter().find(|(key, _)| key == field)?;
        (range.start, NAME)
    };
    let rest = raw
        .get(start..)?
        .strip_prefix('{')?
        .strip_prefix(&format!(r#""{key}":"#))?;
    let mut de =
        serde_json::Deserializer::from_str(rest).into_iter::<&serde_json::value::RawValue>();
    let value = de.next()?.ok()?;
    if created {
        let map = crate::inspect_json_object(value.get().as_bytes()).ok()?;
        if map.entries.len() != 1 || map.entries[0].0 != NAME {
            return None;
        }
    }
    let end = raw.len() - rest.len() + de.byte_offset();
    let comma = usize::from(raw.as_bytes().get(end) == Some(&b','));
    raw.replace_range(start + 1..end + comma, "");
    Some(())
}

fn undo_receipt(created: u8, before: [u8; 32], after: [u8; 32]) -> String {
    format!(
        "{created}-{}",
        digest(("undo-first", created, before, after))
    )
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
        if scope.checked_token.is_none() || !scope.matches(p) {
            return Err(INVALID_UNDO.into());
        }
        let created = receipt
            .split_once('-')
            .and_then(|(s, _)| s.parse::<u8>().ok())
            .filter(|v| *v <= 3)
            .ok_or(INVALID_UNDO)?;
        // Reverse insertion order, including when both maps were absent.
        undo_row(&mut doc, "imported_scopes", created & 2 != 0).ok_or(INVALID_UNDO)?;
        undo_row(&mut doc, "providers", created & 1 != 0).ok_or(INVALID_UNDO)?;
        if undo_receipt(created, hash_bytes(doc.as_bytes()), state) != *receipt {
            return Err(INVALID_UNDO.into());
        }
        write_registry_bytes(path, doc.as_bytes()).map_err(|_| CONFLICT)?;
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
    let created_provider = insert_row(&mut doc, "providers", &p).ok_or(CONFLICT)?;
    let created_scope = insert_row(&mut doc, "imported_scopes", &scope).ok_or(CONFLICT)?;
    let created = u8::from(created_provider) | (u8::from(created_scope) << 1);
    let receipt = undo_receipt(created, before, hash_bytes(doc.as_bytes()));
    write_registry_bytes(path, doc.as_bytes()).map_err(|_| CONFLICT)?;
    Ok(json!({"status":"applied","models":p.models,"receipt":receipt}))
}

pub(crate) fn import_codex(args: ImportMagpieArgs) -> StdResult<(), String> {
    let result = run(&args, &registry_path().ok_or(CONFLICT)?, official_bytes)?;
    println!("{result}");
    Ok(())
}

#[cfg(test)]
mod tests;
