use super::*;

const EDITIONS: [Adapter; 2] = [Adapter::DesignMac, Adapter::DesignWindows];

fn target() -> Target {
    Target {
        model: None,
        listen: Some("127.0.0.1:4327".parse().unwrap()),
    }
}
fn row(id: &str) -> Value {
    json!({"id": id, "object": "model", "owned_by": "demo", "display_name": "TEST_PRIVATE",
           "context_window": 100000, "max_output_tokens": 8192, "reasoning_levels": ["none", "low", "high"]})
}
fn rows(n: usize) -> Vec<Value> {
    (0..n).map(|i| row(&format!("demo/m{i}"))).collect()
}
fn cfg(kind: Adapter, h: &Path) -> PathBuf {
    kind.config_in(h, None).unwrap()
}
fn bind(kind: Adapter, h: &Path, action: Action, rows: &[Value]) -> Result<Value, String> {
    apply_at(kind, action, h, &cfg(kind, h), rows, || None)
}
/// Nothing but the lock file: no settings folder and no recovery record.
fn no_design_files(h: &Path) -> bool {
    fs::read_dir(h)
        .unwrap()
        .all(|e| e.unwrap().file_name() == ".magpie-rust-minimax-design.lock")
}
fn backup(h: &Path) -> PathBuf {
    h.join(".magpie-rust-minimax-design.restore.json")
}
/// A Design file with another custom model, settings and a later key.
const USER: &str = "{\n  \"config\": {\n    \"theme\": \"dark\",\n    \"customModels\": {\n      \"user-custom-other\": {\"protocol\": \"anthropic\", \"apiKey\": \"TEST_PRIVATE\", \"models\": [{\"id\": \"x\"}]}\n    },\n    \"homeAgentModelId\": \"user-custom-other/x\"\n  },\n  \"version\": 3\n}\n";

#[test]
fn paths_follow_each_edition_and_stay_in_the_home() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    assert_eq!(
        cfg(Adapter::DesignMac, h),
        h.join("Library/Application Support/@hilo/desktop/hub-config.json")
    );
    let roaming = |v: &str| design_appdata(h, Some(v.into()));
    let default = design_appdata(h, None).unwrap();
    assert_eq!(default, ["AppData", "Roaming", "@hilo", "desktop"]);
    let custom = h.join("Roam");
    assert_eq!(
        roaming(custom.to_str().unwrap()).unwrap(),
        ["Roam", "@hilo", "desktop"]
    );
    for bad in [
        "relative/AppData".to_owned(),
        "/elsewhere/AppData".to_owned(),
        format!("{}/../x", h.display()),
    ] {
        assert!(roaming(&bad).is_err(), "{bad}");
    }
    // Both editions share the agent id but not the reviewed digest.
    assert_eq!(
        Adapter::DesignMac.package().id,
        Adapter::DesignWindows.package().id
    );
    assert_ne!(
        Adapter::DesignMac.package().digest,
        Adapter::DesignWindows.package().digest
    );
    for kind in EDITIONS {
        let report = json!({"review_only": true, "sha256": kind.package().digest,
                            "review_files": {"agent": "./minimax-design.agent.js"}});
        assert_eq!(reviewed_adapter(&report).map(|k| k.npm()), Some(kind.npm()));
        let hint = install_hint(&report).unwrap();
        if Adapter::design_here().map(Adapter::npm) == Some(kind.npm()) {
            assert!(hint.contains("run magpie-rust agent minimax-design preview."));
        } else {
            assert!(hint.contains("not"), "{hint}");
            assert!(!hint.starts_with("magpie-rust agent minimax-design preview"));
        }
    }
}

#[test]
fn writes_the_original_entries_and_removes_a_new_file() {
    for kind in EDITIONS {
        let tmp = tempfile::tempdir().unwrap();
        let h = tmp.path();
        let path = cfg(kind, h);
        let preview = bind(kind, h, Action::Preview(target()), &rows(2)).unwrap();
        assert_eq!(preview["state"], "preview");
        assert_eq!(
            preview["baseUrl"],
            "http://127.0.0.1:4327/agent/minimax-design/v1"
        );
        assert!(!preview.to_string().contains("TEST_PRIVATE"));
        assert!(no_design_files(h));
        bind(kind, h, Action::Connect(target()), &rows(2)).unwrap();
        let doc: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let want = design_catalog::connect(
            kind.design().unwrap(),
            "http://127.0.0.1:4327/agent/minimax-design/v1",
            "magpie-minimax-design",
            &rows(2),
        )
        .unwrap();
        assert_eq!(want.len(), 1);
        assert_eq!(
            doc["config"]["customModels"]["user-custom-magpie"],
            want[0].1
        );
        assert_eq!(
            doc["config"]["customModels"]["user-custom-magpie"]["models"][0],
            json!({"id":"demo/m0","contextWindow":100000,"maxOutputTokens":8192,"reasoningLevels":["low","high"]})
        );
        let saved: Value = serde_json::from_str(&fs::read_to_string(backup(h)).unwrap()).unwrap();
        assert_eq!(saved["path"], json!(path));
        assert_eq!(
            bind(kind, h, Action::Connect(target()), &rows(2)).unwrap()["changed"],
            false
        );
        let status = bind(kind, h, Action::Status, &rows(2)).unwrap();
        assert_eq!(status["edition"], kind.npm());
        bind(kind, h, Action::Disconnect, &[]).unwrap();
        assert!(!path.exists());
        assert!(!backup(h).exists());
    }
}

#[test]
fn other_models_and_later_user_fields_survive() {
    for kind in EDITIONS {
        let tmp = tempfile::tempdir().unwrap();
        let h = tmp.path();
        let path = cfg(kind, h);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, USER).unwrap();
        let report = bind(kind, h, Action::Connect(target()), &rows(3)).unwrap();
        assert!(!report.to_string().contains("TEST_PRIVATE"));
        let wired: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(
            wired["config"]["customModels"]["user-custom-other"]["apiKey"],
            "TEST_PRIVATE"
        );
        assert_eq!(wired["config"]["homeAgentModelId"], "user-custom-other/x");
        // unchanged file: back byte for byte
        bind(kind, h, Action::Disconnect, &[]).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), USER);
        // Design changes its own fields while connected: they stay
        bind(kind, h, Action::Connect(target()), &rows(3)).unwrap();
        let later = fs::read_to_string(&path)
            .unwrap()
            .replace("\"theme\": \"dark\"", "\"theme\": \"light\"")
            .replace("\"version\": 3", "\"version\": 4");
        fs::write(&path, &later).unwrap();
        assert_eq!(
            bind(kind, h, Action::Status, &rows(3)).unwrap()["state"],
            "configured"
        );
        bind(kind, h, Action::Disconnect, &[]).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            USER.replace("\"theme\": \"dark\"", "\"theme\": \"light\"")
                .replace("\"version\": 3", "\"version\": 4")
        );
    }
}

#[test]
fn existing_entries_with_magpie_names_are_never_claimed() {
    for kind in EDITIONS {
        for name in [
            "user-custom-magpie",
            "user-custom-magpie-2",
            "user-custom-magpie-17",
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let h = tmp.path();
            let path = cfg(kind, h);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let mine = format!(
                "{{\"config\": {{\"customModels\": {{\"{name}\": {{\"apiKey\": \"TEST_PRIVATE\"}}}}}}}}\n"
            );
            fs::write(&path, &mine).unwrap();
            let err = bind(kind, h, Action::Connect(target()), &rows(1)).unwrap_err();
            assert!(err.contains("user-custom-magpie"), "{err}");
            assert!(!err.contains("TEST_PRIVATE"));
            assert_eq!(fs::read_to_string(&path).unwrap(), mine);
            assert!(!backup(h).exists());
        }
    }
}

#[test]
fn mac_splits_and_disconnect_removes_every_entry_it_wrote() {
    let kind = Adapter::DesignMac;
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let path = cfg(kind, h);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, USER).unwrap();
    let report = bind(kind, h, Action::Connect(target()), &rows(101)).unwrap();
    assert_eq!(
        report["entries"],
        json!([
            {"key":"config.customModels.user-custom-magpie","models":50},
            {"key":"config.customModels.user-custom-magpie-2","models":50},
            {"key":"config.customModels.user-custom-magpie-3","models":1}
        ])
    );
    // The keys come from the verified record, not today's model count.
    let status = bind(kind, h, Action::Status, &rows(10)).unwrap();
    assert_eq!(status["state"], "stale");
    assert!(status["refresh"].as_str().unwrap().contains("preview"));
    let before = fs::read(&path).unwrap();
    bind(kind, h, Action::Preview(target()), &rows(10)).unwrap();
    assert_eq!(fs::read(&path).unwrap(), before);
    bind(kind, h, Action::Connect(target()), &rows(10)).unwrap();
    assert_eq!(
        design_entries(&fs::read_to_string(&path).unwrap())
            .unwrap()
            .len(),
        1
    );
    bind(kind, h, Action::Connect(target()), &rows(101)).unwrap();
    assert_eq!(fs::read(&path).unwrap(), before);
    bind(kind, h, Action::Disconnect, &[]).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), USER);
    // Windows writes one entry whatever the count.
    let win = tempfile::tempdir().unwrap();
    let r = bind(
        Adapter::DesignWindows,
        win.path(),
        Action::Connect(target()),
        &rows(101),
    )
    .unwrap();
    assert_eq!(r["entries"].as_array().unwrap().len(), 1);
}

#[test]
fn mac_refuses_a_catalog_design_cannot_use_and_windows_writes_it() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let bare = vec![json!({"id": "demo/no-limits"})];
    let err = bind(Adapter::DesignMac, h, Action::Connect(target()), &bare).unwrap_err();
    assert!(err.contains("valid context and output limits"), "{err}");
    assert!(bind(Adapter::DesignMac, h, Action::Connect(target()), &[]).is_err());
    assert!(no_design_files(h));
    bind(Adapter::DesignWindows, h, Action::Connect(target()), &bare).unwrap();
    let doc: Value =
        serde_json::from_str(&fs::read_to_string(cfg(Adapter::DesignWindows, h)).unwrap()).unwrap();
    assert_eq!(
        doc["config"]["customModels"]["user-custom-magpie"]["models"],
        json!([{"id": "demo/no-limits"}])
    );
}

#[test]
fn a_changed_appdata_is_refused_without_writing() {
    let kind = Adapter::DesignWindows;
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let first = cfg(kind, h);
    bind(kind, h, Action::Connect(target()), &rows(1)).unwrap();
    let wired = fs::read_to_string(&first).unwrap();
    let parts = design_appdata(h, Some(h.join("Other").into_os_string())).unwrap();
    let other = parts
        .iter()
        .fold(h.to_owned(), |p, d| p.join(d))
        .join("hub-config.json");
    for action in [
        Action::Status,
        Action::Disconnect,
        Action::Connect(target()),
    ] {
        let err = apply_at(kind, action, h, &other, &rows(1), || None).unwrap_err();
        assert!(err.contains("APPDATA"), "{err}");
    }
    assert!(!other.exists());
    assert_eq!(fs::read_to_string(&first).unwrap(), wired);
    bind(kind, h, Action::Disconnect, &[]).unwrap();
    assert!(!first.exists());
}

#[test]
fn drift_tampered_records_and_non_json_files_are_refused() {
    for kind in EDITIONS {
        let tmp = tempfile::tempdir().unwrap();
        let h = tmp.path();
        let path = cfg(kind, h);
        bind(kind, h, Action::Connect(target()), &rows(2)).unwrap();
        let wired = fs::read_to_string(&path).unwrap();
        let drift = wired.replace("magpie-minimax-design", "TEST_PRIVATE");
        fs::write(&path, &drift).unwrap();
        assert_eq!(
            bind(kind, h, Action::Status, &[]).unwrap()["state"],
            "conflict"
        );
        let err = bind(kind, h, Action::Disconnect, &[]).unwrap_err();
        assert!(!err.contains("TEST_PRIVATE"));
        assert_eq!(fs::read_to_string(&path).unwrap(), drift);
        fs::write(&path, &wired).unwrap();
        // a record whose applied file skips -2 is not trusted
        let mut r: Recovery =
            serde_json::from_str(&fs::read_to_string(backup(h)).unwrap()).unwrap();
        let good = r.applied.clone();
        r.applied = good.replace("\"user-custom-magpie\"", "\"user-custom-magpie-3\"");
        r.save(&backup(h), false).unwrap();
        assert!(bind(kind, h, Action::Disconnect, &[]).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), wired);
        r.applied = good;
        r.save(&backup(h), false).unwrap();
        bind(kind, h, Action::Disconnect, &[]).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        for bad in [
            "[]",
            "{ // note\n}",
            "{\"a\": 1,}",
            "{",
            "{\"config\": []}",
            "{\"config\": {\"customModels\": 1}}",
        ] {
            fs::write(&path, bad).unwrap();
            assert!(
                bind(kind, h, Action::Connect(target()), &rows(1)).is_err(),
                "{bad:?}"
            );
            assert_eq!(fs::read_to_string(&path).unwrap(), bad);
        }
        assert!(!backup(h).exists());
    }
}

#[test]
fn refuses_nonlocal_routes_and_a_model() {
    for kind in EDITIONS {
        let tmp = tempfile::tempdir().unwrap();
        let h = tmp.path();
        for addr in ["192.0.2.1:80", "127.0.0.1:0"] {
            let t = Target {
                model: None,
                listen: Some(addr.parse().unwrap()),
            };
            assert!(bind(kind, h, Action::Connect(t), &rows(1)).is_err());
        }
        assert!(no_design_files(h));
        assert!(kind.connect_only());
    }
}

#[test]
fn entry_names_are_exact() {
    for (name, want) in [
        ("user-custom-magpie", Some(1)),
        ("user-custom-magpie-2", Some(2)),
        ("user-custom-magpie-10", Some(10)),
        ("user-custom-magpie-1", None),
        ("user-custom-magpie-0", None),
        ("user-custom-magpie-02", None),
        ("user-custom-magpie-x", None),
        ("user-custom-magpie2", None),
        ("user-custom-magpies", None),
        ("user-custom-other", None),
    ] {
        assert_eq!(design_index(name), want, "{name}");
    }
}

#[test]
fn refresh_recovery_distinguishes_an_identical_first_card() {
    let kind = Adapter::DesignMac;
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let path = cfg(kind, h);
    let mut list = rows(51);
    list.push(json!({"id":"demo/unknown"}));
    assert_eq!(
        bind(kind, h, Action::Connect(target()), &list).unwrap()["skipped_models"],
        1
    );
    let old = fs::read_to_string(&path).unwrap();
    bind(kind, h, Action::Connect(target()), &rows(50)).unwrap();
    let mut rec: Recovery = serde_json::from_str(&fs::read_to_string(backup(h)).unwrap()).unwrap();
    rec.previous = Some(old.clone());
    rec.save(&backup(h), false).unwrap();
    fs::write(&path, old).unwrap();
    bind(kind, h, Action::Disconnect, &[]).unwrap();
    assert!(!path.exists());
}
