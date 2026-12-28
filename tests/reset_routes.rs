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
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        cmd.env_clear();
        // Windows needs these to start a process; they hold no user settings.
        for key in ["SystemRoot", "windir", "SystemDrive"] {
            if let Some(v) = std::env::var_os(key) {
                cmd.env(key, v);
            }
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
