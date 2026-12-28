use super::*;

fn bind(home: &Path, action: Action) -> Result<Value, String> {
    apply(Adapter::Eta, action, home)
}
fn target() -> Target {
    Target {
        model: None,
        listen: Some("127.0.0.1:4324".parse().unwrap()),
    }
}

#[test]
fn writes_the_original_contract_and_removes_a_new_file() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let cfg = h.join(".config/eta/magpie.json");
    let preview = bind(h, Action::Preview(target())).unwrap();
    assert_eq!(preview["baseUrl"], "http://127.0.0.1:4324");
    assert!(!preview.to_string().contains(KEY));
    assert!(!h.join(".config").exists());
    bind(h, Action::Connect(target())).unwrap();
    let doc: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(
        doc,
        json!({"version":1,"baseUrl":"http://127.0.0.1:4324","apiKey":crate::ETA_LOCAL})
    );
    assert_eq!(
        bind(h, Action::Connect(target())).unwrap()["changed"],
        false
    );
    assert_eq!(bind(h, Action::Status).unwrap()["state"], "configured");
    bind(h, Action::Disconnect).unwrap();
    assert!(!cfg.exists());
}

#[test]
fn user_fields_survive_and_existing_values_are_never_claimed() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let cfg = h.join(".config/eta/magpie.json");
    fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    // An existing connection to another gateway is never overwritten.
    let mine =
        "{\"version\": 1, \"baseUrl\": \"http://127.0.0.1:3425\", \"apiKey\": \"TEST_PRIVATE\"}\n";
    fs::write(&cfg, mine).unwrap();
    let err = bind(h, Action::Connect(target())).unwrap_err();
    assert!(!err.contains("TEST_PRIVATE"));
    assert_eq!(fs::read_to_string(&cfg).unwrap(), mine);
    assert!(!h.join(".magpie-rust-eta.restore.json").exists());
    // Unrelated fields already there are kept, before and after.
    let other = "{\n  \"theme\": \"light\"\n}\n";
    fs::write(&cfg, other).unwrap();
    bind(h, Action::Connect(target())).unwrap();
    bind(h, Action::Disconnect).unwrap();
    assert_eq!(fs::read_to_string(&cfg).unwrap(), other);
    // Later edits to fields Magpie-Rust does not own are kept.
    fs::remove_file(&cfg).unwrap();
    bind(h, Action::Connect(target())).unwrap();
    let wired = fs::read_to_string(&cfg).unwrap();
    let later = wired.replacen('{', "{\n  \"theme\": \"dark\",", 1);
    fs::write(&cfg, &later).unwrap();
    bind(h, Action::Disconnect).unwrap();
    let restored: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
    assert_eq!(restored, json!({"theme":"dark"}));
}

#[test]
fn drift_and_unsupported_files_are_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let cfg = h.join(".config/eta/magpie.json");
    bind(h, Action::Connect(target())).unwrap();
    let wired = fs::read_to_string(&cfg).unwrap();
    let drift = wired.replace("4324", "4999");
    fs::write(&cfg, &drift).unwrap();
    assert_eq!(bind(h, Action::Status).unwrap()["state"], "conflict");
    assert!(bind(h, Action::Disconnect).is_err());
    assert_eq!(fs::read_to_string(&cfg).unwrap(), drift);
    fs::write(&cfg, &wired).unwrap();
    bind(h, Action::Disconnect).unwrap();
    for bad in ["[]", "{\"apiKey\": 1, \"apiKey\": 2}", "{ // note\n}", "{"] {
        fs::write(&cfg, bad).unwrap();
        assert!(bind(h, Action::Connect(target())).is_err(), "{bad:?}");
        assert_eq!(fs::read_to_string(&cfg).unwrap(), bad);
    }
    assert!(!h.join(".magpie-rust-eta.restore.json").exists());
}

#[test]
fn refuses_models_and_nonlocal_routes() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    for addr in ["192.0.2.1:80", "127.0.0.1:0"] {
        let t = Target {
            model: None,
            listen: Some(addr.parse().unwrap()),
        };
        assert!(bind(h, Action::Connect(t)).is_err());
    }
    assert!(!h.join(".config").exists());
}

#[cfg(unix)]
#[test]
fn refuses_a_linked_config_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    fs::create_dir(h.join(".config")).unwrap();
    std::os::unix::fs::symlink(h, h.join(".config/eta")).unwrap();
    assert!(bind(h, Action::Connect(target())).is_err());
    assert!(!h.join("magpie.json").exists());
}

#[test]
fn eta_refuses_a_config_that_only_exceeds_the_limit_after_connect() {
    let input = format!(r#"{{"other":"{}"}}"#, "a".repeat(65512));
    assert!(Adapter::Eta.check_format(&input).is_ok());
    assert!(
        Adapter::Eta
            .edit(&input, "127.0.0.1:8787".parse().unwrap(), "", &[])
            .is_err()
    );
}
