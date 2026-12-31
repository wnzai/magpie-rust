use super::*;
use axum::{Json, Router, extract::Request, response::IntoResponse, routing::get};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};

const OLD: &str = "gpt-5.3-codex";
const NEW: [&str; 3] = ["gpt-6.2-sol", "gpt-6.2-astra", "gpt-6.3-astra"];
const WORKSPACE: &str = "synthetic-workspace-a";
const USER: &str = "synthetic-member-a";
const PRIVATE: &str = "synthetic-vendor-instructions";

fn token(workspace: &str, user: &str, expiry: u64) -> String {
    let payload = json!({
        "exp": expiry,
        "https://api.openai.com/auth": {
            "chatgpt_account_id": workspace, "chatgpt_user_id": user
        }
    });
    format!(
        "mock.{}.mock-signature",
        URL_SAFE_NO_PAD.encode(payload.to_string())
    )
}

fn registered_account(name: &str, workspace: &str, user: &str) -> Value {
    json!({
        "name": name, "protocol": "openai-responses", "base_url": CODEX_DEFAULT_BASE_URL, "auth": "oauth",
        "oauth": {
            "provider": "codex", "access_token": token(workspace, user, now_unix_s() + 3600),
            "account_id": workspace, "refresh_token": "mock-refresh", "extension": [1,2,3]
        },
        "api_keys": ["mock-pool-key"], "models": [OLD], "priority": 41,
        "model_caps": {OLD: {"context": 1234, "unknown_cap": true}}, "future_field": [4,5,6]
    })
}

fn fixture() -> (tempfile::TempDir, PathBuf, Value) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("magpie.json");
    let registry = json!({
        "providers": {
            "personal": registered_account("personal", WORKSPACE, USER),
            "colleague": registered_account("colleague", WORKSPACE, "synthetic-member-b"),
            "separate": registered_account("separate", "synthetic-workspace-b", USER),
            "key-provider": {
                "name":"key-provider", "protocol":"openai-responses", "base_url": CODEX_DEFAULT_BASE_URL,
                "api_key": "mock-private-key", "models": [OLD]
            }
        },
        "groups": {"g": {"name": "g", "strategy": "failover",
            "targets": [{"provider": "personal", "model": OLD}]}},
        "profiles": {"work": {"name": "work", "agent_routes": {"codex": "personal/gpt-5.3-codex"}}},
        "active_profile": "work", "agent_routes": {"codex": "personal/gpt-5.3-codex"},
        "provider_aliases": {"codex": "personal"}, "extension": {"private": "mock-extension"}
    });
    write(&path, &registry);
    (dir, path, registry)
}

fn write(path: &Path, value: &Value) {
    fs::write(path, serde_json::to_vec_pretty(value).unwrap()).unwrap();
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn catalog() -> Value {
    json!({"models": [
        {"slug": NEW[0], "visibility": "list", "base_instructions": PRIVATE},
        {"slug": NEW[1], "visibility": "list", "input_modalities": ["image"]},
        {"slug": NEW[2], "visibility": "list"},
        {"slug": "hidden-model", "visibility": "hide"},
        {"slug": "unknown-visibility-model", "visibility": "new-mode"}
    ]})
}

fn args(name: &str, models: &[&str]) -> SyncArgs {
    SyncArgs {
        name: name.into(),
        models: models.iter().map(|m| (*m).to_owned()).collect(),
        client_version: DEFAULT_CLIENT_VERSION.into(),
        apply: None,
        undo: None,
    }
}

fn synthetic_catalog(p: &Provider, _: &str) -> std::result::Result<Listed, String> {
    let (workspace, user) = principal(p)?;
    if workspace == WORKSPACE && user == USER {
        Catalog::listed(catalog().to_string().as_bytes())
    } else {
        Ok(Listed {
            models: vec![OLD.into()],
            ..Default::default()
        })
    }
}

#[test]
fn list_preview_apply_and_undo_preserve_accounts_keys_and_user_choices() {
    let (_dir, path, mut expected) = fixture();
    let original = fs::read(&path).unwrap();
    let listed = run_at(args("personal", &[]), &path, synthetic_catalog).unwrap();
    assert_eq!(listed, json!({"status":"listed", "available": NEW}));
    let preview = run_at(args("personal", &NEW), &path, synthetic_catalog).unwrap();
    assert_eq!(preview["status"], "preview");
    assert_eq!(preview["added"], json!(NEW));
    assert_eq!(fs::read(&path).unwrap(), original);
    let revision = preview["revision"].as_str().unwrap();

    let mut apply = args("personal", &NEW);
    apply.apply = Some(revision.into());
    let applied = run_at(apply, &path, synthetic_catalog).unwrap();
    assert_eq!(applied["status"], "applied");
    expected["providers"]["personal"]["models"] = json!([OLD, NEW[0], NEW[1], NEW[2]]);
    assert_eq!(read_json(&path), expected);
    assert_eq!(
        run_at(args("personal", &NEW), &path, synthetic_catalog).unwrap()["status"],
        "unchanged"
    );

    expected["providers"]["personal"]["oauth"]["access_token"] =
        json!(token(WORKSPACE, USER, now_unix_s() + 7200));
    expected["extension"]["new"] = json!(true);
    write(&path, &expected);
    let mut revert = args("personal", &[]);
    revert.undo = Some(applied["undo"].as_str().unwrap().into());
    let undone = run_at(revert, &path, |_, _| unreachable!("undo must stay offline")).unwrap();
    assert_eq!(undone["removed"], json!(NEW));
    expected["providers"]["personal"]["models"] = json!([OLD]);
    assert_eq!(read_json(&path), expected);
}

#[test]
fn account_scope_and_current_catalog_gate_apply() {
    let (_dir, path, mut registry) = fixture();
    for name in ["colleague", "separate"] {
        assert!(
            run_at(args(name, &NEW), &path, synthetic_catalog)
                .unwrap_err()
                .contains("listed")
        );
    }
    for name in ["codex", "key-provider"] {
        assert!(run_at(args(name, &NEW), &path, |_, _| unreachable!()).is_err());
    }
    registry["providers"]["personal"]["base_url"] = json!("http://127.0.0.1:1/backend-api/codex");
    write(&path, &registry);
    assert!(
        run_at(args("personal", &NEW), &path, |_, _| unreachable!())
            .unwrap_err()
            .contains("official")
    );
    registry["providers"]["personal"]["base_url"] = json!(CODEX_DEFAULT_BASE_URL);
    let p = serde_json::from_value(registry["providers"]["personal"].clone()).unwrap();
    let mut scope = ImportScope::new(&p);
    scope.models.insert(NEW[0].to_owned());
    registry["imported_scopes"]["personal"] = json!(scope);
    write(&path, &registry);
    assert!(run_at(args("personal", &NEW), &path, synthetic_catalog).is_err());
    assert_eq!(
        run_at(args("personal", &[]), &path, synthetic_catalog).unwrap()["available"],
        json!([NEW[0]])
    );

    let mut apply = args("personal", &[NEW[0]]);
    let preview = run_at(args("personal", &[NEW[0]]), &path, synthetic_catalog).unwrap();
    apply.apply = Some(preview["revision"].as_str().unwrap().into());
    let mut changed = registry.clone();
    changed["providers"]["personal"]["oauth"]["access_token"] =
        json!(token(WORKSPACE, "synthetic-member-b", now_unix_s() + 3600));
    let error = run_at(apply, &path, |p, version| {
        let listed = synthetic_catalog(p, version)?;
        write(&path, &changed);
        Ok(listed)
    })
    .unwrap_err();
    assert_eq!(error, STALE);
    assert_eq!(read_json(&path), changed);
}

#[tokio::test]
async fn catalog_transport_is_read_only_and_does_not_follow_redirects() {
    let p: Provider =
        serde_json::from_value(registered_account("personal", WORKSPACE, USER)).unwrap();
    let auth = format!(
        "Bearer {}",
        p.oauth.as_ref().unwrap().access_token.as_ref().unwrap()
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let redirect_target = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    redirect_target.set_nonblocking(true).unwrap();
    let redirect = format!("http://{}/sink", redirect_target.local_addr().unwrap());
    let base = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new()
        .route(
            "/backend-api/codex/models",
            get(move |request: Request| async move {
                assert_eq!(request.headers()[header::AUTHORIZATION], auth);
                assert_eq!(request.headers()["chatgpt-account-id"], WORKSPACE);
                assert_eq!(request.headers()["originator"], "codex_cli_rs");
                assert_eq!(request.headers()["version"], DEFAULT_CLIENT_VERSION);
                assert_eq!(
                    request.headers()[header::USER_AGENT],
                    "codex_cli_rs/0.177.0"
                );
                assert_eq!(request.headers()[header::ACCEPT], "application/json");
                assert_eq!(request.uri().query(), Some("client_version=0.177.0"));
                assert!(
                    axum::body::to_bytes(request.into_body(), 1)
                        .await
                        .unwrap()
                        .is_empty()
                );
                Json(catalog())
            }),
        )
        .route(
            "/redirect",
            get(move || async move {
                (StatusCode::FOUND, [(header::LOCATION, redirect)]).into_response()
            }),
        )
        .route(
            "/unauthorized",
            get(|| async { (StatusCode::UNAUTHORIZED, PRIVATE) }),
        );
    let serving = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    assert_eq!(
        fetch_at(
            &p,
            DEFAULT_CLIENT_VERSION,
            &format!("{base}/backend-api/codex/models")
        )
        .await
        .unwrap()
        .models,
        NEW
    );
    let error = fetch_at(&p, DEFAULT_CLIENT_VERSION, &format!("{base}/redirect"))
        .await
        .unwrap_err();
    assert!(error.contains("HTTP 302"));
    assert_eq!(
        redirect_target.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    let error = fetch_at(&p, DEFAULT_CLIENT_VERSION, &format!("{base}/unauthorized"))
        .await
        .unwrap_err();
    assert!(error.contains("HTTP 401"));
    assert!(!error.contains(PRIVATE));
    serving.abort();
    let _ = serving.await;

    let mut expired = p;
    expired.oauth.as_mut().unwrap().access_token = Some(token(WORKSPACE, USER, now_unix_s() - 60));
    assert!(
        fetch_at(&expired, DEFAULT_CLIENT_VERSION, &base)
            .await
            .unwrap_err()
            .contains("expired")
    );
}

#[test]
fn invalid_catalog_cannot_authorize_models() {
    let mut duplicate = catalog();
    duplicate["models"]
        .as_array_mut()
        .unwrap()
        .push(json!({"slug":NEW[0],"visibility":"hide"}));
    for value in [
        duplicate,
        json!({"data":[{"id":NEW[0]}]}),
        json!({"models":[{"slug":"*","visibility":"list"}]}),
    ] {
        assert_eq!(
            Catalog::listed(value.to_string().as_bytes()).unwrap_err(),
            BAD_CATALOG
        );
    }
}

#[test]
fn list_and_preview_recheck_membership_after_fetch() {
    for selection in [&[][..], &NEW[..1]] {
        let (_dir, path, mut registry) = fixture();
        registry["providers"]["personal"]["oauth"]["access_token"] =
            json!(token(WORKSPACE, "different-member", now_unix_s() + 3600));
        let result = run_at(args("personal", selection), &path, |provider, version| {
            let listed = synthetic_catalog(provider, version)?;
            write(&path, &registry);
            Ok(listed)
        });
        assert_eq!(result.unwrap_err(), STALE);
        assert_eq!(read_json(&path), registry);
    }
}

#[test]
fn preview_reports_bare_conflicts_and_detects_a_change_before_apply() {
    let (_dir, path, mut registry) = fixture();
    let mut selection = args("personal", &NEW);
    let before = run_at(args("personal", &NEW), &path, synthetic_catalog).unwrap();
    selection.apply = Some(before["revision"].as_str().unwrap().to_owned());
    registry["providers"]["key-provider"]["models"] = json!([OLD, NEW[1]]);
    write(&path, &registry);
    assert_eq!(
        run_at(selection, &path, synthetic_catalog).unwrap_err(),
        STALE
    );
    let after = run_at(args("personal", &NEW), &path, synthetic_catalog).unwrap();
    assert_eq!(after["bare_model_conflicts"], json!([NEW[1]]));
    assert_eq!(read_json(&path), registry);
}

fn with_levels(_: &Provider, _: &str) -> std::result::Result<Listed, String> {
    let mut data = catalog();
    data["models"][0]["supported_reasoning_levels"] = json!(["high"]);
    data["models"][2]["supported_reasoning_levels"] = json!([
        {"effort":"persistent"}, {"effort":"high"}, {"effort":"unknown"},
        {"effort":"high"}, {"effort":7}, {"effort":"ultra"}
    ]);
    Catalog::listed(data.to_string().as_bytes())
}

#[test]
fn explicit_levels_round_trip_without_overwriting_user_rows() {
    let (_dir, path, mut original) = fixture();
    original["providers"]["personal"]["model_caps"][NEW[0]] =
        json!({"levels":["low"], "extension": {"future":true}});
    write(&path, &original);
    let preview = run_at(args("personal", &NEW), &path, with_levels).unwrap();
    assert_eq!(
        preview["levels"],
        json!({(NEW[2]): ["high","ultra","persistent"]})
    );
    let apply = || {
        let mut a = args("personal", &NEW);
        a.apply = Some(preview["revision"].as_str().unwrap().into());
        a
    };
    assert_eq!(
        run_at(apply(), &path, synthetic_catalog).unwrap_err(),
        STALE
    );
    assert_eq!(read_json(&path), original);
    let result = run_at(apply(), &path, with_levels).unwrap();
    let receipt = result["undo"].as_str().unwrap();
    let saved = read_json(&path);
    let mut expected = original.clone();
    expected["providers"]["personal"]["models"] = json!([OLD, NEW[0], NEW[1], NEW[2]]);
    expected["providers"]["personal"]["model_caps"][NEW[2]] =
        json!({"levels":["high","ultra","persistent"]});
    assert_eq!(saved, expected);
    let registry = read(&path).map_err(Error::message).unwrap().0;
    let rows = crate::model_catalog(&registry, Some("codex"), false, None);
    for prefix in ["personal", "codex"] {
        for (i, levels) in [
            json!(["low"]),
            Value::Null,
            json!(["high", "ultra", "persistent"]),
        ]
        .iter()
        .enumerate()
        {
            let id = format!("{prefix}/{}", NEW[i]);
            let row = rows["data"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["id"] == id)
                .unwrap();
            assert_eq!(&row["reasoning_levels"], levels);
        }
    }
    for edit in [
        json!({"levels":["high"]}),
        json!({"levels":["high","ultra","persistent"],"future":true}),
    ] {
        let mut changed = saved.clone();
        changed["providers"]["personal"]["model_caps"][NEW[2]] = edit;
        write(&path, &changed);
        assert_eq!(undo(&path, "personal", receipt).unwrap_err(), INVALID_UNDO);
        assert_eq!(read_json(&path), changed);
    }
    write(&path, &saved);
    undo(&path, "personal", receipt).unwrap();
    assert_eq!(read_json(&path), original);
}

#[test]
fn backfill_only_restores_absent_or_empty_caps() {
    for absent in [true, false] {
        let (_dir, path, mut original) = fixture();
        let p = &mut original["providers"]["personal"];
        p["models"] = json!([NEW[2]]);
        if absent {
            p.as_object_mut().unwrap().remove("model_caps");
        } else {
            p["model_caps"] = json!({});
        }
        write(&path, &original);
        let preview = run_at(args("personal", &NEW[2..]), &path, with_levels).unwrap();
        assert_eq!(preview["added"], json!([]));
        let mut apply = args("personal", &NEW[2..]);
        apply.apply = Some(preview["revision"].as_str().unwrap().into());
        let result = run_at(apply, &path, with_levels).unwrap();
        let receipt = result["undo"].as_str().unwrap();
        assert_eq!(
            run_at(args("personal", &NEW[2..]), &path, with_levels).unwrap()["status"],
            "unchanged"
        );
        undo(&path, "personal", receipt).unwrap();
        assert_eq!(read_json(&path), original);
    }
}

#[test]
fn codex_alias_respects_real_prefix_scope_groups_visibility_and_removal() {
    let (_dir, _, mut data) = fixture();
    let id = format!("codex/{OLD}");
    let count = |data: &Value, agent: &str| {
        let reg: Registry = serde_json::from_value(data.clone()).unwrap();
        let rows = crate::model_catalog(&reg, Some(agent), false, None);
        rows["data"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["id"] == id)
            .count()
    };
    data["providers"]["personal"]["models"] = json!([OLD, OLD]);
    assert_eq!(count(&data, "codex"), 1);
    assert_eq!(count(&data, "claude"), 0);
    let original = data.clone();
    for enabled in [false, true] {
        data["providers"]["codex"] = json!({"name":"codex","protocol":"openai-responses","base_url":"http://127.0.0.1","enabled":enabled,"models":["different"]});
        assert_eq!(count(&data, "codex"), 0);
    }
    data = original.clone();
    data["providers"]["personal"]["enabled"] = json!(false);
    assert_eq!(count(&data, "codex"), 0);
    data = original.clone();
    let mut scope =
        ImportScope::new(&serde_json::from_value(data["providers"]["personal"].clone()).unwrap());
    scope.models.clear();
    data["imported_scopes"]["personal"] = json!(scope);
    assert_eq!(count(&data, "codex"), 0);
    data = original.clone();
    data["provider_aliases"][&id] = json!("group/g");
    assert_eq!(count(&data, "codex"), 0);
    data["groups"]["g"]["targets"]
        .as_array_mut()
        .unwrap()
        .push(json!({"provider":"colleague","model":OLD}));
    let reg: Registry = serde_json::from_value(data.clone()).unwrap();
    assert_eq!(reg.request_model_group(&id), Some(Ok("group/g")));
    assert_eq!(count(&data, "codex"), 0);
    data = original.clone();
    data["model_pickers"]["codex"]["hidden"] = json!([format!("personal/{OLD}")]);
    assert_eq!(count(&data, "codex"), 0);
    data = original;
    data["provider_aliases"]["codex"] = json!("missing");
    assert_eq!(count(&data, "codex"), 0);
    data["provider_aliases"] = json!({});
    assert_eq!(count(&data, "codex"), 0);
}

#[test]
fn legacy_slug_only_receipt_still_undoes_without_rewriting_user_caps() {
    let (_dir, path, original) = fixture();
    let mut registry = original.clone();
    registry["providers"]["personal"]["models"] = json!([OLD, NEW[0]]);
    write(&path, &registry);
    let p: Provider = serde_json::from_value(registry["providers"]["personal"].clone()).unwrap();
    // Reproduce the pre-levels receipt independently of the current writer.
    let state = serde_json::to_vec(&(
        "undo",
        "personal",
        (WORKSPACE, USER),
        ImportScope::identity(&p),
        Option::<ImportScope>::None,
        [OLD, NEW[0]],
        [NEW[0]],
        &p.model_caps,
    ))
    .unwrap();
    let receipt = format!("1:{:x}", Sha256::digest(state));
    undo(&path, "personal", &receipt).unwrap();
    assert_eq!(read_json(&path), original);
}
