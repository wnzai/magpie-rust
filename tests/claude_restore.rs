//! Reset and disconnect after changes to built-in client configurations.
//! Synthetic temporary homes only; the provider key is a placeholder.
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn run(home: &Path, args: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    cmd.env_clear();
    // Windows needs these to start a process; they hold no user settings.
    for key in ["SystemRoot", "windir", "SystemDrive"] {
        if let Some(v) = std::env::var_os(key) {
            cmd.env(key, v);
        }
    }
    let out = cmd
        .env("HOME", home)
        .env("APPDATA", home.join("AppData/Roaming"))
        .env("LOCALAPPDATA", home.join("AppData/Local"))
        .env("USERPROFILE", home)
        .env("TMPDIR", home)
        .env("PATH", home)
        .arg("--home")
        .arg(home)
        .args(args)
        .output()
        .unwrap();
    for bytes in [&out.stdout, &out.stderr] {
        let text = String::from_utf8_lossy(bytes);
        assert!(!text.contains("TEST_PRIVATE"), "{args:?} leaked: {text}");
        assert!(
            !text.contains("relay.example.invalid"),
            "{args:?} leaked: {text}"
        );
        assert!(!text.contains("/opt/helper"), "{args:?} leaked: {text}");
    }
    out
}
fn ok(home: &Path, args: &[&str]) -> String {
    let out = run(home, args);
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}
fn fails(home: &Path, args: &[&str]) -> String {
    let out = run(home, args);
    assert!(!out.status.success(), "{args:?} succeeded");
    String::from_utf8(out.stderr).unwrap()
}

/// A Claude settings.json with a custom relay, model defaults, compaction,
/// permissions, a key helper and a number serde_json cannot keep.
const ORIGINAL: &str = r#"{
  "env": {
    "ANTHROPIC_BASE_URL": "https://relay.example.invalid",
    "ANTHROPIC_DEFAULT_OPUS_MODEL": "claude-opus-5-5",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL": "claude-haiku-4-5",
    "CLAUDE_AUTOCOMPACT_PCT_OVERRIDE": "80",
    "NO_PROXY": "corp.internal"
  },
  "apiKeyHelper": "/opt/helper --profile work",
  "permissions": {"allow": ["Bash(git status)"], "deny": ["Read(./.env)"]},
  "autoCompactEnabled": true,
  "cleanupPeriodDays": 123456789012345678901234567890
}
"#;

struct Home {
    _dir: tempfile::TempDir,
    path: PathBuf,
}
impl Home {
    fn settings(&self) -> PathBuf {
        self.path.join(".claude/settings.json")
    }
    fn read(&self) -> String {
        fs::read_to_string(self.settings()).unwrap()
    }
    fn json(&self) -> Value {
        serde_json::from_str(&self.read()).unwrap()
    }
    fn edit(&self, f: impl FnOnce(&mut Value)) {
        let mut v = self.json();
        f(&mut v);
        fs::write(self.settings(), serde_json::to_string_pretty(&v).unwrap()).unwrap();
    }
    fn sidecars(&self) -> usize {
        fs::read_dir(self.path.join(".claude"))
            .unwrap()
            .filter(|e| {
                e.as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .contains("magpie-rust")
            })
            .count()
    }
}

fn connected(original: Option<&str>) -> Home {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().to_owned();
    fs::create_dir_all(path.join(".claude")).unwrap();
    if let Some(text) = original {
        fs::write(path.join(".claude/settings.json"), text).unwrap();
    }
    let args = [
        "provider",
        "add",
        "demo",
        "--base-url",
        "http://127.0.0.1:9",
        "--api-key",
        "TEST_PRIVATE",
        "--models",
        "claude-opus-5-5,claude-haiku-4-5",
    ];
    ok(&path, &args);
    ok(&path, &["claude", "demo/claude-opus-5-5"]);
    let home = Home { _dir: dir, path };
    let wired = home.json();
    assert_eq!(wired["env"]["ANTHROPIC_BASE_URL"], "http://127.0.0.1:8787");
    assert!(wired.get("apiKeyHelper").is_none());
    home
}

/// The original document with the user's later changes applied.
fn original_with(f: impl FnOnce(&mut Value)) -> Value {
    let mut v: Value = serde_json::from_str(ORIGINAL).unwrap();
    f(&mut v);
    v
}

#[test]
fn an_untouched_file_comes_back_byte_for_byte() {
    let h = connected(Some(ORIGINAL));
    ok(&h.path, &["disconnect", "claude"]);
    assert_eq!(h.read(), ORIGINAL);
    assert_eq!(h.sidecars(), 0);
}

#[test]
fn later_unmanaged_changes_are_kept_and_managed_settings_come_back() {
    let h = connected(Some(ORIGINAL));
    h.edit(|v| {
        v["theme"] = json!("dark");
        v["permissions"]["allow"]
            .as_array_mut()
            .unwrap()
            .push(json!("Bash(ls)"));
        v["env"]["MY_TOOL_HOME"] = json!("/tmp/x");
    });
    ok(&h.path, &["disconnect", "claude"]);
    assert_eq!(
        h.json(),
        original_with(|v| {
            v["theme"] = json!("dark");
            v["permissions"]["allow"]
                .as_array_mut()
                .unwrap()
                .push(json!("Bash(ls)"));
            v["env"]["MY_TOOL_HOME"] = json!("/tmp/x");
        })
    );
    let text = h.read();
    // The key helper is back with its exact text; the large number survived.
    assert!(
        text.contains("\"apiKeyHelper\": \"/opt/helper --profile work\""),
        "{text}"
    );
    assert!(text.contains("123456789012345678901234567890"), "{text}");
    assert!(!text.contains("ANTHROPIC_AUTH_TOKEN") && !text.contains("127.0.0.1"));
    assert_eq!(h.sidecars(), 0);
}

#[test]
fn a_reformat_by_claude_restores_the_original_values() {
    let h = connected(Some(ORIGINAL));
    let compact: Value = h.json();
    fs::write(h.settings(), serde_json::to_string(&compact).unwrap()).unwrap();
    ok(&h.path, &["disconnect", "claude"]);
    let text = h.read();
    assert_eq!(h.json(), serde_json::from_str::<Value>(ORIGINAL).unwrap());
    assert!(text.contains("123456789012345678901234567890"), "{text}");
}

/// One way the file or its backup changed after connect.
type Change = Box<dyn Fn(&Home)>;

#[test]
fn managed_changes_bad_files_and_backup_drift_are_refused_without_writing() {
    let cases: Vec<(&str, Change)> = vec![
        (
            "env.ANTHROPIC_MODEL",
            Box::new(|h| h.edit(|v| v["env"]["ANTHROPIC_MODEL"] = json!("demo/other"))),
        ),
        (
            "env.ANTHROPIC_BASE_URL",
            Box::new(|h| {
                h.edit(|v| v["env"]["ANTHROPIC_BASE_URL"] = json!("http://127.0.0.1:9999"))
            }),
        ),
        (
            "env.NO_PROXY",
            Box::new(|h| {
                h.edit(|v| {
                    v["env"]["NO_PROXY"] =
                        json!("corp.internal,127.0.0.1,localhost,::1,more.internal")
                })
            }),
        ),
        (
            "env.ANTHROPIC_AUTH_TOKEN",
            Box::new(|h| {
                h.edit(|v| {
                    v["env"]
                        .as_object_mut()
                        .unwrap()
                        .remove("ANTHROPIC_AUTH_TOKEN");
                })
            }),
        ),
        (
            "apiKeyHelper",
            Box::new(|h| h.edit(|v| v["apiKeyHelper"] = json!("/usr/local/bin/other"))),
        ),
        (
            "structure",
            Box::new(|h| h.edit(|v| v["env"] = json!("flattened"))),
        ),
        (
            "repeated keys",
            Box::new(|h| {
                let t = h.read().replacen('{', "{\"theme\": 1, \"theme\": 2,", 1);
                fs::write(h.settings(), t).unwrap();
            }),
        ),
        (
            "plain JSON",
            Box::new(|h| {
                let t = h.read().replacen('{', "{ // note\n", 1);
                fs::write(h.settings(), t).unwrap();
            }),
        ),
        (
            "backup changed",
            Box::new(|h| {
                fs::write(h.path.join(".claude/settings.json.magpie-rust.bak"), "{}").unwrap();
                h.edit(|v| v["theme"] = json!("dark"));
            }),
        ),
        (
            "removed after connect",
            Box::new(|h| fs::remove_file(h.settings()).unwrap()),
        ),
    ];
    for (why, change) in cases {
        let h = connected(Some(ORIGINAL));
        change(&h);
        let before = fs::read(h.settings()).ok();
        let err = fails(&h.path, &["disconnect", "claude"]);
        assert!(err.contains(why), "{why}: {err}");
        assert_eq!(fs::read(h.settings()).ok(), before, "{why}");
        assert_eq!(h.sidecars(), 2, "{why}");
        // status names the conflict instead of "not connected"
        let status: Value = serde_json::from_str(&ok(&h.path, &["status", "--json"])).unwrap();
        assert_eq!(
            status["client_conflicts"]["claude"]["state"], "conflict",
            "{why}"
        );
    }
}

#[test]
fn a_marker_that_cannot_be_rebuilt_is_refused() {
    // An older or altered marker whose installed digest no longer matches.
    let h = connected(Some(ORIGINAL));
    let marker = h.path.join(".claude/settings.json.magpie-rust.json");
    let mut meta: Value = serde_json::from_slice(&fs::read(&marker).unwrap()).unwrap();
    meta["target"] = json!("demo/claude-haiku-4-5");
    meta["installed"] = json!("0".repeat(64));
    fs::write(&marker, serde_json::to_vec(&meta).unwrap()).unwrap();
    h.edit(|v| v["theme"] = json!("dark"));
    let before = h.read();
    let err = fails(&h.path, &["disconnect", "claude"]);
    assert!(
        err.contains("cannot be verified") || err.contains("backup changed"),
        "{err}"
    );
    assert_eq!(h.read(), before);
    // a marker without a target from an older version
    meta.as_object_mut().unwrap().remove("target");
    fs::write(&marker, serde_json::to_vec(&meta).unwrap()).unwrap();
    assert!(!fails(&h.path, &["disconnect", "claude"]).is_empty());
    assert_eq!(h.read(), before);
}

#[test]
fn a_file_connect_created_keeps_only_later_user_members() {
    let h = connected(None);
    h.edit(|v| v["theme"] = json!("dark"));
    ok(&h.path, &["disconnect", "claude"]);
    assert_eq!(h.json(), json!({"theme": "dark"}));
    let h = connected(None);
    let compact = h.json();
    fs::write(h.settings(), serde_json::to_string(&compact).unwrap()).unwrap();
    ok(&h.path, &["disconnect", "claude"]);
    assert!(!h.settings().exists());
    assert_eq!(h.sidecars(), 0);
}

#[test]
fn status_and_doctor_show_the_change_and_rebinding_still_refuses() {
    let h = connected(Some(ORIGINAL));
    h.edit(|v| v["theme"] = json!("dark"));
    let status: Value = serde_json::from_str(&ok(&h.path, &["status", "--json"])).unwrap();
    assert_eq!(status["clients"]["claude"], false);
    assert_eq!(status["client_conflicts"]["claude"]["state"], "modified");
    let doctor = String::from_utf8(run(&h.path, &["doctor"]).stdout).unwrap();
    assert!(
        doctor.contains("claude    modified since connect"),
        "{doctor}"
    );
    assert!(!doctor.contains("claude    not connected"), "{doctor}");
    let before = h.read();
    let err = fails(&h.path, &["claude", "demo/claude-haiku-4-5"]);
    assert!(err.contains("disconnect claude"), "{err}");
    assert_eq!(h.read(), before);
    let h = connected(Some(ORIGINAL));
    h.edit(|v| v["env"]["ANTHROPIC_MODEL"] = json!("demo/other"));
    let doctor = String::from_utf8(run(&h.path, &["doctor"]).stdout).unwrap();
    assert!(
        doctor.contains("claude    conflict since connect: env.ANTHROPIC_MODEL"),
        "{doctor}"
    );
}

#[test]
fn disconnect_all_is_all_or_nothing() {
    let wire_codex = |h: &Home| {
        fs::create_dir_all(h.path.join(".codex")).unwrap();
        fs::write(h.path.join(".codex/config.toml"), "model = \"o3\"\n").unwrap();
        ok(&h.path, &["connect", "codex"]);
        fs::read(h.path.join(".codex/config.toml")).unwrap()
    };
    // A claude conflict stops every client, codex stays wired.
    let h = connected(Some(ORIGINAL));
    let codex = wire_codex(&h);
    h.edit(|v| v["env"]["ANTHROPIC_MODEL"] = json!("demo/other"));
    let claude = h.read();
    fails(&h.path, &["disconnect", "all"]);
    assert_eq!(fs::read(h.path.join(".codex/config.toml")).unwrap(), codex);
    assert_eq!(h.read(), claude);
    // A restorable change goes with the others.
    let h = connected(Some(ORIGINAL));
    wire_codex(&h);
    h.edit(|v| v["theme"] = json!("dark"));
    let out: Value = serde_json::from_str(&ok(&h.path, &["disconnect", "all", "--json"])).unwrap();
    assert_eq!(out["restored"]["claude"], true);
    assert_eq!(out["restored"]["codex"], true);
    assert_eq!(
        fs::read_to_string(h.path.join(".codex/config.toml")).unwrap(),
        "model = \"o3\"\n"
    );
    assert_eq!(h.json(), original_with(|v| v["theme"] = json!("dark")));
}

#[test]
fn reset_preview_is_read_only_and_reset_is_repeatable() {
    let h = connected(Some(ORIGINAL));
    h.edit(|v| v["theme"] = json!("light"));
    let before = h.read();
    let markers = h.sidecars();
    let preview: Value =
        serde_json::from_str(&ok(&h.path, &["reset", "--dry-run", "--json"])).unwrap();
    assert_eq!(preview["would_restore"], json!(["claude"]));
    assert!(ok(&h.path, &["reset", "claude", "--preview"]).contains("Would restore claude"));
    assert_eq!(h.read(), before);
    assert_eq!(h.sidecars(), markers);
    ok(&h.path, &["reset"]);
    assert_eq!(h.json()["theme"], "light");
    assert_eq!(
        h.json()["env"]["ANTHROPIC_BASE_URL"],
        "https://relay.example.invalid"
    );
    let restored = h.read();
    assert_eq!(h.sidecars(), 0);
    ok(&h.path, &["reset"]);
    assert_eq!(h.read(), restored);
    assert!(ok(&h.path, &["provider", "list"]).contains("demo"));
}

#[test]
fn reset_refuses_managed_changes_even_in_preview() {
    let h = connected(Some(ORIGINAL));
    h.edit(|v| v["env"]["ANTHROPIC_MODEL"] = json!("changed"));
    let before = h.read();
    for args in [
        &["reset", "--dry-run"][..],
        &["reset"],
        &["reset", "claude"],
    ] {
        assert!(fails(&h.path, args).contains("ANTHROPIC_MODEL"));
        assert_eq!(h.read(), before);
        assert_eq!(h.sidecars(), 2);
    }
}

#[test]
fn large_number_survives_binding_and_a_one_digit_user_change() {
    let h = connected(Some(ORIGINAL));
    let old = "123456789012345678901234567890";
    let new = "123456789012345678901234567891";
    assert!(h.read().contains(old));
    fs::write(h.settings(), h.read().replace(old, new)).unwrap();
    ok(&h.path, &["reset", "claude"]);
    assert!(h.read().contains(new));
}

#[test]
fn reset_preserves_opencode_jsonc_and_gemini_edits_in_one_transaction() {
    let h = connected(Some(ORIGINAL));
    let op = h.path.join(".config/opencode/opencode.jsonc");
    let gem = h.path.join(".gemini/settings.json");
    for p in [&op, &gem] {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
    }
    let prefix = "\u{feff}{\r\n  // keep this comment\r\n";
    fs::write(&op,format!("{prefix}  \"theme\": \"light\",\r\n  \"provider\": {{\"openai\":{{\"options\":{{\"baseURL\":\"https://relay.example.invalid\"}}}}}},\r\n}}\r\n")).unwrap();
    fs::write(
        &gem,
        r#"{"security":{"auth":{"selectedType":"oauth-personal"}},"theme":"light"}"#,
    )
    .unwrap();
    for agent in ["opencode", "gemini"] {
        ok(&h.path, &[agent, "demo/claude-opus-5-5"]);
    }
    let edit = fs::read_to_string(&op)
        .unwrap()
        .replace("\"light\"", "\"dark\"")
        .replace("// keep this comment", "// user comment");
    assert!(edit.contains("magpie-rust-local"));
    fs::write(&op, &edit).unwrap();
    let mut v: Value = serde_json::from_slice(&fs::read(&gem).unwrap()).unwrap();
    v["security"]["auth"]["extra"] = json!(true);
    v["theme"] = json!("dark");
    fs::write(&gem, serde_json::to_vec(&v).unwrap()).unwrap();
    let preview: Value =
        serde_json::from_str(&ok(&h.path, &["reset", "--dry-run", "--json"])).unwrap();
    assert_eq!(
        preview["would_restore"],
        json!(["claude", "gemini", "opencode"])
    );
    assert_eq!(fs::read_to_string(&op).unwrap(), edit);
    ok(&h.path, &["reset"]);
    let after = fs::read_to_string(&op).unwrap();
    for needle in [
        "\u{feff}{\r\n",
        "// user comment",
        "\"dark\"",
        "https://relay.example.invalid",
    ] {
        assert!(after.contains(needle));
    }
    assert!(!after.contains("magpie-rust"));
    let g: Value = serde_json::from_slice(&fs::read(&gem).unwrap()).unwrap();
    assert_eq!(
        g,
        json!({"theme":"dark","security":{"auth":{"selectedType":"oauth-personal","extra":true}}})
    );
    assert_eq!(h.read(), ORIGINAL);
}

#[test]
fn conflict_in_either_json_client_blocks_every_write() {
    for (agent, file) in [
        ("opencode", ".config/opencode/opencode.json"),
        ("gemini", ".gemini/settings.json"),
    ] {
        let h = connected(Some(ORIGINAL));
        ok(&h.path, &[agent, "demo/claude-opus-5-5"]);
        let path = h.path.join(file);
        let before = h.read();
        let mut v: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        if agent == "gemini" {
            v["model"]["name"] = json!("TEST_PRIVATE");
        } else {
            v["provider"]["openai"]["options"]["baseURL"] = json!("TEST_PRIVATE");
        }
        let bad = serde_json::to_vec(&v).unwrap();
        fs::write(&path, &bad).unwrap();
        for args in [&["reset", "--dry-run"][..], &["reset"]] {
            fails(&h.path, args);
            assert_eq!(fs::read(&path).unwrap(), bad);
            assert_eq!(h.read(), before);
        }
    }
}

#[test]
fn reset_keeps_user_edits_to_codex_and_both_gemini_files() {
    let h = connected(Some(ORIGINAL));
    let config = h.path.join(".codex/config.toml");
    let env = h.path.join(".gemini/.env");
    for p in [&config, &env] {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
    }
    fs::write(&config, "model = 'previous'\n").unwrap();
    fs::write(
        &env,
        "GOOGLE_GEMINI_BASE_URL=https://relay.example.invalid\nGEMINI_API_KEY=TEST_PRIVATE",
    )
    .unwrap();
    ok(&h.path, &["codex", "demo/claude-opus-5-5"]);
    ok(&h.path, &["gemini", "demo/claude-opus-5-5"]);
    let data = fs::read_to_string(&config).unwrap();
    fs::write(
        &config,
        format!("{data}\n[projects.work]\ntrust_level = 'trusted'\n"),
    )
    .unwrap();
    let saved = fs::read_to_string(&env).unwrap();
    fs::write(&env, format!("{saved}USER_SETTING=keep\n")).unwrap();
    let gem = env.with_file_name("settings.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&gem).unwrap()).unwrap();
    v["theme"] = json!("dark");
    fs::write(&gem, serde_json::to_vec(&v).unwrap()).unwrap();
    let preview: Value =
        serde_json::from_str(&ok(&h.path, &["reset", "--dry-run", "--json"])).unwrap();
    assert_eq!(
        preview["would_restore"],
        json!(["claude", "codex", "gemini"])
    );
    ok(&h.path, &["reset"]);
    let doc = fs::read_to_string(&config)
        .unwrap()
        .parse::<toml_edit::DocumentMut>()
        .unwrap();
    assert_eq!(doc["model"].as_str(), Some("previous"));
    assert_eq!(
        doc["projects"]["work"]["trust_level"].as_str(),
        Some("trusted")
    );
    assert!(doc.get("model_provider").is_none());
    let restored = fs::read_to_string(&env).unwrap();
    for line in [
        "GOOGLE_GEMINI_BASE_URL=https://relay.example.invalid",
        "GEMINI_API_KEY=TEST_PRIVATE",
        "USER_SETTING=keep",
    ] {
        assert!(restored.lines().any(|s| s == line));
    }
    assert_eq!(
        serde_json::from_slice::<Value>(&fs::read(&gem).unwrap()).unwrap(),
        json!({"theme":"dark"})
    );
    ok(&h.path, &["reset"]);
}

#[test]
fn env_only_conflict_is_visible_and_stops_batch_reset() {
    let h = connected(None);
    ok(&h.path, &["connect", "gemini"]);
    let path = h.path.join(".gemini/.env");
    fs::write(
        &path,
        "GOOGLE_GEMINI_BASE_URL=https://relay.example.invalid\n",
    )
    .unwrap();
    let before = h.read();
    let doc: Value =
        serde_json::from_str(&ok(&h.path, &["doctor", "--clients-only", "--json"])).unwrap();
    assert_eq!(doc["client_conflicts"]["gemini"]["state"], "conflict");
    fails(&h.path, &["reset"]);
    assert_eq!(h.read(), before);
}

#[test]
fn bind_and_reset_keep_unknown_registry_fields_and_prior_routes() {
    let h = connected(Some(ORIGINAL));
    ok(&h.path, &["reset"]);
    ok(&h.path, &["claude", "demo/claude-haiku-4-5", "--no-wire"]);
    let registry = h.path.join(".config/magpie-rust/magpie.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&registry).unwrap()).unwrap();
    v["future_top"] = json!("TOP_NUMBER");
    v["providers"]["demo"]["future_provider"] = json!("PROVIDER_NUMBER");
    let top = "123456789012345678901234567890";
    let nested = "987654321012345678909876543210";
    let raw = v
        .to_string()
        .replace("\"TOP_NUMBER\"", top)
        .replace("\"PROVIDER_NUMBER\"", nested);
    fs::write(&registry, raw).unwrap();
    for (args, model) in [
        (
            &["claude", "demo/claude-opus-5-5"][..],
            "demo/claude-opus-5-5",
        ),
        (&["reset", "--dry-run"], "demo/claude-opus-5-5"),
        (&["reset", "claude"], "demo/claude-haiku-4-5"),
    ] {
        ok(&h.path, args);
        let text = fs::read_to_string(&registry).unwrap();
        assert!(text.contains(top) && text.contains(nested));
        let reg: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(reg["agent_routes"]["claude"], model);
    }
}

#[test]
fn codex_refuses_stale_backup_or_inconsistent_existence_flag() {
    for change in ["backup", "marker", "model"] {
        let h = connected(Some(ORIGINAL));
        let config = h.path.join(".codex/config.toml");
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::write(&config, "model = 'previous'\n").unwrap();
        ok(&h.path, &["codex", "demo/claude-opus-5-5"]);
        let backup = config.with_file_name("config.toml.magpie-rust.bak");
        let marker = config.with_file_name("config.toml.magpie-rust.json");
        match change {
            "backup" => {
                fs::write(&backup, "# keep this comment\r\nmodel = \"original\"\r\n").unwrap()
            }
            "marker" => {
                let mut meta: Value = serde_json::from_slice(&fs::read(&marker).unwrap()).unwrap();
                meta["existed"] = json!(false);
                fs::write(&marker, meta.to_string()).unwrap();
            }
            _ => fs::write(&config, "model = 'later'\n").unwrap(),
        }
        let snapshot = || [&config, &backup, &marker].map(|p| fs::read(p).unwrap());
        let before = snapshot();
        for command in [
            &["disconnect", "codex"][..],
            &["reset"],
            &["reset", "--dry-run"],
        ] {
            assert!(fails(&h.path, command).contains("codex"));
            assert_eq!(snapshot(), before);
        }
    }
}

#[test]
fn codex_disconnect_reports_preserved_edits() {
    let h = connected(Some(ORIGINAL));
    ok(&h.path, &["codex", "demo/claude-opus-5-5"]);
    let config = h.path.join(".codex/config.toml");
    let data = fs::read_to_string(&config).unwrap();
    fs::write(
        &config,
        format!("{data}\n[projects.work]\ntrust_level = 'trusted'\n"),
    )
    .unwrap();
    let out = ok(&h.path, &["disconnect", "codex"]);
    assert!(out.contains("later edits preserved"), "{out}");
    assert!(!out.contains("original config restored"));
    assert!(fs::read_to_string(config).unwrap().contains("trusted"));
}

#[test]
fn test_sandbox_blocks_inherited_client_paths_before_writes() {
    let outer = tempfile::tempdir().unwrap();
    let root = outer.path().join("sandbox");
    fs::create_dir(&root).unwrap();
    let outside = outer.path().join("outside");
    let check = |client: &str, key: &str, path: &Path| {
        let out = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
            .env("HOME", &root)
            .env("USERPROFILE", &root)
            .env("XDG_CONFIG_HOME", root.join(".config"))
            .env("MAGPIE_RUST_TEST_SANDBOX", &root)
            .env(key, path)
            .args(["connect", client])
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success() && err.contains("outside test sandbox"),
            "{err}"
        );
        assert!(!outside.exists());
    };
    for (name, key) in [
        ("codex", "CODEX_HOME"),
        ("claude", "CLAUDE_CONFIG_DIR"),
        ("opencode", "OPENCODE_CONFIG"),
        ("gemini", "GEMINI_CONFIG_DIR"),
    ] {
        check(name, key, &outside);
    }
    #[cfg(unix)]
    {
        let link = root.join("link");
        std::os::unix::fs::symlink(outer.path(), &link).unwrap();
        check("codex", "CODEX_HOME", &link.join("outside"));
    }
}

#[test]
fn ambiguous_gemini_env_stops_connect_and_bind_before_writing() {
    let h = connected(None);
    let dir = h.path.join(".gemini");
    fs::create_dir_all(&dir).unwrap();
    for original in [
        "GEMINI_API_KEY=TEST_PRIVATE\r\nGEMINI_API_KEY=second\r\n",
        "export GOOGLE_GEMINI_BASE_URL=TEST_PRIVATE\n",
        "NOTE=\"first\nGEMINI_API_KEY=TEST_PRIVATE\nlast\"\n",
    ] {
        fs::write(dir.join(".env"), original).unwrap();
        for args in [
            &["connect", "gemini"][..],
            &["gemini", "demo/claude-opus-5-5"],
        ] {
            assert!(fails(&h.path, args).contains(".env"));
            assert_eq!(fs::read_to_string(dir.join(".env")).unwrap(), original);
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        }
    }
}

#[test]
fn deleted_managed_opencode_file_does_not_switch_to_sibling() {
    for (managed, sibling) in [
        ("opencode.jsonc", "opencode.json"),
        ("opencode.json", "opencode.jsonc"),
    ] {
        let h = connected(None);
        let dir = h.path.join(".config/opencode");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(managed), "{}").unwrap();
        ok(&h.path, &["connect", "opencode"]);
        fs::remove_file(dir.join(managed)).unwrap();
        fs::write(dir.join(sibling), "{}").unwrap();
        for cmd in ["connect", "disconnect"] {
            fails(&h.path, &[cmd, "opencode"]);
            assert_eq!(fs::read_to_string(dir.join(sibling)).unwrap(), "{}");
            assert!(!dir.join(managed).exists());
            assert!(dir.join(format!("{managed}.magpie-rust.bak")).exists());
        }
    }
}

#[cfg(unix)]
#[test]
fn aliased_client_files_fail_before_batch_writes() {
    let h = connected(None);
    ok(&h.path, &["reset"]);
    let dir = h.path.join(".config/opencode");
    fs::create_dir_all(&dir).unwrap();
    fs::write(h.settings(), "{}").unwrap();
    std::os::unix::fs::symlink(h.settings(), dir.join("opencode.json")).unwrap();
    for cmd in ["connect", "disconnect"] {
        assert!(fails(&h.path, &[cmd, "all"]).contains("share a configuration file"));
        assert_eq!(h.read(), "{}");
        assert_eq!(h.sidecars(), 0);
    }
}
