//! `reset` also undoes the agent routes client bindings wrote, and only
//! those. Synthetic temporary homes only; the provider key is a placeholder.
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

struct Home {
    _dir: tempfile::TempDir,
    path: PathBuf,
}

impl Home {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_owned();
        for d in [".claude", ".codex"] {
            fs::create_dir_all(path.join(d)).unwrap();
        }
        fs::write(
            path.join(".claude/settings.json"),
            "{\"env\": {\"ANTHROPIC_BASE_URL\": \"https://relay.example.invalid\"}}\n",
        )
        .unwrap();
        fs::write(path.join(".codex/config.toml"), "model = \"o3\"\n").unwrap();
        let home = Self { _dir: dir, path };
        home.ok(&[
            "provider",
            "add",
            "demo",
            "--base-url",
            "http://127.0.0.1:9",
            "--api-key",
            "TEST_PRIVATE",
            "--models",
            "old,new,third,gpt",
        ]);
        home
    }
    fn run(&self, args: &[&str]) -> Output {
        self.run_at(args, None)
    }
    fn run_at(&self, args: &[&str], listen: Option<&str>) -> Output {
        // The optional executable permits isolated runs when other Cargo builds
        // share the same target directory and replace the top-level binary.
        let bin = std::env::var_os("MAGPIE_RUST_TEST_BIN")
            .unwrap_or_else(|| env!("CARGO_BIN_EXE_magpie-rust").into());
        let mut cmd = Command::new(bin);
        cmd.env_clear();
        // Windows needs these to start a process; they hold no user settings.
        for key in ["SystemRoot", "windir", "SystemDrive"] {
            if let Some(v) = std::env::var_os(key) {
                cmd.env(key, v);
            }
        }
        if let Some(addr) = listen {
            cmd.env("MAGPIE_RUST_LISTEN", addr);
        }
        let out = cmd
            .env("HOME", &self.path)
            .env("USERPROFILE", &self.path)
            .env("APPDATA", self.path.join("AppData/Roaming"))
            .env("LOCALAPPDATA", self.path.join("AppData/Local"))
            .env("TMPDIR", &self.path)
            .env("PATH", &self.path)
            .env("MAGPIE_RUST_NO_UPDATE_CHECK", "1")
            .arg("--home")
            .arg(&self.path)
            .args(args)
            .output()
            .unwrap();
        for bytes in [&out.stdout, &out.stderr] {
            assert!(!String::from_utf8_lossy(bytes).contains("TEST_PRIVATE"));
        }
        out
    }
    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }
    fn fails(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(!out.status.success(), "{args:?} succeeded");
        String::from_utf8(out.stderr).unwrap()
    }
    fn registry(&self) -> PathBuf {
        self.path.join(".config/magpie-rust/magpie.json")
    }
    fn doc(&self) -> Value {
        serde_json::from_slice(&fs::read(self.registry()).unwrap()).unwrap()
    }
    fn routes(&self) -> BTreeMap<String, String> {
        serde_json::from_value(self.doc()["agent_routes"].clone()).unwrap_or_default()
    }
    fn marker(&self) -> PathBuf {
        self.path.join(".claude/settings.json.magpie-rust.json")
    }
    /// Every file in the home except locks.
    fn snapshot(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        fn walk(dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
            for e in fs::read_dir(dir).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_none_or(|x| x != "lock") {
                    out.insert(p.clone(), fs::read(&p).unwrap());
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(&self.path, &mut out);
        out
    }
}

fn routes(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(a, t)| ((*a).to_owned(), (*t).to_owned()))
        .collect()
}

#[test]
fn reset_puts_back_or_removes_the_routes_bindings_wrote() {
    let h = Home::new();
    h.ok(&["claude", "demo/old", "--no-wire"]); // existed before the takeover
    h.ok(&["opencode", "demo/third", "--no-wire"]); // never wired, not ours
    h.ok(&["claude", "demo/new"]);
    h.ok(&["codex", "demo/gpt"]);
    assert_eq!(
        h.routes(),
        routes(&[
            ("claude", "demo/new"),
            ("codex", "demo/gpt"),
            ("opencode", "demo/third")
        ])
    );
    // The preview reports the routes and writes nothing.
    let before = h.snapshot();
    let preview: Value = serde_json::from_str(&h.ok(&["reset", "--dry-run", "--json"])).unwrap();
    assert_eq!(preview["would_restore_routes"], json!(["claude", "codex"]));
    assert_eq!(h.snapshot(), before);
    let out: Value = serde_json::from_str(&h.ok(&["reset", "--json"])).unwrap();
    assert_eq!(out["routes_restored"], json!(["claude", "codex"]));
    assert_eq!(
        h.routes(),
        routes(&[("claude", "demo/old"), ("opencode", "demo/third")])
    );
    // A second reset changes nothing.
    let after = h.snapshot();
    h.ok(&["reset"]);
    assert_eq!(h.snapshot(), after);
}

#[test]
fn a_repeated_binding_keeps_the_route_from_before_the_first() {
    let h = Home::new();
    h.ok(&["claude", "demo/old", "--no-wire"]);
    h.ok(&["claude", "demo/new"]);
    h.ok(&["claude", "demo/third"]);
    let marker: Value = serde_json::from_slice(&fs::read(h.marker()).unwrap()).unwrap();
    assert_eq!(
        marker["route"],
        json!({"before": "demo/old", "wrote": "demo/third"})
    );
    h.ok(&["reset", "claude"]);
    assert_eq!(h.routes(), routes(&[("claude", "demo/old")]));
}

#[test]
fn a_partial_reset_touches_only_the_reset_client() {
    let h = Home::new();
    h.ok(&["claude", "demo/new"]);
    h.ok(&["codex", "demo/gpt"]);
    h.ok(&["reset", "codex"]);
    assert_eq!(h.routes(), routes(&[("claude", "demo/new")]));
    h.ok(&["reset", "claude"]);
    assert!(h.routes().is_empty());
}

#[test]
fn a_route_changed_since_binding_stops_the_whole_reset() {
    let h = Home::new();
    h.ok(&["claude", "demo/new"]);
    h.ok(&["codex", "demo/gpt"]);
    h.ok(&["codex", "demo/third", "--no-wire"]); // later, by hand
    let before = h.snapshot();
    for args in [&["reset", "--dry-run"][..], &["reset"], &["reset", "codex"]] {
        let err = h.fails(args);
        assert!(err.contains("route for codex changed"), "{err}");
        assert_eq!(h.snapshot(), before, "{args:?}");
    }
    // The other client alone still resets.
    h.ok(&["reset", "claude"]);
    assert_eq!(h.routes(), routes(&[("codex", "demo/third")]));
}

#[test]
fn a_marker_without_a_route_record_leaves_the_route() {
    let h = Home::new();
    h.ok(&["claude", "demo/new"]);
    let mut marker: Value = serde_json::from_slice(&fs::read(h.marker()).unwrap()).unwrap();
    marker.as_object_mut().unwrap().remove("route");
    fs::write(h.marker(), serde_json::to_vec(&marker).unwrap()).unwrap();
    assert!(
        h.ok(&["reset", "--dry-run"])
            .contains("no saved route history")
    );
    assert!(h.ok(&["reset"]).contains("no saved route history"));
    assert_eq!(h.routes(), routes(&[("claude", "demo/new")]));
    assert!(!h.marker().exists());
}

#[test]
fn a_damaged_route_record_is_refused_without_writing() {
    for damage in [
        json!({"wrote": "demo/new"}),
        json!({"before": 7, "wrote": "demo/new"}),
        json!({"before": null}),
        json!({"before": null, "wrote": "demo/new", "extra": 1}),
        json!("demo/old"),
    ] {
        let h = Home::new();
        h.ok(&["claude", "demo/new"]);
        let mut marker: Value = serde_json::from_slice(&fs::read(h.marker()).unwrap()).unwrap();
        marker["route"] = damage.clone();
        fs::write(h.marker(), serde_json::to_vec(&marker).unwrap()).unwrap();
        let before = h.snapshot();
        for args in [&["reset", "--dry-run"][..], &["reset"]] {
            let err = h.fails(args);
            assert!(err.contains("recorded gateway route"), "{damage}: {err}");
            assert_eq!(h.snapshot(), before, "{damage}");
        }
    }
}

#[test]
fn reset_changes_only_agent_routes_in_the_registry() {
    let h = Home::new();
    h.ok(&["claude", "demo/old", "--no-wire"]);
    h.ok(&["save", "original"]);
    h.ok(&["claude", "demo/new"]);
    // Fields this version does not know and numbers serde_json cannot keep.
    let text = fs::read_to_string(h.registry()).unwrap();
    let text = text.replacen(
        '{',
        "{\n  \"future_field\": {\"n\": 123456789012345678901234567891},",
        1,
    );
    fs::write(h.registry(), &text).unwrap();
    let profiles = h.doc()["profiles"].clone();
    let providers = h.doc()["providers"].clone();
    h.ok(&["reset"]);
    let after = fs::read_to_string(h.registry()).unwrap();
    assert!(after.contains("123456789012345678901234567891"), "{after}");
    assert_eq!(h.doc()["profiles"], profiles);
    assert_eq!(h.doc()["providers"], providers);
    assert_eq!(h.routes(), routes(&[("claude", "demo/old")]));
}

#[cfg(unix)]
#[test]
fn a_registry_write_failure_rolls_the_client_files_back() {
    use std::os::unix::fs::PermissionsExt;
    let h = Home::new();
    h.ok(&["claude", "demo/new"]);
    let before = h.snapshot();
    let dir = h.registry().parent().unwrap().to_owned();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
    let out = h.run(&["reset"]);
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    if out.status.success() {
        // Running as a user that can write anyway (e.g. root): nothing to check.
        return;
    }
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("put back"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(h.snapshot(), before);
    h.ok(&["reset"]);
    assert!(h.routes().is_empty());
}

#[test]
fn concurrent_resets_agree() {
    let h = Home::new();
    h.ok(&["claude", "demo/old", "--no-wire"]);
    h.ok(&["claude", "demo/new"]);
    h.ok(&["codex", "demo/gpt"]);
    std::thread::scope(|s| {
        let runs: Vec<_> = (0..6).map(|_| s.spawn(|| h.run(&["reset"]))).collect();
        for r in runs {
            let out = r.join().unwrap();
            assert!(
                out.status.success(),
                "{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    });
    assert_eq!(h.routes(), routes(&[("claude", "demo/old")]));
}

#[test]
fn profile_use_records_the_routes_it_replaced() {
    let h = Home::new();
    h.ok(&["claude", "demo/old", "--no-wire"]);
    h.ok(&["save", "original"]);
    h.ok(&[
        "save",
        "fast",
        "--route",
        "claude=demo/new",
        "--route",
        "codex=demo/gpt",
    ]);
    h.ok(&["profile", "use", "fast"]);
    assert_eq!(
        h.routes(),
        routes(&[("claude", "demo/new"), ("codex", "demo/gpt")])
    );
    h.ok(&["reset"]);
    assert_eq!(h.routes(), routes(&[("claude", "demo/old")]));
    // Saved profiles are left alone.
    assert_eq!(
        h.doc()["profiles"]["fast"]["agent_routes"],
        json!({"claude": "demo/new", "codex": "demo/gpt"})
    );
}

const OLD_LISTEN: &str = "127.0.0.1:39181";
const NEW_LISTEN: &str = "127.0.0.1:39182";

fn bind_at(h: &Home, agent: &str, model: &str, addr: &str) {
    let out = h.run_at(&[agent, model], Some(addr));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn move_args() -> [&'static str; 6] {
    ["rewire", "--from", OLD_LISTEN, "--to", NEW_LISTEN, "--json"]
}

#[test]
fn rewire_preview_and_move_preserve_routes_backups_and_user_edits() {
    let h = Home::new();
    let codex = h.path.join(".codex/config.toml");
    let custom = b"# personal provider\nmodel_provider = 'personal'\n[model_providers.personal]\nname = 'Personal'\nbase_url = 'http://127.0.0.1:1/v1'\nwire_api = 'responses'\n";
    fs::write(&codex, custom).unwrap();
    let config = h.path.join(".claude/settings.json");
    let opencode = h.path.join(".config/opencode/opencode.jsonc");
    fs::create_dir_all(opencode.parent().unwrap()).unwrap();
    fs::write(
        &opencode,
        b"{\n  // user note\n  \"theme\": \"system\",\n}\n",
    )
    .unwrap();
    let gemini = h.path.join(".gemini/.env");
    fs::create_dir_all(gemini.parent().unwrap()).unwrap();
    fs::write(&gemini, b"# personal\nUSER_VALUE=yes\n").unwrap();
    h.ok(&["claude", "demo/old", "--no-wire"]);
    bind_at(&h, "claude", "demo/new", OLD_LISTEN);
    bind_at(&h, "codex", "demo/gpt", OLD_LISTEN);
    bind_at(&h, "opencode", "demo/third", OLD_LISTEN);
    bind_at(&h, "gemini", "demo/old", OLD_LISTEN);
    let profile = codex.with_file_name("magpie-rust.config.toml");
    let mut doc: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
    doc["userNote"] = json!(format!("http://{OLD_LISTEN}"));
    fs::write(&config, serde_json::to_vec(&doc).unwrap()).unwrap();
    let mut env = fs::read(&gemini).unwrap();
    env.extend_from_slice(b"# added while connected\nOTHER=kept\n");
    fs::write(&gemini, env).unwrap();
    let before = h.snapshot();
    let mut preview = move_args().to_vec();
    preview.push("--dry-run");
    let data: Value = serde_json::from_str(&h.ok(&preview)).unwrap();
    assert_eq!(
        data["clients"],
        json!([
            "claude",
            "codex-profile",
            "opencode",
            "gemini",
            "gemini-env"
        ])
    );
    assert_eq!(h.snapshot(), before);
    let moved: Value = serde_json::from_str(&h.ok(&move_args())).unwrap();
    assert_eq!(moved["clients"], data["clients"]);
    assert_eq!(fs::read(&codex).unwrap(), custom);
    assert!(fs::read_to_string(&profile).unwrap().contains(NEW_LISTEN));
    assert!(fs::read_to_string(&opencode).unwrap().contains(NEW_LISTEN));
    assert!(fs::read_to_string(&gemini).unwrap().contains(NEW_LISTEN));
    assert!(fs::read_to_string(&gemini).unwrap().contains("OTHER=kept"));
    let doc: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
    assert_eq!(
        doc["env"]["ANTHROPIC_BASE_URL"],
        format!("http://{NEW_LISTEN}")
    );
    assert_eq!(doc["env"]["ANTHROPIC_MODEL"], "demo/new");
    assert_eq!(doc["userNote"], format!("http://{OLD_LISTEN}"));
    for (path, bytes) in before {
        if path.ends_with("magpie.json") || path.to_string_lossy().ends_with(".magpie-rust.bak") {
            assert_eq!(fs::read(path).unwrap(), bytes);
        }
    }
    let after = h.snapshot();
    let repeated: Value = serde_json::from_str(&h.ok(&move_args())).unwrap();
    assert_eq!(repeated["clients"], json!([]));
    assert_eq!(h.snapshot(), after);
    h.ok(&["reset"]);
    assert_eq!(h.routes(), routes(&[("claude", "demo/old")]));
    assert_eq!(fs::read(&codex).unwrap(), custom);
    assert!(!profile.exists());
    let doc: Value = serde_json::from_slice(&fs::read(&config).unwrap()).unwrap();
    assert_eq!(doc["userNote"], format!("http://{OLD_LISTEN}"));
    assert_eq!(
        doc["env"]["ANTHROPIC_BASE_URL"],
        "https://relay.example.invalid"
    );
    assert!(fs::read_to_string(&gemini).unwrap().contains("OTHER=kept"));
    assert!(!fs::read_to_string(&gemini).unwrap().contains(NEW_LISTEN));
}

#[test]
fn rewire_conflicts_leave_every_binding_and_registry_unchanged() {
    let h = Home::new();
    bind_at(&h, "claude", "demo/new", OLD_LISTEN);
    bind_at(&h, "codex", "demo/gpt", OLD_LISTEN);
    let codex = h.path.join(".codex/config.toml");
    let original = fs::read(&codex).unwrap();
    let changed = String::from_utf8(original.clone())
        .unwrap()
        .replace(OLD_LISTEN, "127.0.0.1:1");
    fs::write(&codex, changed).unwrap();
    let before = h.snapshot();
    assert!(!h.run(&move_args()).status.success());
    assert_eq!(h.snapshot(), before);
    fs::write(&codex, original).unwrap();
    h.ok(&["codex", "demo/third", "--no-wire"]);
    let before = h.snapshot();
    assert!(!h.run(&move_args()).status.success());
    assert_eq!(h.snapshot(), before);
}

#[test]
fn rewire_only_matches_this_registry_and_exact_old_address() {
    let h = Home::new();
    bind_at(&h, "claude", "demo/new", OLD_LISTEN);
    bind_at(&h, "codex", "demo/gpt", OLD_LISTEN);
    bind_at(&h, "opencode", "demo/third", "127.0.0.1:39183");
    let codex = h.path.join(".codex/config.toml.magpie-rust.json");
    let other = Home::new();
    bind_at(&other, "codex", "demo/gpt", OLD_LISTEN);
    let foreign: Value = serde_json::from_slice(
        &fs::read(other.path.join(".codex/config.toml.magpie-rust.json")).unwrap(),
    )
    .unwrap();
    let mut marker: Value = serde_json::from_slice(&fs::read(&codex).unwrap()).unwrap();
    marker["registry_owner"] = foreign["registry_owner"].clone();
    fs::write(&codex, serde_json::to_vec(&marker).unwrap()).unwrap();
    let before = h.snapshot();
    let data: Value = serde_json::from_str(&h.ok(&move_args())).unwrap();
    assert_eq!(data["clients"], json!(["claude"]));
    assert_eq!(data["skipped"], json!(["codex", "opencode"]));
    for (path, bytes) in before {
        if !path.starts_with(h.path.join(".claude")) {
            assert_eq!(fs::read(path).unwrap(), bytes);
        }
    }
}

#[test]
fn rewire_legacy_requires_explicit_ownership_confirmation_and_matching_route() {
    let h = Home::new();
    bind_at(&h, "claude", "demo/new", OLD_LISTEN);
    let mut marker: Value = serde_json::from_slice(&fs::read(h.marker()).unwrap()).unwrap();
    marker.as_object_mut().unwrap().remove("registry_owner");
    fs::write(h.marker(), serde_json::to_vec(&marker).unwrap()).unwrap();
    let before = h.snapshot();
    assert!(h.fails(&move_args()).contains("--adopt-legacy"));
    assert_eq!(h.snapshot(), before);
    let mut adopt = move_args().to_vec();
    adopt.push("--adopt-legacy");
    assert!(h.run(&adopt).status.success());
    let moved: Value = serde_json::from_slice(&fs::read(h.marker()).unwrap()).unwrap();
    assert_eq!(moved["listen"], NEW_LISTEN);
    assert!(moved["registry_owner"].is_string());
    assert_eq!(moved["route"], marker["route"]);
    h.ok(&["reset"]);
    assert!(h.routes().is_empty());
}

#[cfg(unix)]
#[test]
fn rewire_readonly_marker_preflight_leaves_other_bindings_unchanged() {
    use std::os::unix::fs::PermissionsExt;
    let h = Home::new();
    bind_at(&h, "claude", "demo/new", OLD_LISTEN);
    bind_at(&h, "codex", "demo/gpt", OLD_LISTEN);
    let marker = h.path.join(".codex/config.toml.magpie-rust.json");
    let mode = fs::metadata(&marker).unwrap().permissions();
    fs::set_permissions(&marker, fs::Permissions::from_mode(0o400)).unwrap();
    let before = h.snapshot();
    let out = h.run(&move_args());
    fs::set_permissions(&marker, mode).unwrap();
    assert!(!out.status.success());
    assert_eq!(h.snapshot(), before);
}

#[test]
fn rewire_keeps_edits_to_normal_codex_toml_and_opencode_jsonc() {
    let h = Home::new();
    bind_at(&h, "codex", "demo/gpt", OLD_LISTEN);
    let codex = h.path.join(".codex/config.toml");
    let text = fs::read_to_string(&codex).unwrap();
    let text = text.replacen(
        "# Magpie-Rust managed endpoint\n",
        "# Magpie-Rust managed endpoint\n# later user comment\n",
        1,
    );
    fs::write(&codex, text.as_bytes()).unwrap();
    let opencode = h.path.join(".config/opencode/opencode.jsonc");
    fs::create_dir_all(opencode.parent().unwrap()).unwrap();
    fs::write(
        &opencode,
        b"{\n  // user note\n  \"theme\": \"system\",\n}\n",
    )
    .unwrap();
    bind_at(&h, "opencode", "demo/third", OLD_LISTEN);
    let raw = fs::read_to_string(&opencode).unwrap();
    let raw = raw.replacen("// user note", "// user note\n  // later comment", 1);
    fs::write(&opencode, raw.as_bytes()).unwrap();
    h.ok(&move_args());
    assert_eq!(
        fs::read_to_string(&codex).unwrap(),
        text.replace(OLD_LISTEN, NEW_LISTEN)
    );
    assert_eq!(
        fs::read_to_string(&opencode).unwrap(),
        raw.replace(OLD_LISTEN, NEW_LISTEN)
    );
    h.ok(&["reset"]);
    assert!(
        fs::read_to_string(codex)
            .unwrap()
            .contains("# later user comment")
    );
    assert!(
        fs::read_to_string(opencode)
            .unwrap()
            .contains("// later comment")
    );
}

#[test]
fn rewire_moves_both_workbuddy_catalogs_with_preview_and_preserves_custom_entries() {
    let h = Home::new();
    let workbuddy = h.path.join(".workbuddy/models.json");
    let workbuddy_ai = h.path.join(".workbuddy-ai/models.json");
    fs::create_dir_all(workbuddy.parent().unwrap()).unwrap();
    fs::create_dir_all(workbuddy_ai.parent().unwrap()).unwrap();
    fs::write(&workbuddy, r#"[{"id":"mine","url":"http://local/user"}]"#).unwrap();
    fs::write(
        &workbuddy_ai,
        r#"{"models":[{"id":"mine-ai"}],"availableModels":[]}"#,
    )
    .unwrap();
    h.ok(&["agent", "workbuddy", "connect", "--listen", OLD_LISTEN]);
    h.ok(&["agent", "workbuddy-ai", "connect", "--listen", OLD_LISTEN]);
    bind_at(&h, "claude", "demo/new", OLD_LISTEN);
    let before = h.snapshot();
    let mut preview_args = move_args().to_vec();
    preview_args.push("--dry-run");
    let preview: Value = serde_json::from_str(&h.ok(&preview_args)).unwrap();
    assert!(
        preview["clients"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "workbuddy")
    );
    assert!(
        preview["clients"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "workbuddy-ai")
    );
    assert_eq!(h.snapshot(), before);
    let moved: Value = serde_json::from_str(&h.ok(&move_args())).unwrap();
    assert!(
        moved["clients"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "claude")
    );
    for path in [&workbuddy, &workbuddy_ai] {
        let doc: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        let list = doc.as_array().or_else(|| doc["models"].as_array()).unwrap();
        assert!(
            list.iter()
                .any(|v| v["id"] == "mine" || v["id"] == "mine-ai")
        );
        assert!(
            list.iter()
                .filter_map(|v| v["url"].as_str())
                .any(|u| u.contains(NEW_LISTEN))
        );
    }
    h.ok(&["agent", "workbuddy", "disconnect"]);
    h.ok(&["agent", "workbuddy-ai", "disconnect"]);
    assert!(
        String::from_utf8(fs::read(&workbuddy).unwrap())
            .unwrap()
            .contains("mine")
    );
    assert!(
        String::from_utf8(fs::read(&workbuddy_ai).unwrap())
            .unwrap()
            .contains("mine-ai")
    );
}

#[test]
fn rewire_workbuddy_conflict_keeps_mixed_batch_unchanged() {
    let h = Home::new();
    let workbuddy = h.path.join(".workbuddy/models.json");
    fs::create_dir_all(workbuddy.parent().unwrap()).unwrap();
    fs::write(&workbuddy, "[]\n").unwrap();
    h.ok(&["agent", "workbuddy", "connect", "--listen", OLD_LISTEN]);
    bind_at(&h, "claude", "demo/new", OLD_LISTEN);
    let mut doc: Value = serde_json::from_slice(&fs::read(&workbuddy).unwrap()).unwrap();
    doc[0]["url"] = json!("http://127.0.0.1:1/changed");
    fs::write(&workbuddy, serde_json::to_vec(&doc).unwrap()).unwrap();
    let before = h.snapshot();
    assert!(!h.run(&move_args()).status.success());
    assert_eq!(h.snapshot(), before);
}

#[test]
fn rewire_workbuddy_across_address_families_preserves_late_edits() {
    let h = Home::new();
    let path = h.path.join(".workbuddy/models.json");
    let state = h.path.join(".magpie-rust-workbuddy.restore.json");
    h.ok(&["agent", "workbuddy", "connect", "--listen", OLD_LISTEN]);
    let mut live: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let custom = json!({"id":"added-later","url":"http://127.0.0.1:39181/user"});
    live.as_array_mut().unwrap().push(custom.clone());
    fs::write(&path, serde_json::to_vec(&live).unwrap()).unwrap();
    for (from, to) in [
        (OLD_LISTEN, "[::1]:39182"),
        ("[::1]:39182", "127.0.0.2:39183"),
    ] {
        let args = ["rewire", "--from", from, "--to", to, "--json"];
        let snapshot = || [fs::read(&path).unwrap(), fs::read(&state).unwrap()];
        let before = snapshot();
        let preview: Value =
            serde_json::from_str(&h.ok(&[&args[..], &["--dry-run"]].concat())).unwrap();
        assert_eq!(preview["clients"], json!(["workbuddy"]));
        assert_eq!(before, snapshot());
        h.ok(&args);
        let current: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(
            current[0]["url"],
            format!("http://{to}/agent/workbuddy/v1/chat/completions")
        );
        assert_eq!(current.as_array().unwrap().last(), Some(&custom));
    }
    h.ok(&["agent", "workbuddy", "disconnect"]);
    let remaining: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(remaining, json!([custom]));
}

#[test]
fn restoring_claude_warns_about_live_sessions_without_changing_the_original() {
    let h = Home::new();
    let file = h.path.join(".claude/settings.json");
    let original = fs::read(&file).unwrap();
    let notice = "restart the Claude Code process";
    h.ok(&["claude", "demo/new"]);
    let bound = fs::read(&file).unwrap();
    assert!(h.ok(&["reset", "claude", "--dry-run"]).contains(notice));
    assert_eq!(fs::read(&file).unwrap(), bound);
    let data: serde_json::Value =
        serde_json::from_str(&h.ok(&["reset", "claude", "--json"])).unwrap();
    assert!(
        data["client_notices"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n.as_str().unwrap().contains(notice))
    );
    assert_eq!(fs::read(&file).unwrap(), original);
    assert!(!h.ok(&["reset", "claude"]).contains(notice));
    h.ok(&["claude", "demo/new"]);
    assert!(h.ok(&["disconnect", "claude"]).contains(notice));
    assert_eq!(fs::read(&file).unwrap(), original);
}
