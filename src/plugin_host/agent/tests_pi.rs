use super::*;

fn bind(home: &Path, action: Action, rows: &[Value]) -> Result<Value, String> {
    let kind = Adapter::PiDesktop;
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
    Target {
        model: None,
        listen: Some("127.0.0.1:4326".parse().unwrap()),
    }
}
fn rows() -> Vec<Value> {
    vec![
        json!({"id": "demo/alpha", "object": "model", "owned_by": "demo",
               "display_name": "alpha (demo)", "context_window": 8192, "max_output_tokens": 65536,
               "modalities": {"input": ["text", "image"]}, "reasoning_levels": ["none", "low", "high"]}),
        json!({"id": "group/fast", "object": "model", "owned_by": "magpie-rust-group",
               "display_name": "group/fast (fallback)"}),
    ]
}
fn cfg(h: &Path) -> PathBuf {
    h.join(".config/magpie-pi-desktop/plugin/manifest.json")
}

#[test]
fn writes_the_original_manifest_and_removes_a_new_file() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let preview = bind(h, Action::Preview(target()), &rows()).unwrap();
    assert_eq!(preview["state"], "preview");
    assert_eq!(
        preview["baseUrl"],
        "http://127.0.0.1:4326/agent/pi-desktop-app/v1"
    );
    assert_eq!(
        preview["providers"],
        json!([{"id":"magpie","name":"Magpie","models":2}])
    );
    assert!(!h.join(".config").exists());
    bind(h, Action::Connect(target()), &rows()).unwrap();
    let doc: Value = serde_json::from_str(&fs::read_to_string(cfg(h)).unwrap()).unwrap();
    let base = "http://127.0.0.1:4326/agent/pi-desktop-app/v1";
    assert_eq!(
        doc,
        pi_manifest::manifest(base, "magpie-pi-desktop-app", &rows()).unwrap()
    );
    // the key order the original writes
    let text = fs::read_to_string(cfg(h)).unwrap();
    let at: Vec<usize> = PI_KEYS
        .iter()
        .map(|k| text.find(&format!("\n  \"{}\":", k[0])).unwrap())
        .collect();
    assert!(at.is_sorted(), "{text}");
    assert_eq!(
        doc["contributes"]["providers"][0]["models"],
        json!([
            {"id":"demo/alpha","name":"alpha (demo)","contextWindow":8192,"maxTokens":8192,
             "supportsImages":true,"thinkingLevels":["off","low","high"],"defaultThinkingLevel":"high"},
            {"id":"group/fast","name":"group/fast (fallback)"}
        ])
    );
    assert_eq!(
        doc["magpie"],
        json!({"baseUrl":base,"apiKey":"magpie-pi-desktop-app","apiStyle":"chat_completions"})
    );
    assert_eq!(
        bind(h, Action::Connect(target()), &rows()).unwrap()["changed"],
        false
    );
    let status = bind(h, Action::Status, &rows()).unwrap();
    assert_eq!(status["state"], "configured");
    assert!(status["refresh"].as_str().unwrap().contains("preview"));
    bind(h, Action::Disconnect, &[]).unwrap();
    assert!(!cfg(h).exists());
    assert!(!h.join(".magpie-rust-pi-desktop-app.restore.json").exists());
}

#[test]
fn refresh_updates_cards_and_preserves_unrelated_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    bind(h, Action::Connect(target()), &rows()).unwrap();
    let wired = fs::read_to_string(cfg(h))
        .unwrap()
        .replacen('{', r#"{"user":42,"#, 1);
    fs::write(cfg(h), &wired).unwrap();
    let fewer = &rows()[..1];
    assert_eq!(bind(h, Action::Status, fewer).unwrap()["state"], "stale");
    assert_eq!(
        bind(h, Action::Preview(target()), fewer).unwrap()["changed"],
        true
    );
    assert_eq!(fs::read_to_string(cfg(h)).unwrap(), wired);
    let other = Target {
        model: None,
        listen: Some("127.0.0.1:4999".parse().unwrap()),
    };
    bind(h, Action::Connect(other), fewer).unwrap();
    let doc: Value = serde_json::from_str(&fs::read_to_string(cfg(h)).unwrap()).unwrap();
    assert_eq!(
        doc["magpie"]["baseUrl"],
        "http://127.0.0.1:4999/agent/pi-desktop-app/v1"
    );
    assert_eq!(
        doc["contributes"]["providers"][0]["models"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(doc["user"], 42);
    bind(h, Action::Disconnect, &[]).unwrap();
    let left: Value = serde_json::from_str(&fs::read_to_string(cfg(h)).unwrap()).unwrap();
    assert_eq!(left, json!({"user":42}));
}

#[test]
fn interrupted_refresh_can_restore_either_revision() {
    for replaced in [true, false] {
        let tmp = tempfile::tempdir().unwrap();
        let h = tmp.path();
        bind(h, Action::Connect(target()), &rows()).unwrap();
        let before = fs::read_to_string(cfg(h)).unwrap();
        bind(h, Action::Connect(target()), &rows()[..1]).unwrap();
        let backup = h.join(".magpie-rust-pi-desktop-app.restore.json");
        let mut record: Recovery =
            serde_json::from_str(&fs::read_to_string(&backup).unwrap()).unwrap();
        record.previous = Some(before.clone());
        record.save(&backup, false).unwrap();
        if !replaced {
            fs::write(cfg(h), before).unwrap();
        }
        bind(h, Action::Disconnect, &[]).unwrap();
        assert!(!cfg(h).exists() && !backup.exists());
    }
}

#[test]
fn user_fields_survive_and_foreign_manifests_are_never_claimed() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let path = cfg(h);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let foreign = "{\"id\": \"someone.else\", \"name\": \"TEST_PRIVATE\"}\n";
    fs::write(&path, foreign).unwrap();
    let err = bind(h, Action::Connect(target()), &rows()).unwrap_err();
    assert!(!err.contains("TEST_PRIVATE"));
    assert_eq!(fs::read_to_string(&path).unwrap(), foreign);
    assert!(!h.join(".magpie-rust-pi-desktop-app.restore.json").exists());
    // fields the original does not own stay, before and after
    let other = "{\n  \"note\": \"mine\"\n}\n";
    fs::write(&path, other).unwrap();
    bind(h, Action::Connect(target()), &rows()).unwrap();
    bind(h, Action::Disconnect, &[]).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), other);
    // a field added after connect is kept by disconnect
    fs::remove_file(&path).unwrap();
    bind(h, Action::Connect(target()), &rows()).unwrap();
    let later = fs::read_to_string(&path)
        .unwrap()
        .replacen('{', "{\n  \"note\": \"later\",", 1);
    fs::write(&path, &later).unwrap();
    assert_eq!(
        bind(h, Action::Status, &rows()).unwrap()["state"],
        "configured"
    );
    bind(h, Action::Disconnect, &[]).unwrap();
    let left: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(left, json!({"note":"later"}));
}

#[test]
fn drift_and_non_json_files_are_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let path = cfg(h);
    bind(h, Action::Connect(target()), &rows()).unwrap();
    let wired = fs::read_to_string(&path).unwrap();
    let drift = wired.replace("magpie-pi-desktop-app", "TEST_PRIVATE");
    fs::write(&path, &drift).unwrap();
    assert_eq!(
        bind(h, Action::Status, &rows()).unwrap()["state"],
        "conflict"
    );
    let err = bind(h, Action::Disconnect, &[]).unwrap_err();
    assert!(!err.contains("TEST_PRIVATE"));
    assert_eq!(fs::read_to_string(&path).unwrap(), drift);
    fs::write(&path, &wired).unwrap();
    bind(h, Action::Disconnect, &[]).unwrap();
    for bad in ["[]", "{ // note\n}", "{\"a\": 1,}", "{"] {
        fs::write(&path, bad).unwrap();
        assert!(
            bind(h, Action::Connect(target()), &rows()).is_err(),
            "{bad:?}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), bad);
    }
    assert!(!h.join(".magpie-rust-pi-desktop-app.restore.json").exists());
}

#[test]
fn refuses_nonlocal_routes_and_a_model() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    for addr in ["192.0.2.1:80", "127.0.0.1:0"] {
        let t = Target {
            model: None,
            listen: Some(addr.parse().unwrap()),
        };
        assert!(bind(h, Action::Connect(t), &rows()).is_err());
    }
    assert!(!h.join(".config").exists());
    assert!(Adapter::PiDesktop.connect_only());
}

#[test]
fn splits_a_large_catalog_into_cards() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let many: Vec<Value> = (0..97)
        .map(|i| json!({"id": format!("v{i}/m{i}"), "display_name": format!("M{i}")}))
        .collect();
    let report = bind(h, Action::Connect(target()), &many).unwrap();
    assert_eq!(
        report["providers"],
        json!([{"id":"magpie","name":"Magpie","models":64},{"id":"magpie-2","name":"Magpie 2","models":33}])
    );
    bind(h, Action::Disconnect, &[]).unwrap();
}

#[test]
fn installation_hints_match_the_agent_arguments() {
    for kind in ALL {
        let p = kind.package();
        let report = if matches!(
            kind,
            Adapter::Deepzora | Adapter::ReasonixDesktop | Adapter::Nowledge | Adapter::Zycode
        ) {
            json!({"package":kind.npm(),"version":p.version,"entry":"./index.mjs","sha256":p.digest})
        } else {
            json!({"review_only":true,"sha256":p.digest,"review_files":{"agent":p.entry}})
        };
        let cmd = install_hint(&report).unwrap();
        assert_eq!(cmd.contains("--model"), !kind.connect_only());
    }
}
