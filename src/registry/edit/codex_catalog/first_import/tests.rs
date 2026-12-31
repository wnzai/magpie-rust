use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use clap::Parser;

#[derive(Parser)]
struct Cli {
    #[command(flatten)]
    args: ImportMagpieArgs,
}

fn login() -> Value {
    let payload = json!({
        "client_id":CODEX_DEFAULT_CLIENT_ID, "exp":now_unix_s()+3600,
        AUTH:{"chatgpt_account_id":"private-space","chatgpt_user_id":"private-member"},
        "https://api.openai.com/profile":{"email":"private@example.invalid"}
    });
    let token = format!("mock.{}.mock", URL_SAFE_NO_PAD.encode(payload.to_string()));
    json!([{"agent":"codex","user":"private@example.invalid","on":true,
        "auth":{"auth_mode":"chatgpt","tokens":{"access_token":token,"account_id":"private-space","refresh_token":"private-refresh"}}}])
}

fn fixture() -> (tempfile::TempDir, PathBuf, ImportMagpieArgs) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("magpie.json");
    let source = dir.path().join("logins.json");
    fs::write(&source, login().to_string()).unwrap();
    let args = Cli::parse_from([
        "test",
        "--logins",
        source.to_str().unwrap(),
        "--codex-models",
        "chosen",
        "--reject-partial",
        "--json",
    ])
    .args;
    (dir, path, args)
}

fn catalog() -> Value {
    json!({"models":[{"slug":"chosen","visibility":"list","base_instructions":"private-instructions","context_window":12345,
        "input_modalities":["text","image"],"supported_reasoning_levels":[{"effort":"high"}]},
        {"slug":"other","visibility":"list"},{"slug":"hidden","visibility":"hide"}]})
}

fn fetch(p: &Provider, version: &str) -> StdResult<Vec<u8>, String> {
    assert_eq!(version, DEFAULT_CLIENT_VERSION);
    assert!(p.models.is_empty());
    assert!(p.oauth.as_ref().unwrap().refresh_token.is_none());
    Ok(catalog().to_string().into_bytes())
}

#[test]
fn preview_apply_scope_and_guarded_offline_undo() {
    let (_dir, path, mut args) = fixture();
    let login = args.logins.clone().unwrap();
    let original = fs::read(&login).unwrap();
    let preview = run(&args, &path, fetch).unwrap();
    assert!(!path.exists());
    assert!(!path.with_file_name("magpie.lock").exists());
    assert_eq!(preview["models"], json!(["chosen"]));
    assert_eq!(
        preview["model_caps"],
        json!({"chosen":{"context":12345,"inputs":["text","image"],"levels":["high"]}})
    );
    args.apply = Some(preview["revision"].as_str().unwrap().into());
    let applied = run(&args, &path, fetch).unwrap();
    assert_eq!(fs::read(&login).unwrap(), original);
    let saved = fs::read_to_string(&path).unwrap();
    assert!(!saved.contains("private-refresh"));
    assert!(!saved.contains("private-instructions"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
    for report in [preview, applied.clone()] {
        assert!(!report.to_string().contains("private"));
        assert!(!report.to_string().contains("mock."));
    }
    let mut reg = snapshot(&path).unwrap().0;
    assert!(reg.permits_imported(NAME, "chosen"));
    assert!(!reg.permits_imported(NAME, "other"));
    reg.providers
        .get_mut(NAME)
        .unwrap()
        .oauth
        .as_mut()
        .unwrap()
        .access_token = Some("other-member".into());
    assert!(!reg.permits_imported(NAME, "chosen"));
    assert!(run(&args, &path, |_, _| panic!()).is_err());
    args.undo = Some(applied["receipt"].as_str().unwrap().into());
    fs::write(&path, format!("{saved} ")).unwrap();
    assert!(run(&args, &path, |_, _| panic!()).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), format!("{saved} "));
    fs::write(&path, saved).unwrap();
    fs::remove_file(login).unwrap();
    assert_eq!(
        run(&args, &path, |_, _| panic!()).unwrap()["status"],
        "undone"
    );
    let reg = snapshot(&path).unwrap().0;
    assert!(reg.providers.is_empty() && reg.imported_scopes.is_empty());
    assert!(run(&args, &path, |_, _| panic!()).is_err());
}

#[test]
fn ambiguous_sources_and_conflicts_never_contact_catalog() {
    let (_dir, path, args) = fixture();
    let file = args.logins.as_ref().unwrap();
    let mut invalid = vec![json!([]), json!([login()[0], login()[0]])];
    for key in [
        "off",
        "paused",
        "hidden",
        "disabled",
        "lapsed",
        "offUntil",
        "models",
        "accountModels",
        "futureRestriction",
        "providerID",
    ] {
        let mut row = login();
        row[0][key] = json!(true);
        invalid.push(row);
    }
    for (pointer, value) in [
        ("/0/on", json!(false)),
        ("/0/user", json!("unrelated")),
        ("/0/agent", json!("claude")),
        ("/0/auth/tokens/account_id", json!("wrong")),
        ("/0/auth/tokens/access_token", json!("expired")),
    ] {
        let mut row = login();
        *row.pointer_mut(pointer).unwrap() = value;
        invalid.push(row);
    }
    let mut custom = login();
    custom[0]["auth"]["tokens"]["token_url"] = json!("https://private.invalid");
    invalid.push(custom);
    for value in invalid {
        fs::write(file, value.to_string()).unwrap();
        assert_eq!(run(&args, &path, |_, _| panic!()).unwrap_err(), SOURCE);
    }
    fs::write(
        file,
        login()
            .to_string()
            .replace("\"on\":true", "\"on\":false,\"on\":true"),
    )
    .unwrap();
    assert_eq!(run(&args, &path, |_, _| panic!()).unwrap_err(), SOURCE);
    fs::write(file, login().to_string()).unwrap();
    for sibling in ["providers.json", "settings.json"] {
        let p = file.with_file_name(sibling);
        fs::write(&p, r#"{"disabledModels":["chosen"]}"#).unwrap();
        assert_eq!(run(&args, &path, |_, _| panic!()).unwrap_err(), SOURCE);
        fs::remove_file(p).unwrap();
    }
    assert!(!path.exists());
    for aliases in [
        json!({NAME:"previous"}),
        json!({"old":NAME}),
        json!({"codex-oauth/chosen":"group/team"}),
    ] {
        let raw = json!({"provider_aliases":aliases}).to_string();
        fs::write(&path, &raw).unwrap();
        assert_eq!(run(&args, &path, |_, _| panic!()).unwrap_err(), CONFLICT);
        assert_eq!(fs::read_to_string(&path).unwrap(), raw);
    }
}

#[test]
fn selection_and_snapshots_fail_closed() {
    let (_dir, path, mut args) = fixture();
    for model in [
        "other,chosen",
        "hidden",
        "missing",
        "gpt-5.3-codex",
        "chosen",
    ] {
        args.codex_models = vec!["chosen".into(), model.into()];
        assert!(run(&args, &path, fetch).is_err());
    }
    args.codex_models = vec!["chosen".into()];
    args.apply = Some(
        run(&args, &path, fetch).unwrap()["revision"]
            .as_str()
            .unwrap()
            .into(),
    );
    for key in [
        "disabled",
        "futureRestriction",
        "available_access_programs",
        "context_window",
    ] {
        let mut data = catalog();
        data["models"][0][key] = json!(true);
        assert!(run(&args, &path, |_, _| Ok(data.to_string().into_bytes())).is_err());
    }
    assert!(run(&args, &path, |_, _| Err("unavailable".into())).is_err());
    let mut changed = catalog();
    changed["models"][1]["slug"] = json!("replacement");
    assert_eq!(
        run(&args, &path, |_, _| Ok(changed.to_string().into_bytes())).unwrap_err(),
        STALE
    );
    assert!(!path.exists());
    assert_eq!(
        run(&args, &path, |p, v| {
            fs::write(&path, r#"{"extension":1}"#).unwrap();
            fetch(p, v)
        })
        .unwrap_err(),
        STALE
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), r#"{"extension":1}"#);
    args.apply = None;
    assert_eq!(
        run(&args, &path, |p, v| {
            fs::write(args.logins.as_ref().unwrap(), "[]").unwrap();
            fetch(p, v)
        })
        .unwrap_err(),
        SOURCE
    );
}

#[test]
fn online_mode_is_explicit_and_cannot_bypass_constraints() {
    assert!(
        Cli::parse_from(["test", "--dry-run"])
            .args
            .codex_models
            .is_empty()
    );
    for flag in [
        "--overwrite",
        "--no-logins",
        "--no-visibility",
        "--from=x",
        "--undo=x",
        "--url=x",
    ] {
        assert!(
            Cli::try_parse_from(["test", "--logins=x", "--codex-models=chosen", flag]).is_err()
        );
    }
    assert!(Cli::try_parse_from(["test", "--apply=x"]).is_err());
    assert!(
        Cli::try_parse_from([
            "test",
            "--logins=x",
            "--codex-models=chosen",
            "--apply=x",
            "--dry-run"
        ])
        .is_err()
    );
}

#[test]
fn expired_or_conflicting_claims_are_local_failures() {
    let (_dir, path, args) = fixture();
    let file = args.logins.as_ref().unwrap();
    let original = login();
    let claims = claims(
        original[0]["auth"]["tokens"]["access_token"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    for (key, value) in [
        ("exp", json!(now_unix_s() - 1)),
        ("nbf", json!(now_unix_s() + 3600)),
        ("client_id", json!("unrelated")),
        ("iss", json!("https://invalid.invalid")),
        ("email", json!("unrelated")),
        (AUTH, json!({"chatgpt_account_id":"private-space"})),
    ] {
        let mut changed = claims.clone();
        changed[key] = value;
        let mut row = original.clone();
        row[0]["auth"]["tokens"]["access_token"] = json!(format!(
            "mock.{}.mock",
            URL_SAFE_NO_PAD.encode(changed.to_string())
        ));
        fs::write(file, row.to_string()).unwrap();
        assert_eq!(run(&args, &path, |_, _| panic!()).unwrap_err(), SOURCE);
    }
    let mut row = original;
    let mut id = claims;
    id["email"] = json!("private@example.invalid");
    id[AUTH]["chatgpt_user_id"] = json!("other-member");
    row[0]["auth"]["tokens"]["id_token"] = json!(format!(
        "mock.{}.mock",
        URL_SAFE_NO_PAD.encode(id.to_string())
    ));
    fs::write(file, row.to_string()).unwrap();
    assert_eq!(run(&args, &path, |_, _| panic!()).unwrap_err(), SOURCE);
    assert!(!path.exists());
}

#[test]
fn preserves_unrelated_data_and_rejects_existing_codex_under_another_name() {
    let (_dir, path, mut args) = fixture();
    let original = json!({"extension":{"private":true},"providers":{"other":{
        "name":"other","protocol":"openai","base_url":"https://example.invalid",
        "api_key":"private-key","models":["unrelated"],"future":123
    }},"imported_scopes":{}});
    fs::write(&path, original.to_string()).unwrap();
    args.apply = Some(
        run(&args, &path, fetch).unwrap()["revision"]
            .as_str()
            .unwrap()
            .into(),
    );
    let applied = run(&args, &path, fetch).unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    args.undo = Some(applied["receipt"].as_str().unwrap().into());
    run(&args, &path, |_, _| panic!()).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap(),
        original
    );
    let mut existing = saved["providers"][NAME].clone();
    existing["name"] = json!("separate");
    fs::write(
        &path,
        json!({"providers":{"separate":existing}}).to_string(),
    )
    .unwrap();
    args.undo = None;
    assert_eq!(run(&args, &path, |_, _| panic!()).unwrap_err(), CONFLICT);
}

fn discovery_catalog() -> Value {
    let mut data = catalog();
    let row = data["models"][0].as_object_mut().unwrap();
    row.extend(json!({
        "minimal_client_version":"0.177.0",
        "additional_speed_tiers":["fast"], "comp_hash":"opaque",
        "include_apps_usage_instructions":true, "include_plugin_usage_instructions":false,
        "include_skills_usage_instructions":true, "support_verbosity":true,
        "supports_experimental_context":true, "supports_reasoning_effort_updates":true,
        "use_responses_lite":true, "node_repl_auto_review_required":true, "node_repl_disabled":false,
        "multi_agent_version":"v2", "multi_agent_reasoning_effort":"xhigh", "tool_mode":"code_mode_only",
        "available_access_programs":{"cyber":["standard","daybreak_blue"],"daybreak_availability":"available"}
    }).as_object().unwrap().clone());
    data
}

#[test]
fn discovery_metadata_is_validated_but_never_imported() {
    let (_dir, path, mut args) = fixture();
    let plain = run(&args, &path, fetch).unwrap();
    let discovered = |_: &Provider, _: &str| Ok(discovery_catalog().to_string().into_bytes());
    let preview = run(&args, &path, discovered).unwrap();
    assert_eq!(preview["model_caps"], plain["model_caps"]);
    assert_eq!(preview["models"], plain["models"]);
    args.apply = Some(preview["revision"].as_str().unwrap().into());
    assert_eq!(run(&args, &path, fetch).unwrap_err(), STALE);
    run(&args, &path, discovered).unwrap();
    let saved = fs::read_to_string(&path).unwrap();
    for key in discovery_catalog()["models"][0].as_object().unwrap().keys() {
        if catalog()["models"][0].get(key).is_none() {
            assert!(!saved.contains(key), "{key}");
        }
    }
    let reg = snapshot(&path).unwrap().0;
    assert!(reg.permits_imported(NAME, "chosen"));
    assert!(!reg.permits_imported(NAME, "other"));
}

#[test]
fn discovery_requires_compatible_versions_and_standard_access() {
    let (_dir, path, args) = fixture();
    let check = |key: &str, value: Value, allowed: bool| {
        let mut data = discovery_catalog();
        data["models"][0][key] = value.clone();
        let result = run(&args, &path, |_, _| Ok(data.to_string().into_bytes()));
        if allowed {
            assert!(result.is_ok(), "{key} {value}");
        } else {
            assert_eq!(result.unwrap_err(), BAD_CATALOG, "{key} {value}");
        }
    };
    for version in ["0.9.99", "0.176.999", "0.177.0"] {
        check("minimal_client_version", json!(version), true);
    }
    for version in [
        "0.177.1",
        "0.1000.0",
        "1.0.0",
        "0.177",
        "0.177.0.1",
        "0.1.0-beta",
        "0.1.+2",
        "0.01.0",
        "0.4294967296.0",
    ] {
        check("minimal_client_version", json!(version), false);
    }
    for programs in [
        json!({}),
        json!({"cyber":[],"daybreak_availability":"unavailable_for_model"}),
        json!({"cyber":["standard"],"daybreak_availability":"enrollment_required"}),
        json!({"cyber":["standard","daybreak_red"]}),
    ] {
        check("available_access_programs", programs, true);
    }
    for programs in [
        json!({"cyber":["daybreak_red"]}),
        json!({"cyber":["standard","future"]}),
        json!({"cyber":[1]}),
        json!({"cyber":"standard"}),
        json!({"cyber":[],"required":true}),
        json!({"cyber":[],"daybreak_availability":"unknown"}),
        json!({"daybreak_availability":"default"}),
    ] {
        check("available_access_programs", programs, false);
    }
    for key in discovery_catalog()["models"][0].as_object().unwrap().keys() {
        if catalog()["models"][0].get(key).is_none() {
            check(key, json!(42), false);
        }
    }
    for (key, value) in [
        ("additional_speed_tiers", json!([{}])),
        ("tool_mode", json!("future")),
        ("multi_agent_version", json!("future")),
        ("multi_agent_reasoning_effort", json!("future")),
        ("visibility", json!("hide")),
        ("supported_in_api", json!(false)),
        ("input_modalities", json!(["image"])),
        ("available_in_plans", json!(["team"])),
        ("account_id", json!("other")),
        ("required_program", json!("future")),
        ("allow_only_chatgpt_workspace_executor", json!(true)),
    ] {
        check(key, value, false);
    }
    assert!(!path.exists());
}

#[test]
fn discovery_checks_every_selected_row_before_writing() {
    let (_dir, path, mut args) = fixture();
    let mut data = discovery_catalog();
    let rows = data["models"].as_array_mut().unwrap();
    rows.truncate(1);
    for index in 1..9 {
        let mut row = rows[0].clone();
        let slug = format!("model-{index}");
        row["slug"] = json!(slug);
        args.codex_models.push(slug);
        rows.push(row);
    }
    let preview = run(&args, &path, |_, _| Ok(data.to_string().into_bytes())).unwrap();
    assert_eq!(preview["models"], json!(args.codex_models));
    args.apply = Some(preview["revision"].as_str().unwrap().into());
    data["models"][8]["minimal_client_version"] = json!("0.178.0");
    assert_eq!(
        run(&args, &path, |_, _| Ok(data.to_string().into_bytes())).unwrap_err(),
        BAD_CATALOG
    );
    assert!(!path.exists());
}

fn jwt(payload: &Value) -> Value {
    json!(format!(
        "mock.{}.mock",
        URL_SAFE_NO_PAD.encode(payload.to_string())
    ))
}

fn workspace_login(plan: &str, label: &str) -> Value {
    let mut data = login();
    data[0]["user"] = json!(format!("private@example.invalid · {label}"));
    data[0]["authPlan"] = json!("old-plan");
    let tokens = &mut data[0]["auth"]["tokens"];
    let mut payload = claims(tokens["access_token"].as_str().unwrap()).unwrap();
    payload[AUTH]["chatgpt_plan_type"] = json!(plan);
    tokens["access_token"] = jwt(&payload);
    payload["email"] = json!("private@example.invalid");
    tokens["id_token"] = jwt(&payload);
    tokens["oauth_provenance"] =
        json!({"client_id":CODEX_DEFAULT_CLIENT_ID,"issuer":"https://auth.openai.com"});
    data
}

fn workspace_catalog() -> Value {
    let mut data = discovery_catalog();
    data["models"][0].as_object_mut().unwrap().extend(
        json!({
            "available_in_plans":["business","team","edu","enterprise"],
            "allow_only_chatgpt_workspace_executor":false,
            "allow_only_codex_cloud_agent_orchestrator":false,
            "requires_sandboxed_review":false,
            "guardian":null,"auto_review_model_override":null,"model_specialty":null,
            "default_service_tier":"priority","supports_reasoning_summary_parameter":true,
            "multi_agent_reasoning_effort":null,"multi_agent_version":null,"tool_mode":null,
            "available_access_programs":null,"comp_hash":null
        })
        .as_object()
        .unwrap()
        .clone(),
    );
    data
}

#[test]
fn go_workspace_labels_and_empty_settings_preserve_scoped_import() {
    let (_dir, path, mut args) = fixture();
    let file = args.logins.clone().unwrap();
    let settings = file.with_file_name("settings.json");
    fs::write(&settings,r#"{"theme":"dark","visible":{},"hiddenModels":{},"pickedModels":{},"disabledModels":[],"ownModelsHidden":[],"picksJoin":[],"language":"en","colorblind":true,"accent":"blue"}"#).unwrap();
    let get = |_: &Provider, _: &str| Ok(workspace_catalog().to_string().into_bytes());
    for (plan, label) in [
        ("business", "Business"),
        ("edu", "Edu"),
        ("enterprise", "Enterprise"),
        ("team", "Team"),
    ] {
        fs::write(&file, workspace_login(plan, label).to_string()).unwrap();
        assert_eq!(run(&args, &path, get).unwrap()["status"], "preview");
        assert!(!path.exists());
    }
    args.apply = Some(
        run(&args, &path, get).unwrap()["revision"]
            .as_str()
            .unwrap()
            .into(),
    );
    let applied = run(&args, &path, get).unwrap();
    let reg = snapshot(&path).unwrap().0;
    assert!(reg.permits_imported(NAME, "chosen"));
    assert!(!reg.permits_imported(NAME, "other"));
    let saved = fs::read_to_string(&path).unwrap();
    for field in [
        "id_token",
        "refresh_token",
        "oauth_provenance",
        "available_in_plans",
        "private@example.invalid",
        "old-plan",
    ] {
        assert!(!saved.contains(field), "{field}");
    }
    args.undo = Some(applied["receipt"].as_str().unwrap().into());
    run(&args, &path, |_, _| panic!()).unwrap();
    assert!(snapshot(&path).unwrap().0.providers.is_empty());
}

#[test]
fn display_and_id_token_cannot_supply_access_plan_or_override_identity() {
    let (_dir, path, mut args) = fixture();
    let file = args.logins.clone().unwrap();
    let mut row = workspace_login("team", "Team");
    row[0]["plan"] = json!("team");
    row[0]["authPlan"] = json!("team");
    row[0]["auth"]["tokens"]["access_token"] = login()[0]["auth"]["tokens"]["access_token"].clone();
    fs::write(&file, row.to_string()).unwrap();
    assert_eq!(
        run(&args, &path, |_, _| Ok(workspace_catalog()
            .to_string()
            .into_bytes()))
        .unwrap_err(),
        BAD_CATALOG
    );
    for (key, value) in [
        ("chatgpt_user_id", json!("other")),
        ("chatgpt_account_id", json!("other")),
        ("chatgpt_plan_type", json!("business")),
        ("chatgpt_account_is_fedramp", json!(true)),
    ] {
        let mut row = workspace_login("team", "Team");
        let id = &mut row[0]["auth"]["tokens"]["id_token"];
        let mut payload = claims(id.as_str().unwrap()).unwrap();
        payload[AUTH][key] = value;
        *id = jwt(&payload);
        fs::write(&file, row.to_string()).unwrap();
        assert_eq!(run(&args, &path, |_, _| panic!()).unwrap_err(), SOURCE);
    }
    for label in ["Business", "Team (2)", "Team · renamed", "team"] {
        fs::write(&file, workspace_login("team", label).to_string()).unwrap();
        assert_eq!(run(&args, &path, |_, _| panic!()).unwrap_err(), SOURCE);
    }
    fs::write(&file, login().to_string()).unwrap();
    let settings = file.with_file_name("settings.json");
    args.apply = Some(
        run(&args, &path, fetch).unwrap()["revision"]
            .as_str()
            .unwrap()
            .into(),
    );
    for bad in [
        json!({"pickedModels":{"codex":[]}}),
        json!({"visible":{"codex":[]}}),
        json!({"hiddenModels":{"codex":["chosen"]}}),
        json!({"disabledModels":["*"]}),
        json!({"future":{}}),
        json!({"theme":{}}),
    ] {
        fs::write(&settings, bad.to_string()).unwrap();
        assert_eq!(run(&args, &path, |_, _| panic!()).unwrap_err(), SOURCE);
    }
    assert!(!path.exists());
}

#[test]
fn provenance_and_expiry_are_strict_and_cannot_extend_access() {
    let (_dir, path, args) = fixture();
    let file = args.logins.as_ref().unwrap();
    let mut data = workspace_login("business", "Business");
    let tokens = &mut data[0]["auth"]["tokens"];
    let exp = claims(tokens["access_token"].as_str().unwrap()).unwrap()["exp"]
        .as_u64()
        .unwrap();
    for (raw, expected) in [
        (exp + 1000, exp),
        (exp - 60, exp - 60),
        ((exp - 120) * 1000, exp - 120),
    ] {
        data[0]["auth"]["tokens"]["expires_at"] = json!(raw);
        fs::write(file, data.to_string()).unwrap();
        assert_eq!(
            source(file)
                .unwrap()
                .0
                .oauth
                .unwrap()
                .effective_expires_at(),
            Some(expected)
        );
    }
    for (key, value) in [
        ("expires_at", json!(now_unix_s() - 1)),
        ("expires_at", json!(0)),
        ("expires_at", json!("unknown")),
        ("expires_at", Value::Null),
        (
            "oauth_provenance",
            json!({"issuer":"https://other.invalid","client_id":CODEX_DEFAULT_CLIENT_ID}),
        ),
        (
            "oauth_provenance",
            json!({"issuer":"https://auth.openai.com","client_id":"other"}),
        ),
        (
            "oauth_provenance",
            json!({"issuer":"https://auth.openai.com","client_id":CODEX_DEFAULT_CLIENT_ID,"scope":"custom"}),
        ),
        ("oauth_provenance", json!({})),
    ] {
        let mut row = data.clone();
        row[0]["auth"]["tokens"][key] = value;
        fs::write(file, row.to_string()).unwrap();
        assert_eq!(run(&args, &path, |_, _| panic!()).unwrap_err(), SOURCE);
    }
    assert!(!path.exists());
}

#[test]
fn incompatible_catalog_restrictions_never_write() {
    let (_dir, path, mut args) = fixture();
    fs::write(
        args.logins.as_ref().unwrap(),
        workspace_login("team", "Team").to_string(),
    )
    .unwrap();
    let preview = run(&args, &path, |_, _| {
        Ok(workspace_catalog().to_string().into_bytes())
    })
    .unwrap();
    for (key, value) in [
        ("available_in_plans", json!(["business"])),
        ("available_in_plans", json!([])),
        ("available_in_plans", json!(["team", {}])),
        ("available_in_plans", json!(["team", "future"])),
        ("available_in_plans", Value::Null),
        ("allow_only_chatgpt_workspace_executor", json!(true)),
        ("allow_only_codex_cloud_agent_orchestrator", json!(true)),
        ("requires_sandboxed_review", json!(true)),
        ("guardian", json!({})),
        ("auto_review_model_override", json!("other")),
        ("model_specialty", json!("cyber")),
        ("default_service_tier", json!("future")),
        ("supports_reasoning_summary_parameter", json!("true")),
        ("future_policy", Value::Null),
        ("visibility", json!("hide")),
        (
            "available_access_programs",
            json!({"cyber":["daybreak_blue"]}),
        ),
        ("supported_in_api", json!(false)),
        ("minimal_client_version", json!("0.178.0")),
    ] {
        let mut data = workspace_catalog();
        data["models"][0][key] = value;
        for apply in [None, Some(preview["revision"].as_str().unwrap().into())] {
            args.apply = apply;
            assert_eq!(
                run(&args, &path, |_, _| Ok(data.to_string().into_bytes())).unwrap_err(),
                BAD_CATALOG,
                "{key}"
            );
            assert!(!path.exists());
        }
    }
}

#[test]
fn go_lang_and_optional_login_owner_are_metadata_only() {
    let (_dir, path, mut args) = fixture();
    let file = args.logins.clone().unwrap();
    let settings = file.with_file_name("settings.json");
    for lang in ["system", "en", "zh"] {
        fs::write(
            &settings,
            json!({"lang":lang,"accent":"blue","colorblind":true}).to_string(),
        )
        .unwrap();
        let mut entry = login();
        entry[0]["auth"]["tokens"]["login_owner_id"] = Value::Null;
        fs::write(&file, entry.to_string()).unwrap();
        assert_eq!(run(&args, &path, fetch).unwrap()["status"], "preview");
        entry[0]["auth"]["tokens"]["login_owner_id"] = json!("fixture-owner");
        fs::write(&file, entry.to_string()).unwrap();
        let preview = run(&args, &path, fetch).unwrap();
        args.apply = Some(preview["revision"].as_str().unwrap().to_owned());
        assert!(!preview.to_string().contains("fixture-owner"));
        entry[0]["auth"]["tokens"]["login_owner_id"] = json!("different-owner");
        fs::write(&file, entry.to_string()).unwrap();
        assert_eq!(run(&args, &path, fetch).unwrap_err(), STALE);
        assert!(!path.exists());
        args.apply = None;
    }
    for bad in [json!(true), json!(1), json!(" "), json!({"id":"owner"})] {
        let mut entry = login();
        entry[0]["auth"]["tokens"]["login_owner_id"] = bad;
        fs::write(&file, entry.to_string()).unwrap();
        assert_eq!(run(&args, &path, |_, _| panic!()).unwrap_err(), SOURCE);
    }
    fs::write(&file, login().to_string()).unwrap();
    for bad in [
        json!({"lang":["en"]}),
        json!({"lang":"zh","hiddenModels":{"codex":["chosen"]}}),
    ] {
        fs::write(&settings, bad.to_string()).unwrap();
        assert_eq!(run(&args, &path, |_, _| panic!()).unwrap_err(), SOURCE);
    }
    assert!(!path.exists());
}

#[test]
fn undo_restores_exact_registry_bytes_for_each_map_shape() {
    let pretty =
        format!("{}\n", serde_json::to_string_pretty(&json!({
        "extension":{"keep":[1,2,3]}, "imported_scopes":{},
        "providers":{"other":{"api_key":"synthetic-key","base_url":"https://example.invalid",
        "future":123,"models":["unrelated"],"name":"other","protocol":"openai"}}
    })).unwrap());
    for original in [
        pretty.as_str(),
        "  {\r\n  }\r\n",
        r#"{"providers": {  }, "note": "中文 { }"}"#,
        r#"{ "imported_scopes" : { }, "n": 2.30e+5 }"#,
        r#"{ "providers":{ }, "imported_scopes":{} }"#,
        r#"{"extension":{"providers":{"nested": true}},"pro\u0076iders" : {"other":{"name":"other", "protocol":"openai","base_url":"https://example.invalid","api_key":"private-key","models":["other"]}}}"#,
    ] {
        let (_dir, path, mut args) = fixture();
        fs::write(&path, original).unwrap();
        let mut entry = login();
        entry[0]["auth"]["tokens"]["login_owner_id"] = json!("fixture-owner");
        fs::write(args.logins.as_ref().unwrap(), entry.to_string()).unwrap();
        args.apply = Some(
            run(&args, &path, fetch).unwrap()["revision"]
                .as_str()
                .unwrap()
                .into(),
        );
        let applied = run(&args, &path, fetch).unwrap();
        assert!(!applied.to_string().contains("fixture-owner"));
        let saved = fs::read_to_string(&path).unwrap();
        assert!(!saved.contains("fixture-owner"));
        let receipt = applied["receipt"].as_str().unwrap();
        args.undo = Some(format!(
            "{}-{}",
            receipt.as_bytes()[0] - b'0',
            "0".repeat(64)
        ));
        assert!(run(&args, &path, |_, _| panic!()).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), saved);
        args.undo = Some(receipt.to_owned());
        run(&args, &path, |_, _| panic!()).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
    }
}
