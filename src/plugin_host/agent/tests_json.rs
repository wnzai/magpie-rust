use super::*;

fn target() -> Target {
    Target {
        model: Some("demo/alpha".into()),
        listen: Some("127.0.0.1:4322".parse().unwrap()),
    }
}

fn json_at(path: &Path) -> Value {
    crate::mcp_client::jsonc::parse_value(&fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn each_json_adapter_writes_only_its_reviewed_keys_and_removes_a_new_file() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    for (kind, expect) in [
        (
            Adapter::Rhino,
            json!({"model":"demo/alpha","baseUrl":"http://127.0.0.1:4322","apiKey":KEY}),
        ),
        (
            Adapter::Type4me,
            json!({"model":"demo/alpha","baseURL":"http://127.0.0.1:4322/v1","apiKey":KEY}),
        ),
        (
            Adapter::OpenCodeReview,
            json!({"provider":"magpie","model":"demo/alpha","custom_providers":{"magpie":{
                "url":"http://127.0.0.1:4322","protocol":"anthropic","api_key":KEY}}}),
        ),
    ] {
        let cfg = kind.config(h).unwrap();
        let preview = apply(kind, Action::Preview(target()), h).unwrap();
        assert_eq!(preview["state"], "preview");
        assert!(!preview.to_string().contains(KEY));
        assert!(!cfg.exists());
        apply(kind, Action::Connect(target()), h).unwrap();
        assert_eq!(json_at(&cfg), expect);
        assert_eq!(
            apply(kind, Action::Connect(target()), h).unwrap()["changed"],
            false
        );
        assert_eq!(
            apply(kind, Action::Status, h).unwrap()["state"],
            "configured"
        );
        apply(kind, Action::Disconnect, h).unwrap();
        assert!(!cfg.exists(), "{}", kind.package().id);
    }
    assert!(!h.join(".aider.conf.yml").exists());
}

#[test]
fn opencodereview_keeps_siblings_and_refuses_hand_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let kind = Adapter::OpenCodeReview;
    let cfg = kind.config(h).unwrap();
    fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    let original = "{\r\n  \"provider\": \"corp\",\r\n  \"model\": \"corp-large\",\r\n  \"custom_providers\": {\r\n    \"corp\": { \"url\": \"https://corp.example\", \"api_key\": \"TEST_PRIVATE\" }\r\n  },\r\n  \"effort\": \"high\"\r\n}\r\n";
    fs::write(&cfg, original).unwrap();
    let report = apply(kind, Action::Connect(target()), h).unwrap();
    assert!(!report.to_string().contains("TEST_PRIVATE"));
    let wired = fs::read_to_string(&cfg).unwrap();
    assert!(serde_json::from_str::<Value>(&wired).is_ok());
    assert_eq!(wired.matches('\n').count(), wired.matches("\r\n").count());
    let doc = json_at(&cfg);
    assert_eq!(doc["custom_providers"]["corp"]["api_key"], "TEST_PRIVATE");
    assert_eq!(doc["custom_providers"]["magpie"]["protocol"], "anthropic");
    assert_eq!(doc["effort"], "high");
    // a hand edit inside the managed provider object is a conflict
    let drift = wired.replace("\"anthropic\"", "\"openai\"");
    fs::write(&cfg, &drift).unwrap();
    assert_eq!(apply(kind, Action::Status, h).unwrap()["state"], "conflict");
    assert!(apply(kind, Action::Disconnect, h).is_err());
    assert_eq!(fs::read_to_string(&cfg).unwrap(), drift);
    // an unrelated later edit survives disconnect
    let later = wired.replace("\"effort\": \"high\"", "\"effort\": \"low\"");
    fs::write(&cfg, &later).unwrap();
    apply(kind, Action::Disconnect, h).unwrap();
    assert_eq!(
        fs::read_to_string(&cfg).unwrap(),
        original.replace("\"effort\": \"high\"", "\"effort\": \"low\"")
    );
    assert!(!h.join(".magpie-rust-opencodereview.restore.json").exists());
}

#[test]
fn an_unchanged_file_is_restored_byte_for_byte() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    for (kind, original) in [
        (
            Adapter::Rhino,
            "{\n  \"model\": \"own\",\n  \"theme\": \"dark\"\n}",
        ),
        (Adapter::Type4me, "\u{feff}{\"apiKey\": \"TEST_PRIVATE\"}\n"),
        (Adapter::OpenCodeReview, "{}\n"),
    ] {
        let cfg = kind.config(h).unwrap();
        fs::create_dir_all(cfg.parent().unwrap()).unwrap();
        fs::write(&cfg, original).unwrap();
        apply(kind, Action::Connect(target()), h).unwrap();
        assert_ne!(fs::read_to_string(&cfg).unwrap(), original);
        apply(kind, Action::Disconnect, h).unwrap();
        assert_eq!(fs::read_to_string(&cfg).unwrap(), original);
    }
}

#[test]
fn unsupported_json_is_left_alone() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let kind = Adapter::Type4me;
    let cfg = kind.config(h).unwrap();
    fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    for bad in [
        "[]",
        "{\"model\": 1, \"model\": 2}",
        "{\"a\": 1",
        "{\r\n\"a\": 1\n}",
    ] {
        fs::write(&cfg, bad).unwrap();
        assert!(
            apply(kind, Action::Connect(target()), h).is_err(),
            "{bad:?}"
        );
        assert_eq!(fs::read_to_string(&cfg).unwrap(), bad);
        assert!(!h.join(".magpie-rust-type4me.restore.json").exists());
    }
}

#[cfg(unix)]
#[test]
fn refuses_linked_parents() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    std::os::unix::fs::symlink(h, h.join(".opencodereview")).unwrap();
    assert!(apply(Adapter::OpenCodeReview, Action::Connect(target()), h).is_err());
    assert!(!h.join("config.json").exists());
    fs::create_dir_all(h.join("Library")).unwrap();
    std::os::unix::fs::symlink(h, h.join("Library/Application Support")).unwrap();
    assert!(apply(Adapter::Type4me, Action::Connect(target()), h).is_err());
}

#[test]
fn package_matching_needs_the_exact_reviewed_digest() {
    for kind in [Adapter::Rhino, Adapter::Type4me, Adapter::OpenCodeReview] {
        let p = kind.package();
        let report = json!({"review_only":true,"sha256":p.digest,"review_files":{"agent":p.entry}});
        assert_eq!(adapter(&report), Some(p.id));
        let mut other = report.clone();
        other["sha256"] = json!("0".repeat(64));
        assert_eq!(adapter(&other), None);
    }
}

#[test]
fn client_format_failures_leave_files_untouched() {
    for (kind, text) in [
        (Adapter::OpenCodeReview, r#"{/* note */"effort":"high"}"#),
        (Adapter::OpenCodeReview, r#"{"effort":"high",}"#),
        (Adapter::OpenCodeReview, "\u{feff}{}"),
        (Adapter::Type4me, "{// note\n}"),
        (Adapter::Type4me, r#"{"model": /* note */ "old"}"#),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let h = tmp.path();
        let file = kind.config(h).unwrap();
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, text).unwrap();
        for action in [Action::Preview(target()), Action::Connect(target())] {
            assert!(apply(kind, action, h).is_err());
            assert_eq!(fs::read_to_string(&file).unwrap(), text);
            assert!(
                !h.join(format!(".magpie-rust-{}.restore.json", kind.package().id))
                    .exists()
            );
        }
    }
}

#[test]
fn comments_inside_strings_are_data_and_not_client_syntax() {
    for kind in [Adapter::OpenCodeReview, Adapter::Type4me] {
        let original = r#"{"url":"https://example.com/path","text":"/* note */"}"#;
        assert!(kind.check_format(original).is_ok());
    }
    assert!(
        Adapter::Type4me
            .check_format("\u{feff}{\"model\":\"prev\",}")
            .is_ok()
    );
}
