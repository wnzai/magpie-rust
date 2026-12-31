use super::*;

fn bind(home: &Path, action: Action, rows: &[Value]) -> Result<Value, String> {
    let kind = Adapter::Lorca;
    apply_at(
        kind,
        action,
        home,
        &kind.config_in(home, None)?,
        rows,
        || None,
    )
}
fn target() -> Target {
    target_at("127.0.0.1:4328")
}
fn target_at(addr: &str) -> Target {
    Target {
        model: None,
        listen: Some(addr.parse().unwrap()),
    }
}
fn row(id: &str) -> Value {
    json!({"id": id, "object": "model", "owned_by": "demo", "display_name": format!("{id} (demo)"),
           "context_window": 131072, "max_output_tokens": 8192,
           "modalities": {"input": ["text", "image"]}, "reasoning_levels": ["none", "high"]})
}
fn cfg(h: &Path) -> PathBuf {
    h.join(".lorca/credentials.json")
}
fn backup(h: &Path) -> PathBuf {
    h.join(".magpie-rust-lorca.restore.json")
}
fn provider(h: &Path) -> Value {
    let doc: Value = serde_json::from_str(&fs::read_to_string(cfg(h)).unwrap()).unwrap();
    doc["custom"]["custom:magpie"].clone()
}
/// Lorca's file with another provider, a built-in key and an unrelated field.
const USER: &str = "{\n  \"anthropic\": {\"api_key\": \"TEST_PRIVATE\"},\n  \"custom\": {\n    \"custom:gemini\": {\"name\": \"Gemini\", \"api\": \"chat-completions\", \"base_url\": \"https://example.invalid/v1\", \"api_key\": \"TEST_PRIVATE\", \"models\": [], \"created_at\": 1}\n  },\n  \"theme\": \"dark\"\n}\n";

#[test]
fn writes_the_original_provider_and_removes_a_new_file() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let rows = [row("demo/a"), row("demo/b")];
    let preview = bind(h, Action::Preview(target()), &rows).unwrap();
    assert_eq!(preview["state"], "preview");
    assert_eq!(preview["baseUrl"], "http://127.0.0.1:4328/agent/lorca/v1");
    assert_eq!(preview["models"], 2);
    assert!(!h.join(".lorca").exists());
    bind(h, Action::Connect(target()), &rows).unwrap();
    let p = provider(h);
    let created = p["created_at"].as_u64().unwrap();
    assert!(created > 1_700_000_000);
    assert_eq!(
        p,
        json!({"name":"Magpie","api":"chat-completions","base_url":"http://127.0.0.1:4328/agent/lorca/v1",
               "api_key":"magpie-lorca","models":[
                 {"id":"demo/a","name":"demo/a (demo)","context_window":131072,"max_output":8192,"images":true,"levels":["off","high"]},
                 {"id":"demo/b","name":"demo/b (demo)","context_window":131072,"max_output":8192,"images":true,"levels":["off","high"]}],
               "created_at":created})
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(fs::metadata(backup(h)).unwrap().mode() & 0o777, 0o600);
    }
    assert_eq!(
        bind(h, Action::Connect(target()), &rows).unwrap()["changed"],
        false
    );
    let status = bind(h, Action::Status, &rows).unwrap();
    assert_eq!(status["state"], "configured");
    assert_eq!(status["refresh_required"], false);
    bind(h, Action::Disconnect, &[]).unwrap();
    assert!(!cfg(h).exists());
    assert!(!backup(h).exists());
}

#[test]
fn an_empty_catalog_keeps_the_models_array() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    bind(h, Action::Connect(target()), &[]).unwrap();
    let text = fs::read_to_string(cfg(h)).unwrap();
    assert!(text.contains("\"models\": []"), "{text}");
    assert_eq!(provider(h)["models"], json!([]));
    bind(h, Action::Disconnect, &[]).unwrap();
}

#[test]
fn other_providers_and_later_user_changes_survive() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    fs::create_dir_all(cfg(h).parent().unwrap()).unwrap();
    fs::write(cfg(h), USER).unwrap();
    let report = bind(h, Action::Connect(target()), &[row("demo/a")]).unwrap();
    assert!(!report.to_string().contains("TEST_PRIVATE"));
    // an unchanged file comes back byte for byte
    bind(h, Action::Disconnect, &[]).unwrap();
    assert_eq!(fs::read_to_string(cfg(h)).unwrap(), USER);
    // later edits outside the managed members stay, inside the provider too
    bind(h, Action::Connect(target()), &[row("demo/a")]).unwrap();
    let later = fs::read_to_string(cfg(h))
        .unwrap()
        .replace("\"theme\": \"dark\"", "\"theme\": \"light\"")
        .replacen(
            "\"name\": \"Magpie\",",
            "\"name\": \"Magpie\",\n      \"note\": \"mine\",",
            1,
        );
    assert!(later.contains("\"note\": \"mine\""));
    fs::write(cfg(h), &later).unwrap();
    assert_eq!(
        bind(h, Action::Status, &[row("demo/a")]).unwrap()["state"],
        "configured"
    );
    bind(h, Action::Disconnect, &[]).unwrap();
    let left: Value = serde_json::from_str(&fs::read_to_string(cfg(h)).unwrap()).unwrap();
    let want: Value =
        serde_json::from_str(&USER.replace("\"theme\": \"dark\"", "\"theme\": \"light\"")).unwrap();
    let mut want = want;
    want["custom"]["custom:magpie"] = json!({"note": "mine"});
    assert_eq!(left, want);
}

#[test]
fn an_existing_custom_magpie_provider_is_never_claimed() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    fs::create_dir_all(cfg(h).parent().unwrap()).unwrap();
    for mine in [
        "{\"custom\": {\"custom:magpie\": {\"api_key\": \"TEST_PRIVATE\"}}}\n",
        "{\"custom\": {\"custom:magpie\": {}}}\n",
    ] {
        fs::write(cfg(h), mine).unwrap();
        for action in [Action::Preview(target()), Action::Connect(target())] {
            let err = bind(h, action, &[row("demo/a")]).unwrap_err();
            assert!(err.contains("custom:magpie"), "{err}");
            assert!(!err.contains("TEST_PRIVATE"));
        }
        assert_eq!(fs::read_to_string(cfg(h)).unwrap(), mine);
        assert!(!backup(h).exists());
    }
}

#[test]
fn refresh_keeps_created_at_and_rewrites_only_managed_members() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    fs::create_dir_all(cfg(h).parent().unwrap()).unwrap();
    fs::write(cfg(h), USER).unwrap();
    let initial = [row("demo/a")];
    bind(h, Action::Connect(target()), &initial).unwrap();
    let created = provider(h)["created_at"].clone();
    let with_user = fs::read_to_string(cfg(h))
        .unwrap()
        .replace("\"theme\": \"dark\"", "\"theme\": \"light\"");
    fs::write(cfg(h), &with_user).unwrap();
    // An address change alone requires a refresh, even with the same catalog.
    let path = cfg(h);
    let status_at =
        |addr| apply_at(Adapter::Lorca, Action::Status, h, &path, &initial, || addr).unwrap();
    let current = status_at(target().listen);
    assert_eq!(current["state"], "configured");
    assert_eq!(current["refresh_required"], false);
    let moved = status_at(target_at("127.0.0.1:4999").listen);
    assert_eq!(moved["state"], "stale");
    assert_eq!(moved["refresh_required"], true);
    assert_eq!(fs::read_to_string(&path).unwrap(), with_user);

    // A catalog change also requires a refresh.
    let rows = [row("demo/a"), row("demo/b")];
    let status = bind(h, Action::Status, &rows).unwrap();
    assert_eq!(status["state"], "stale");
    assert!(status["refresh"].as_str().unwrap().contains("connect"));
    let preview = bind(h, Action::Preview(target_at("127.0.0.1:4999")), &rows).unwrap();
    assert_eq!(preview["changed"], true);
    assert_eq!(fs::read_to_string(cfg(h)).unwrap(), with_user);
    let report = bind(h, Action::Connect(target_at("127.0.0.1:4999")), &rows).unwrap();
    assert_eq!(report["changed"], true);
    let p = provider(h);
    assert_eq!(p["created_at"], created);
    assert_eq!(p["base_url"], "http://127.0.0.1:4999/agent/lorca/v1");
    assert_eq!(p["models"].as_array().unwrap().len(), 2);
    let doc: Value = serde_json::from_str(&fs::read_to_string(cfg(h)).unwrap()).unwrap();
    assert_eq!(doc["theme"], "light");
    // shrink to an empty catalog: the array stays
    bind(h, Action::Connect(target_at("127.0.0.1:4999")), &[]).unwrap();
    assert_eq!(provider(h)["models"], json!([]));
    assert_eq!(provider(h)["created_at"], created);
    // disconnect returns the original file with the later user edit
    bind(h, Action::Disconnect, &[]).unwrap();
    assert_eq!(
        fs::read_to_string(cfg(h)).unwrap(),
        USER.replace("\"theme\": \"dark\"", "\"theme\": \"light\"")
    );
}

#[test]
fn lorca_moving_the_default_model_first_is_not_a_conflict() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let rows = [row("demo/a"), row("demo/b")];
    bind(h, Action::Connect(target()), &rows).unwrap();
    let mut doc: Value = serde_json::from_str(&fs::read_to_string(cfg(h)).unwrap()).unwrap();
    doc["custom"]["custom:magpie"]["models"]
        .as_array_mut()
        .unwrap()
        .reverse();
    fs::write(cfg(h), serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    let status = bind(h, Action::Status, &rows).unwrap();
    assert_eq!(status["state"], "configured");
    assert_eq!(status["refresh_required"], false);
    bind(h, Action::Disconnect, &[]).unwrap();
    assert!(!cfg(h).exists());
}

#[test]
fn drift_and_unsupported_files_are_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    bind(h, Action::Connect(target()), &[row("demo/a")]).unwrap();
    let wired = fs::read_to_string(cfg(h)).unwrap();
    let drift = wired.replace("magpie-lorca", "TEST_PRIVATE");
    fs::write(cfg(h), &drift).unwrap();
    assert_eq!(bind(h, Action::Status, &[]).unwrap()["state"], "conflict");
    for action in [Action::Disconnect, Action::Connect(target())] {
        let err = bind(h, action, &[row("demo/a")]).unwrap_err();
        assert!(!err.contains("TEST_PRIVATE"));
    }
    assert_eq!(fs::read_to_string(cfg(h)).unwrap(), drift);
    // a model edited by hand inside the list is drift too
    let edited = wired.replace("\"demo/a (demo)\"", "\"renamed\"");
    fs::write(cfg(h), &edited).unwrap();
    assert_eq!(bind(h, Action::Status, &[]).unwrap()["state"], "conflict");
    fs::write(cfg(h), &wired).unwrap();
    bind(h, Action::Disconnect, &[]).unwrap();
    fs::create_dir_all(cfg(h).parent().unwrap()).unwrap();
    for bad in [
        "[]",
        "{ // note\n}",
        "{\"a\": 1,}",
        "{",
        "{\"custom\": []}",
        "{\"custom\": {\"custom:magpie\": 1}}",
        "{\"custom\": 1, \"custom\": {}}",
        "{\"custom\": {\"custom:x\": {}, \"custom:x\": {}}}",
    ] {
        fs::write(cfg(h), bad).unwrap();
        assert!(
            bind(h, Action::Connect(target()), &[row("demo/a")]).is_err(),
            "{bad:?}"
        );
        assert_eq!(fs::read_to_string(cfg(h)).unwrap(), bad);
    }
    assert!(!backup(h).exists());
}

#[test]
fn refuses_nonlocal_routes_a_model_and_a_linked_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    for addr in ["192.0.2.1:80", "127.0.0.1:0"] {
        assert!(bind(h, Action::Connect(target_at(addr)), &[row("demo/a")]).is_err());
    }
    assert!(!h.join(".lorca").exists());
    assert!(Adapter::Lorca.connect_only());
    #[cfg(unix)]
    {
        let other = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(other.path(), h.join(".lorca")).unwrap();
        assert!(bind(h, Action::Connect(target()), &[row("demo/a")]).is_err());
        assert_eq!(fs::read_dir(other.path()).unwrap().count(), 0);
    }
}

#[test]
fn install_hint_names_the_lorca_command_without_a_model() {
    let p = Adapter::Lorca.package();
    let report =
        json!({"review_only": true, "sha256": p.digest, "review_files": {"agent": p.entry}});
    let hint = install_hint(&report).unwrap();
    assert!(hint.contains("magpie-rust agent lorca preview"), "{hint}");
    assert!(!hint.contains("--model"));
    assert_eq!(Adapter::Lorca.npm(), "@magpie-community/agent-lorca");
}

#[test]
fn client_reserialization_and_user_default_survive_refresh() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let initial = [row("demo/a"), row("demo/b")];
    bind(h, Action::Connect(target()), &initial).unwrap();
    let mut doc: Value = serde_json::from_str(&fs::read_to_string(cfg(h)).unwrap()).unwrap();
    doc["custom"]["custom:magpie"]["theme"] = json!("dark");
    for moved in [false, true] {
        if moved {
            doc["custom"]["custom:magpie"]["models"]
                .as_array_mut()
                .unwrap()
                .reverse();
        }
        let compact = serde_json::to_string(&doc).unwrap();
        fs::write(cfg(h), &compact).unwrap();
        assert_eq!(
            bind(h, Action::Status, &initial).unwrap()["state"],
            "configured"
        );
        assert_eq!(
            bind(h, Action::Connect(target()), &initial).unwrap()["changed"],
            false
        );
        assert_eq!(fs::read_to_string(cfg(h)).unwrap(), compact);
    }
    bind(
        h,
        Action::Connect(target()),
        &[row("demo/a"), row("demo/b"), row("demo/c")],
    )
    .unwrap();
    assert_eq!(provider(h)["models"][0]["id"], "demo/b");
    bind(h, Action::Disconnect, &[]).unwrap();
    assert_eq!(provider(h), json!({"theme":"dark"}));
}
