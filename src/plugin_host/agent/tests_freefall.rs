use super::*;

fn bind(home: &Path, action: Action) -> Result<Value, String> {
    apply(Adapter::Freefall, action, home)
}
fn target() -> Target {
    Target {
        model: Some("demo/vision".into()),
        listen: Some("127.0.0.1:4321".parse().unwrap()),
    }
}

#[test]
fn preview_is_read_only_and_each_agent_owns_its_own_state() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let cfg = h.join(".config/freefall/config.toml");
    let preview = bind(h, Action::Preview(target())).unwrap();
    assert_eq!(preview["provider"], "openai-compatible:demo/vision");
    assert_eq!(
        preview["base_urls.openai-compatible"],
        "http://127.0.0.1:4321/agent/freefall/v1"
    );
    assert!(!h.join(".config").exists());
    apply(Adapter::Aider, Action::Connect(target()), h).unwrap();
    let aider = fs::read(h.join(".aider.conf.yml")).unwrap();
    bind(h, Action::Connect(target())).unwrap();
    assert_eq!(
        bind(h, Action::Connect(target())).unwrap()["changed"],
        false
    );
    let text = fs::read_to_string(&cfg).unwrap();
    let doc = text.parse::<toml_edit::DocumentMut>().unwrap();
    assert_eq!(doc["provider"].as_str(), preview["provider"].as_str());
    assert_eq!(
        doc["base_urls"]["openai-compatible"].as_str(),
        preview["base_urls.openai-compatible"].as_str()
    );
    assert!(!doc.contains_key("keys"));
    assert!(!text.contains(KEY));
    bind(h, Action::Disconnect).unwrap();
    assert!(!cfg.exists());
    assert_eq!(fs::read(h.join(".aider.conf.yml")).unwrap(), aider);
    apply(Adapter::Aider, Action::Disconnect, h).unwrap();
}

#[test]
fn later_edit_survives_and_drift_cannot_be_overwritten() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let cfg = h.join(".config/freefall/config.toml");
    fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    let original = "# custom\r\nprovider = 'ollama:demo' # mine\r\n[keys]\r\nopenai-compatible = 'MY_PRIVATE_ENV'\r\n";
    fs::write(&cfg, original).unwrap();
    let report = bind(h, Action::Connect(target())).unwrap();
    assert!(!report.to_string().contains("MY_PRIVATE_ENV"));
    let text = fs::read_to_string(&cfg).unwrap();
    assert!(text.contains("MY_PRIVATE_ENV"));
    let drift = text.replace("demo/vision", "demo/manual");
    fs::write(&cfg, &drift).unwrap();
    assert_eq!(bind(h, Action::Status).unwrap()["state"], "conflict");
    assert!(bind(h, Action::Disconnect).is_err());
    assert_eq!(fs::read_to_string(&cfg).unwrap(), drift);
    fs::write(&cfg, format!("{text}\r\n[extra]\r\nkeep = true\r\n")).unwrap();
    bind(h, Action::Disconnect).unwrap();
    let restored = fs::read_to_string(&cfg).unwrap();
    assert!(restored.contains("provider = 'ollama:demo' # mine"));
    assert!(restored.contains("MY_PRIVATE_ENV"));
    assert_eq!(
        restored.parse::<toml_edit::DocumentMut>().unwrap()["extra"]["keep"].as_bool(),
        Some(true)
    );
    assert!(!restored.contains("/agent/freefall"));
}

#[cfg(unix)]
#[test]
fn refuses_linked_config_parent_before_writing() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    fs::create_dir(h.join(".config")).unwrap();
    std::os::unix::fs::symlink(h, h.join(".config/freefall")).unwrap();
    assert!(bind(h, Action::Connect(target())).is_err());
    assert!(!h.join("config.toml").exists());
    assert!(!h.join(".magpie-rust-freefall.restore.json").exists());
}
