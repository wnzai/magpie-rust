use super::*;

fn bind(home: &Path, action: Action, rows: &[Value]) -> Result<Value, String> {
    apply_rows(Adapter::PiDesktop, action, home, rows)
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
    let status = bind(h, Action::Status, &[]).unwrap();
    assert_eq!(status["state"], "configured");
    assert!(status["refresh"].as_str().unwrap().contains("disconnect"));
    bind(h, Action::Disconnect, &[]).unwrap();
    assert!(!cfg(h).exists());
    assert!(!h.join(".magpie-rust-pi-desktop-app.restore.json").exists());
}

#[test]
fn changed_models_or_port_ask_for_a_manual_refresh() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    bind(h, Action::Connect(target()), &rows()).unwrap();
    let wired = fs::read_to_string(cfg(h)).unwrap();
    let fewer = &rows()[..1];
    let err = bind(h, Action::Connect(target()), fewer).unwrap_err();
    assert!(err.contains("disconnect, then connect"), "{err}");
    let other = Target {
        model: None,
        listen: Some("127.0.0.1:4999".parse().unwrap()),
    };
    assert!(bind(h, Action::Connect(other), &rows()).is_err());
    assert_eq!(fs::read_to_string(cfg(h)).unwrap(), wired);
    // the guided path: disconnect, then connect with the new list
    bind(h, Action::Disconnect, &[]).unwrap();
    bind(h, Action::Connect(target()), fewer).unwrap();
    let doc: Value = serde_json::from_str(&fs::read_to_string(cfg(h)).unwrap()).unwrap();
    assert_eq!(
        doc["contributes"]["providers"][0]["models"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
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
    assert_eq!(bind(h, Action::Status, &[]).unwrap()["state"], "configured");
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
    assert_eq!(bind(h, Action::Status, &[]).unwrap()["state"], "conflict");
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
