use super::*;

fn bind(kind: Adapter, h: &Path, action: Action, rows: &[Value]) -> Result<Value, String> {
    apply_at(kind, action, h, &kind.config_in(h, None)?, rows, || None)
}
fn target(model: &str, addr: &str) -> Target {
    Target {
        model: Some(model.into()),
        listen: Some(addr.parse().unwrap()),
    }
}
const ADDR: &str = "127.0.0.1:4329";
fn row(id: &str) -> Value {
    json!({"id": id, "object": "model", "owned_by": "demo", "display_name": format!("{id} (demo)"),
           "context_window": 131072, "max_output_tokens": 8192,
           "modalities": {"input": ["text", "image"]}, "reasoning_levels": ["high", "low"]})
}
fn kilo_cfg(h: &Path) -> PathBuf {
    h.join(".config/kilo/kilo.jsonc")
}
fn wave_cfg(h: &Path) -> PathBuf {
    h.join(".config/waveterm/waveai.json")
}
fn doc(path: &Path) -> Value {
    crate::mcp_client::jsonc::parse_value(&fs::read_to_string(path).unwrap()).unwrap()
}

/// Kilo's file with a comment, another provider, MCP servers and a trailing comma.
const KILO_USER: &str = "{\n  // my settings\n  \"$schema\": \"https://app.kilo.ai/config.json\",\n  \"provider\": {\n    \"other\": {\"options\": {\"apiKey\": \"TEST_PRIVATE\"}},\n  },\n  \"mcp\": {\"fs\": {\"type\": \"local\", \"command\": [\"x\"]}},\n  \"model\": \"other/fast\",\n}\n";

#[test]
fn kilo_writes_the_original_provider_in_order_and_restores_byte_for_byte() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let rows = [row("demo/b"), row("demo/a")];
    fs::create_dir_all(kilo_cfg(h).parent().unwrap()).unwrap();
    fs::write(kilo_cfg(h), KILO_USER).unwrap();
    let preview = bind(
        Adapter::Kilo,
        h,
        Action::Preview(target("demo/a", ADDR)),
        &rows,
    )
    .unwrap();
    assert_eq!(preview["state"], "preview");
    assert_eq!(preview["model"], "magpie/demo/a");
    assert_eq!(preview["models"], 2);
    assert!(!preview.to_string().contains("TEST_PRIVATE"));
    assert_eq!(fs::read_to_string(kilo_cfg(h)).unwrap(), KILO_USER);
    // A model the gateway does not offer Kilo is refused.
    assert!(
        bind(
            Adapter::Kilo,
            h,
            Action::Connect(target("demo/zz", ADDR)),
            &rows
        )
        .is_err()
    );
    bind(
        Adapter::Kilo,
        h,
        Action::Connect(target("demo/a", ADDR)),
        &rows,
    )
    .unwrap();
    let text = fs::read_to_string(kilo_cfg(h)).unwrap();
    assert!(text.contains("// my settings"));
    // The original's member order: catalog order, then weakest level first.
    let b = text.find("\"demo/b\"").unwrap();
    let a = text.find("\"demo/a\": {").unwrap();
    assert!(b < a, "{text}");
    let low = text.find("\"low\"").unwrap();
    assert!(low < text.find("\"high\"").unwrap());
    assert!(text.find("\"name\": \"magpie\"").unwrap() < text.find("\"npm\"").unwrap());
    let d = doc(&kilo_cfg(h));
    assert_eq!(d["model"], "magpie/demo/a");
    assert_eq!(d["provider"]["other"]["options"]["apiKey"], "TEST_PRIVATE");
    assert_eq!(
        d["provider"]["magpie"]["options"],
        json!({"baseURL": "http://127.0.0.1:4329/agent/kilo/v1", "apiKey": "magpie-kilo"})
    );
    assert_eq!(
        d["provider"]["magpie"]["models"]["demo/a"],
        json!({"name": "demo/a (demo)", "tool_call": true, "attachment": true,
               "modalities": {"input": ["text", "image"], "output": ["text"]},
               "limit": {"context": 131072, "output": 8192},
               "variants": {"low": {"reasoningEffort": "low"}, "high": {"reasoningEffort": "high"}}})
    );
    let again = bind(
        Adapter::Kilo,
        h,
        Action::Connect(target("demo/a", ADDR)),
        &rows,
    )
    .unwrap();
    assert_eq!(again["changed"], false);
    let status = bind(Adapter::Kilo, h, Action::Status, &rows).unwrap();
    assert_eq!(status["state"], "configured");
    assert_eq!(status["model"], "demo/a");
    bind(Adapter::Kilo, h, Action::Disconnect, &[]).unwrap();
    assert_eq!(fs::read_to_string(kilo_cfg(h)).unwrap(), KILO_USER);
    assert!(!h.join(".magpie-rust-kilo.restore.json").exists());
}

#[test]
fn kilo_refreshes_in_place_keeps_later_edits_and_stops_on_drift() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    bind(
        Adapter::Kilo,
        h,
        Action::Connect(target("demo/a", ADDR)),
        &[row("demo/a")],
    )
    .unwrap();
    // A later user setting, then a catalog and port change.
    let later = fs::read_to_string(kilo_cfg(h)).unwrap().replacen(
        '{',
        "{\n  // added later\n  \"theme\": \"dark\",",
        1,
    );
    fs::write(kilo_cfg(h), &later).unwrap();
    let rows = [row("demo/a"), row("demo/c")];
    let stale = bind(Adapter::Kilo, h, Action::Status, &rows).unwrap();
    assert_eq!(stale["state"], "stale");
    assert_eq!(fs::read_to_string(kilo_cfg(h)).unwrap(), later);
    let r = bind(
        Adapter::Kilo,
        h,
        Action::Connect(target("demo/c", "127.0.0.1:4330")),
        &rows,
    )
    .unwrap();
    assert_eq!(r["changed"], true);
    let d = doc(&kilo_cfg(h));
    assert_eq!(d["model"], "magpie/demo/c");
    assert_eq!(d["theme"], "dark");
    assert_eq!(
        d["provider"]["magpie"]["models"].as_object().unwrap().len(),
        2
    );
    assert_eq!(
        d["provider"]["magpie"]["options"]["baseURL"],
        "http://127.0.0.1:4330/agent/kilo/v1"
    );
    // Kilo picking its own model is drift: nothing is overwritten.
    let picked = fs::read_to_string(kilo_cfg(h))
        .unwrap()
        .replace("\"magpie/demo/c\"", "\"other/fast\"");
    fs::write(kilo_cfg(h), &picked).unwrap();
    assert_eq!(
        bind(Adapter::Kilo, h, Action::Status, &rows).unwrap()["state"],
        "conflict"
    );
    assert!(bind(Adapter::Kilo, h, Action::Disconnect, &[]).is_err());
    assert!(
        bind(
            Adapter::Kilo,
            h,
            Action::Connect(target("demo/a", ADDR)),
            &rows
        )
        .is_err()
    );
    assert_eq!(fs::read_to_string(kilo_cfg(h)).unwrap(), picked);
    // Putting the pick back allows disconnect, which keeps the later setting.
    fs::write(
        kilo_cfg(h),
        picked.replace("\"other/fast\"", "\"magpie/demo/c\""),
    )
    .unwrap();
    bind(Adapter::Kilo, h, Action::Disconnect, &[]).unwrap();
    assert_eq!(
        fs::read_to_string(kilo_cfg(h)).unwrap(),
        "{\n  // added later\n  \"theme\": \"dark\"\n}\n"
    );
}

#[test]
fn kilo_never_claims_an_existing_magpie_provider() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    fs::create_dir_all(kilo_cfg(h).parent().unwrap()).unwrap();
    let mine = "{\"provider\": {\"magpie\": {\"options\": {\"apiKey\": \"TEST_PRIVATE\"}}}}";
    fs::write(kilo_cfg(h), mine).unwrap();
    let err = bind(
        Adapter::Kilo,
        h,
        Action::Connect(target("demo/a", ADDR)),
        &[row("demo/a")],
    )
    .unwrap_err();
    assert!(err.contains("already has a provider named magpie"), "{err}");
    assert!(!err.contains("TEST_PRIVATE"));
    assert_eq!(fs::read_to_string(kilo_cfg(h)).unwrap(), mine);
    assert!(!h.join(".magpie-rust-kilo.restore.json").exists());
}

/// Wave's file with another mode.
const WAVE_USER: &str = "{\n    \"local-llama\": {\n        \"display:name\": \"Llama\",\n        \"ai:apitoken\": \"TEST_PRIVATE\"\n    }\n}\n";

#[test]
fn wave_writes_one_mode_and_removes_it_entirely() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let rows = [row("demo/a")];
    // A new file is created and removed again.
    bind(
        Adapter::Wave,
        h,
        Action::Connect(target("demo/a", ADDR)),
        &rows,
    )
    .unwrap();
    let text = fs::read_to_string(wave_cfg(h)).unwrap();
    assert!(text.find("display:name").unwrap() < text.find("ai:model").unwrap());
    assert_eq!(
        doc(&wave_cfg(h))["magpie"],
        json!({"display:name": "Magpie · demo/a (demo)", "display:order": 1, "display:icon": "crow",
               "ai:model": "demo/a", "ai:endpoint": "http://127.0.0.1:4329/agent/wave/v1/chat/completions",
               "ai:apitype": "openai-chat", "ai:apitoken": "magpie-wave",
               "ai:capabilities": ["tools", "images"], "ai:thinkinglevel": "high"})
    );
    bind(Adapter::Wave, h, Action::Disconnect, &[]).unwrap();
    assert!(!wave_cfg(h).exists());
    // Another mode stays, and an unchanged file returns byte for byte.
    fs::create_dir_all(wave_cfg(h).parent().unwrap()).unwrap();
    fs::write(wave_cfg(h), WAVE_USER).unwrap();
    let preview = bind(
        Adapter::Wave,
        h,
        Action::Preview(target("demo/a", ADDR)),
        &rows,
    )
    .unwrap();
    assert!(!preview.to_string().contains("TEST_PRIVATE"));
    assert!(
        bind(
            Adapter::Wave,
            h,
            Action::Connect(target("demo/none", ADDR)),
            &rows
        )
        .is_err()
    );
    bind(
        Adapter::Wave,
        h,
        Action::Connect(target("demo/a", ADDR)),
        &rows,
    )
    .unwrap();
    let wired = fs::read_to_string(wave_cfg(h)).unwrap();
    assert!(
        wired.contains("\n    \"magpie\": {\n        \"display:name\""),
        "{wired}"
    );
    assert_eq!(
        bind(Adapter::Wave, h, Action::Status, &rows).unwrap()["state"],
        "configured"
    );
    bind(Adapter::Wave, h, Action::Disconnect, &[]).unwrap();
    assert_eq!(fs::read_to_string(wave_cfg(h)).unwrap(), WAVE_USER);
}

#[test]
fn wave_refresh_switch_and_drift() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    fs::create_dir_all(wave_cfg(h).parent().unwrap()).unwrap();
    fs::write(wave_cfg(h), WAVE_USER).unwrap();
    let rows = [row("demo/a"), row("demo/b")];
    bind(
        Adapter::Wave,
        h,
        Action::Connect(target("demo/a", ADDR)),
        &rows,
    )
    .unwrap();
    // Model details change in the gateway: stale until connect.
    let mut plain = row("demo/a");
    plain["modalities"] = json!({"input": ["text"]});
    let status = bind(Adapter::Wave, h, Action::Status, &[plain.clone()]).unwrap();
    assert_eq!(status["state"], "stale");
    // The model leaves the catalog.
    let gone = bind(Adapter::Wave, h, Action::Status, &[row("demo/b")]).unwrap();
    assert_eq!(gone["model_missing"], true);
    // Switching the model replaces the mode in place.
    bind(
        Adapter::Wave,
        h,
        Action::Connect(target("demo/b", ADDR)),
        &rows,
    )
    .unwrap();
    let d = doc(&wave_cfg(h));
    assert_eq!(d["magpie"]["ai:model"], "demo/b");
    assert_eq!(d["local-llama"]["ai:apitoken"], "TEST_PRIVATE");
    // A hand edit inside the mode stops refresh and disconnect.
    let edited = fs::read_to_string(wave_cfg(h))
        .unwrap()
        .replace("\"display:icon\": \"crow\"", "\"display:icon\": \"dove\"");
    fs::write(wave_cfg(h), &edited).unwrap();
    assert_eq!(
        bind(Adapter::Wave, h, Action::Status, &rows).unwrap()["state"],
        "conflict"
    );
    assert!(bind(Adapter::Wave, h, Action::Disconnect, &[]).is_err());
    assert!(
        bind(
            Adapter::Wave,
            h,
            Action::Connect(target("demo/a", ADDR)),
            &rows
        )
        .is_err()
    );
    assert_eq!(fs::read_to_string(wave_cfg(h)).unwrap(), edited);
}

#[test]
fn wave_refuses_jsonc_and_an_existing_mode() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    fs::create_dir_all(wave_cfg(h).parent().unwrap()).unwrap();
    let rows = [row("demo/a")];
    for text in [
        "{\n  // note\n  \"x\": {}\n}\n",
        "{\"x\": {},}\n",
        "\u{feff}{}\n",
        "{\"magpie\": {\"display:name\": \"mine\"}}",
        "{\"magpie\": 1}",
    ] {
        fs::write(wave_cfg(h), text).unwrap();
        assert!(
            bind(
                Adapter::Wave,
                h,
                Action::Connect(target("demo/a", ADDR)),
                &rows
            )
            .is_err(),
            "{text:?}"
        );
        assert_eq!(fs::read_to_string(wave_cfg(h)).unwrap(), text);
    }
    assert!(!h.join(".magpie-rust-wave.restore.json").exists());
}

#[test]
fn reformatted_files_still_restore() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let rows = [row("demo/a")];
    fs::create_dir_all(wave_cfg(h).parent().unwrap()).unwrap();
    fs::write(wave_cfg(h), WAVE_USER).unwrap();
    bind(
        Adapter::Wave,
        h,
        Action::Connect(target("demo/a", ADDR)),
        &rows,
    )
    .unwrap();
    // A tool rewrites the file compactly with the same data and adds a mode.
    let mut d = doc(&wave_cfg(h));
    d["later"] = json!({"display:name": "Later"});
    fs::write(wave_cfg(h), serde_json::to_string(&d).unwrap()).unwrap();
    assert_eq!(
        bind(Adapter::Wave, h, Action::Status, &rows).unwrap()["state"],
        "configured"
    );
    bind(Adapter::Wave, h, Action::Disconnect, &[]).unwrap();
    let left = doc(&wave_cfg(h));
    assert!(left.get("magpie").is_none());
    assert_eq!(left["later"]["display:name"], "Later");
    assert_eq!(left["local-llama"]["ai:apitoken"], "TEST_PRIVATE");
}
