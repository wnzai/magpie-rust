use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn command(home: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    cmd.env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .arg("--home")
        .arg(home)
        .args(["provider", "update"])
        .args(args);
    cmd
}

fn run(home: &Path, args: &[&str], ok: bool) -> Output {
    let output = command(home, args).output().unwrap();
    assert_eq!(
        output.status.success(),
        ok,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    for secret in [
        "private-key",
        "private-pool",
        "private-oauth",
        "private-header",
        "new-secret",
    ] {
        assert!(!String::from_utf8_lossy(&output.stdout).contains(secret));
        assert!(!String::from_utf8_lossy(&output.stderr).contains(secret));
    }
    output
}

fn fixture(home: &Path) -> (std::path::PathBuf, Value) {
    let path = home.join(".config/magpie-rust/magpie.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let data = json!({
        "schema_version": 1,
        "extension": {"value": 42},
        "providers": {
            "pool": {
                "name": "pool", "protocol": "openai", "base_url": "https://pool.invalid/api",
                "api_key": "private-key", "api_keys": ["private-pool", "env:POOL_KEY"],
                "models": ["m1", "m2"], "priority": 4, "weight": 7, "enabled": false,
                "quota_limit": 123, "quota_reset": "monthly",
                "quota_groups": [{"name":"balance","url":"https://balance.invalid",
                    "headers":{"Authorization":"private-header"}, "future": true}],
                "extension": {"nested": [1, 2, 3]}
            },
            "oauth": {
                "name": "oauth", "protocol": "openai-responses", "base_url": "https://oauth.invalid",
                "auth": "oauth", "oauth": {"provider":"codex","access_token":"private-oauth",
                    "refresh_token":"private-refresh", "new_field":"extra"}
            },
            "single": {
                "name":"single", "protocol":"openai", "base_url":"https://old.invalid",
                "api_key":"private-key", "priority": 1
            },
            "env": {
                "name":"env", "protocol":"anthropic", "base_url":"https://env.invalid",
                "api_key_env":"ANTHROPIC_KEY"
            },
            "pass": {
                "name":"pass", "protocol":"openai", "base_url":"https://pass.invalid",
                "auth":"passthrough"
            }
        },
        "groups": {"g":{"name":"g","strategy":"pace","targets":[{"provider":"pool","model":"m1"}],"extension":1}},
        "profiles":{"work":{"name":"work","agent_routes":{"claude":"group/g"}}},
        "active_profile":"work","agent_routes":{"claude":"group/g"},"privacy_enabled":true
    });
    fs::write(&path, serde_json::to_vec_pretty(&data).unwrap()).unwrap();
    (path, data)
}

fn read(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn concurrent_updates_preserve_the_entire_document_and_unset_defaults() {
    let home = tempfile::tempdir().unwrap();
    let (path, mut expected) = fixture(home.path());
    let mut writers = [
        vec!["pool", "--priority", "8", "--api-key", "   "],
        vec!["pool", "--weight", "2", "--enabled", "true"],
        vec!["oauth", "--models", "alpha,beta"],
        vec!["env", "--quota-limit", "300", "--quota-reset", "weekly"],
    ]
    .map(|args| command(home.path(), &args).spawn().unwrap());
    for writer in &mut writers {
        assert!(writer.wait().unwrap().success());
    }
    expected["providers"]["pool"]["priority"] = json!(8);
    expected["providers"]["pool"]["weight"] = json!(2);
    expected["providers"]["pool"]["enabled"] = json!(true);
    expected["providers"]["oauth"]["models"] = json!(["alpha", "beta"]);
    expected["providers"]["env"]["quota_limit"] = json!(300);
    expected["providers"]["env"]["quota_reset"] = json!("weekly");
    assert_eq!(read(&path), expected);
}

#[test]
fn destination_changes_require_new_credentials_and_keep_other_fields() {
    let home = tempfile::tempdir().unwrap();
    let (path, mut expected) = fixture(home.path());
    let original = fs::read(&path).unwrap();
    for name in ["pool", "oauth", "env", "pass"] {
        run(
            home.path(),
            &[
                name,
                "--base-url",
                "https://new.invalid",
                "--api-key",
                "new-secret",
            ],
            false,
        );
    }
    for key in ["", "  ", "private-key", "env:OLD_KEY"] {
        run(
            home.path(),
            &[
                "single",
                "--base-url",
                "https://new.invalid",
                "--api-key",
                key,
            ],
            false,
        );
    }
    for url in [
        "http://old.invalid",
        "https://old.invalid:8443",
        "https://old.invalid.attacker.invalid",
        "https://old.invalid/v1",
        "https://private-key@old.invalid",
    ] {
        run(home.path(), &["single", "--base-url", url], false);
    }
    assert_eq!(fs::read(&path).unwrap(), original);
    let output = run(
        home.path(),
        &[
            "single",
            "--base-url",
            "https://new.invalid/api/",
            "--api-key",
            "new-secret",
        ],
        true,
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("primary health probe"));
    expected["providers"]["single"]["base_url"] = json!("https://new.invalid/api");
    expected["providers"]["single"]["api_key"] = json!("new-secret");
    assert_eq!(read(&path), expected);
    run(
        home.path(),
        &["pool", "--base-url", "https://POOL.invalid:443/api2"],
        true,
    );
    expected["providers"]["pool"]["base_url"] = json!("https://pool.invalid/api2");
    assert_eq!(read(&path), expected);
}

#[test]
fn environment_switch_replaces_one_key_and_rejects_multiple_sources() {
    let home = tempfile::tempdir().unwrap();
    let (path, mut expected) = fixture(home.path());
    run(home.path(), &["single", "--api-key-env", "NEW_ENV"], true);
    expected["providers"]["single"]
        .as_object_mut()
        .unwrap()
        .remove("api_key");
    expected["providers"]["single"]["api_key_env"] = json!("NEW_ENV");
    assert_eq!(read(&path), expected);
    expected["providers"]["env"]["api_key"] = json!("private-key");
    fs::write(&path, expected.to_string()).unwrap();
    let original = fs::read(&path).unwrap();
    for name in ["pool", "env"] {
        let output = run(home.path(), &[name, "--api-key-env", "NEW_ENV"], false);
        assert!(String::from_utf8_lossy(&output.stderr).contains("multiple credentials"));
        assert_eq!(fs::read(&path).unwrap(), original);
    }
}

#[test]
fn failures_and_noops_leave_bytes_untouched() {
    let home = tempfile::tempdir().unwrap();
    let (path, _) = fixture(home.path());
    let original = fs::read(&path).unwrap();
    for args in [
        vec!["missing", "--enabled", "true"],
        vec!["pool", "--api-key", " "],
        vec!["pool", "--priority", "4"],
        vec!["pool", "--weight", "0"],
        vec!["pool", "--models", "a,,b"],
        vec!["pool", "--quota-limit", "0"],
        vec!["oauth", "--protocol", "anthropic"],
    ] {
        run(home.path(), &args, false);
        assert_eq!(fs::read(&path).unwrap(), original);
    }
    let mut permissions = fs::metadata(&path).unwrap().permissions();
    let restore = permissions.clone();
    permissions.set_readonly(true);
    fs::set_permissions(&path, permissions).unwrap();
    let output = run(home.path(), &["single", "--weight", "5"], false);
    fs::set_permissions(&path, restore).unwrap();
    assert!(String::from_utf8_lossy(&output.stderr).contains("write magpie.json"));
    assert_eq!(fs::read(&path).unwrap(), original);
    fs::write(&path, "{broken").unwrap();
    run(home.path(), &["single", "--weight", "5"], false);
    assert_eq!(fs::read_to_string(&path).unwrap(), "{broken");
}

#[test]
fn update_ua_preserves_the_imported_field_spelling() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let (path, mut expected) = fixture(home);
    expected["providers"]["pool"]["magpieUserAgent"] = json!(true);
    fs::write(&path, serde_json::to_vec(&expected).unwrap()).unwrap();
    for value in [false, true] {
        run(
            home,
            &["pool", "--magpie-user-agent", &value.to_string()],
            true,
        );
        expected["providers"]["pool"]["magpieUserAgent"] = json!(value);
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap(),
            expected
        );
    }
}

#[test]
fn one_change_keeps_every_other_provider_in_a_large_registry() {
    let home = tempfile::tempdir().unwrap();
    let (path, mut doc) = fixture(home.path());
    for i in 0..1000 {
        let name = format!("other{i}");
        doc["providers"][&name] = json!({"name":name,"protocol":"openai","base_url":"https://local.invalid","api_key":"private-key","models":["m1"],"future_field":"LARGE_NUMBER"});
    }
    let number = "123456789012345678901234567891";
    fs::write(&path, doc.to_string().replace("\"LARGE_NUMBER\"", number)).unwrap();
    let mut expected = read(&path);
    run(home.path(), &["pool", "--priority", "8"], true);
    expected["providers"]["pool"]["priority"] = json!(8);
    assert_eq!(read(&path), expected);
    assert_eq!(
        fs::read_to_string(&path).unwrap().matches(number).count(),
        1000
    );
}
