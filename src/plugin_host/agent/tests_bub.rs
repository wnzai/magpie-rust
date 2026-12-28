use super::*;

fn bind(home: &Path, action: Action) -> Result<Value, String> {
    apply(Adapter::Bub, action, home)
}
fn target() -> Target {
    Target {
        model: Some("demo/alpha".into()),
        listen: Some("127.0.0.1:4323".parse().unwrap()),
    }
}

#[test]
fn preview_connect_and_remove_a_new_bub_config() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let cfg = h.join(".bub/config.yml");
    let preview = bind(h, Action::Preview(target())).unwrap();
    assert_eq!(preview["model"], "magpie:demo/alpha");
    assert_eq!(
        preview["providers.magpie"]["api_base"],
        "http://127.0.0.1:4323/agent/bub/v1"
    );
    assert_eq!(preview["providers.magpie"]["type"], "openai");
    assert!(!preview.to_string().contains(KEY));
    assert!(!h.join(".bub").exists());
    bind(h, Action::Connect(target())).unwrap();
    let text = fs::read_to_string(&cfg).unwrap();
    assert!(text.contains("model: \"magpie:demo/alpha\""));
    assert!(text.contains("api_base: \"http://127.0.0.1:4323/agent/bub/v1\""));
    assert_eq!(
        bind(h, Action::Connect(target())).unwrap()["changed"],
        false
    );
    assert_eq!(bind(h, Action::Status).unwrap()["state"], "configured");
    bind(h, Action::Disconnect).unwrap();
    assert!(!cfg.exists());
}

#[test]
fn user_providers_survive_and_drift_is_a_conflict() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let cfg = h.join(".bub/config.yml");
    fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    let original = "model: openai:gpt-5 # mine\nproviders:\n  corp:\n    type: openai\n    api_key: TEST_PRIVATE\nfallback_models:\n  - corp:large\n";
    fs::write(&cfg, original).unwrap();
    let report = bind(h, Action::Connect(target())).unwrap();
    assert!(!report.to_string().contains("TEST_PRIVATE"));
    let wired = fs::read_to_string(&cfg).unwrap();
    assert!(wired.contains("TEST_PRIVATE") && wired.contains("corp:large"));
    let drift = wired.replace("demo/alpha", "demo/manual");
    fs::write(&cfg, &drift).unwrap();
    assert_eq!(bind(h, Action::Status).unwrap()["state"], "conflict");
    assert!(bind(h, Action::Disconnect).is_err());
    assert_eq!(fs::read_to_string(&cfg).unwrap(), drift);
    fs::write(&cfg, format!("{wired}verbose: 1\n")).unwrap();
    bind(h, Action::Disconnect).unwrap();
    assert_eq!(
        fs::read_to_string(&cfg).unwrap(),
        format!("{original}verbose: 1\n")
    );
}

#[test]
fn an_existing_magpie_provider_is_not_claimed() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let cfg = h.join(".bub/config.yml");
    fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    let mine = "providers:\n  magpie:\n    type: magpie\n    api_base: http://127.0.0.1:3425/v1\n";
    fs::write(&cfg, mine).unwrap();
    assert!(bind(h, Action::Connect(target())).is_err());
    assert_eq!(fs::read_to_string(&cfg).unwrap(), mine);
    assert!(!h.join(".magpie-rust-bub.restore.json").exists());
}

#[cfg(unix)]
#[test]
fn refuses_a_linked_bub_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    std::os::unix::fs::symlink(h, h.join(".bub")).unwrap();
    assert!(bind(h, Action::Connect(target())).is_err());
    assert!(!h.join("config.yml").exists());
}

#[test]
fn package_matching_needs_the_reviewed_digest() {
    let p = Adapter::Bub.package();
    let report = json!({"review_only":true,"sha256":p.digest,"review_files":{"agent":p.entry}});
    assert_eq!(adapter(&report), Some("bub"));
}
