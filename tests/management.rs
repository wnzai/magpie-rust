use std::{
    fs,
    net::TcpListener,
    process::Command,
    sync::{Mutex, mpsc},
    time::Duration,
};

/// Serializes ephemeral port reservation -> release -> bind sequences inside this
/// test binary so sibling tests running in parallel cannot steal a just-freed
/// port before `doctor` or `up` uses it.
static PORT_ALLOC_LOCK: Mutex<()> = Mutex::new(());

fn invoke(home: &tempfile::TempDir, args: &[&str], capture: bool, ok: bool) -> String {
    // Exercise std::process::Command::output itself. Its pipe reads must reach
    // EOF while serve is still running, not just when the launcher exits.
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    cmd.arg("--home").arg(home.path()).args(args);
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let result = if capture {
            cmd.output().map(|o| (o.status, o.stdout, o.stderr))
        } else {
            cmd.status().map(|status| (status, Vec::new(), Vec::new()))
        };
        let _ = tx.send(result);
    });
    let (status, stdout, stderr) = rx
        .recv_timeout(Duration::from_secs(10))
        .unwrap_or_else(|e| panic!("{args:?} (capture={capture}) waiting for exit and EOF: {e}"))
        .unwrap();
    assert_eq!(
        status.success(),
        ok,
        "{args:?}: {}",
        String::from_utf8_lossy(&stderr)
    );
    String::from_utf8(stdout).unwrap()
}

fn run(home: &tempfile::TempDir, args: &[&str], ok: bool) -> String {
    invoke(home, args, true, ok)
}

#[test]
fn codex_binding_preserves_managed_comments_through_rebind_and_disconnect() {
    for extra in [
        "",
        concat!(
            "# choose provider\nmodel_provider = 'openai'  # endpoint note\n",
            "# provider settings\n[model_providers.magpie-rust] # header\n",
            "# label\nname = 'old' # name\n",
            "base_url = 'https://old.invalid' # URL\n",
            "wire_api = 'chat' # wire\nrequires_openai_auth = true # auth\n",
            "env_key = 'OLD_PROVIDER_KEY'\n",
            "[profiles.other]\nmodel = 'other' # profile\n",
        ),
        "model_providers = { magpie-rust = { name = 'old' } } # inline\n",
    ] {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join(".codex/config.toml");
        fs::create_dir(path.parent().unwrap()).unwrap();
        let original =
            format!("# choose model\nmodel  =  'old'  # model note\n{extra}").replace('\n', "\r\n");
        fs::write(&path, &original).unwrap();
        run(
            &home,
            &["provider", "add", "ollama", "--models", "one,two"],
            true,
        );
        for target in ["ollama/one", "ollama/two"] {
            run(&home, &["codex", target], true);
            let text = fs::read_to_string(&path).unwrap();
            assert!(!text.replace("\r\n", "").contains(['\r', '\n']));
            assert!(
                text.contains(&format!(
                    "# choose model\r\nmodel  =  \"{target}\"  # model note\r\n"
                )),
                "{text}"
            );
            let doc = text.parse::<toml_edit::DocumentMut>().unwrap();
            assert_eq!(doc["model_provider"].as_str(), Some("magpie-rust"));
            let provider = &doc["model_providers"]["magpie-rust"];
            assert_eq!(provider["name"].as_str(), Some("Magpie-Rust"));
            assert_eq!(provider["wire_api"].as_str(), Some("responses"));
            assert_eq!(provider["requires_openai_auth"].as_bool(), Some(false));
            assert!(
                provider["base_url"]
                    .as_str()
                    .unwrap()
                    .starts_with("http://127.0.0.1:")
            );
            assert!(provider.get("env_key").is_none());
            if extra.starts_with('#') {
                for line in [
                    "# choose provider\r\nmodel_provider = \"magpie-rust\"  # endpoint note",
                    "# provider settings\r\n[model_providers.magpie-rust] # header",
                    "# label\r\nname = \"Magpie-Rust\" # name",
                    "/v1\" # URL",
                    "wire_api = \"responses\" # wire",
                    "requires_openai_auth = false # auth",
                    "[profiles.other]\r\nmodel = 'other' # profile",
                ] {
                    assert!(text.contains(line), "{line:?} missing in {text}");
                }
            } else if !extra.is_empty() {
                assert!(text.contains("} # inline\r\n"), "{text}");
            }
        }
        run(&home, &["disconnect", "all"], true);
        assert_eq!(fs::read(&path).unwrap(), original.as_bytes());
    }
}

#[test]
fn codex_plain_connect_preserves_endpoint_comments() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join(".codex/config.toml");
    fs::create_dir(path.parent().unwrap()).unwrap();
    let original = b"# proxy\r\nopenai_base_url = 'https://old.invalid' # previous\r\n";
    fs::write(&path, original).unwrap();
    run(&home, &["connect", "codex"], true);
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("# proxy\r\nopenai_base_url = \"http://127.0.0.1:"));
    assert!(text.ends_with("/v1\" # previous\r\n"));
    run(&home, &["disconnect", "codex"], true);
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn custom_profile_roundtrip() {
    let home = tempfile::tempdir().unwrap();
    let path = home.path().join(".codex/config.toml");
    fs::create_dir(path.parent().unwrap()).unwrap();
    let original = "# my settings\r\nmodel_provider = 'magpie' # default\r\n[model_providers.magpie]\nname='Magpie'\n[mcp_servers.tools]\ncommand='demo'\n[[hooks.stop]]\ncommand='true'";
    fs::write(&path, original).unwrap();
    for _ in 0..2 {
        assert!(run(&home, &["connect", "codex"], true).contains("codex --profile magpie-rust"))
    }
    let profile = path.with_file_name("magpie-rust.config.toml");
    let installed = fs::read_to_string(&profile).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    let doc = installed.parse::<toml_edit::DocumentMut>().unwrap();
    assert_eq!(doc["model_provider"].as_str(), Some("magpie-rust"));
    assert_eq!(
        doc["model_providers"]["magpie-rust"]["wire_api"].as_str(),
        Some("responses")
    );
    assert!(!doc.contains_key("profiles"));
    run(
        &home,
        &["provider", "add", "ollama", "--models", "one,two"],
        true,
    );
    for target in ["ollama/one", "ollama/two"] {
        assert!(run(&home, &["codex", target], true).contains("codex --profile magpie-rust"));
        let doc = fs::read_to_string(&profile)
            .unwrap()
            .parse::<toml_edit::DocumentMut>()
            .unwrap();
        assert_eq!(doc["model"].as_str(), Some(target));
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
    }
    let installed = fs::read_to_string(&profile).unwrap();
    fs::write(&profile, format!("{installed}# edit")).unwrap();
    run(&home, &["disconnect", "codex"], false);
    fs::write(&profile, installed).unwrap();
    run(&home, &["disconnect", "codex"], true);
    assert!(!profile.exists());
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    fs::write(&profile, "# existing user profile").unwrap();
    run(&home, &["codex", "ollama/one"], false);
    assert_eq!(
        fs::read_to_string(&profile).unwrap(),
        "# existing user profile"
    );
    fs::remove_file(&profile).unwrap();

    let conflict = format!("{original}\n[profiles.magpie-rust]\nmodel='other'");
    fs::write(&path, &conflict).unwrap();
    run(&home, &["connect", "codex"], false);
    assert_eq!(fs::read_to_string(path).unwrap(), conflict);
}
#[test]
fn managed_lifecycle() {
    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    let listen_guard = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listen_guard.local_addr().unwrap().to_string();
    run(
        &home,
        &[
            "init",
            "--upstream",
            "http://127.0.0.1:1",
            "--listen",
            &addr,
        ],
        true,
    );
    drop(listen_guard);
    run(&home, &["up"], true);
    assert!(run(&home, &["up"], true).contains("Already"));
    let status = || {
        serde_json::from_str::<serde_json::Value>(&run(&home, &["status", "--json"], true)).unwrap()
    };
    let data = status();
    assert_eq!(data["running"], true);
    assert_eq!(data["listen"], addr);
    let pid_file = home.path().join(".config/magpie-rust/magpie-rust.pid");
    assert_eq!(
        fs::read_to_string(&pid_file).unwrap(),
        data["pid"].as_u64().unwrap().to_string()
    );
    run(&home, &["down"], true);
    assert_eq!(status()["running"], false);
    assert!(!pid_file.exists());
    assert!(run(&home, &["down"], true).contains("No managed"));
    // A quick restart must be able to acquire the lifetime lock and port.
    for command in ["up", "status", "down"] {
        invoke(&home, &[command], false, true);
    }
    assert!(!pid_file.exists());
}

#[test]
fn doctor_disconnect_connect_and_status_human_vs_json() {
    let home = tempfile::tempdir().unwrap();

    // 1. Default doctor output is human-readable checklist with setup/provider guidance (no deprecated connect).
    // Fresh unconfigured HOME prints `✗ No upstream or provider configured` and exits non-zero.
    // Keep doctor, connect and status on the same unused address. Another
    // gateway on the default port changes both fix priority and status.
    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let listen = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap();
    let run = |args: &[&str], ok: bool| {
        let out = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
            .arg("--home")
            .arg(home.path())
            .env("MAGPIE_RUST_LISTEN", listen.to_string())
            .args(args)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(i32::from(!ok)), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let doctor_human = run(&["doctor"], false);
    assert!(
        doctor_human.contains("Magpie-Rust Doctor"),
        "{doctor_human}"
    );
    assert!(doctor_human.contains("✗ claude"), "{doctor_human}");
    assert!(doctor_human.contains("magpie-rust setup"), "{doctor_human}");
    assert!(
        !doctor_human.contains("magpie-rust connect"),
        "doctor should not recommend deprecated connect: {doctor_human}"
    );
    assert!(
        !doctor_human.trim_start().starts_with('{'),
        "default doctor should not be raw JSON: {doctor_human}"
    );

    // --json preserves machine JSON format with magpie-rust fixes (and exits non-zero on ✗ errors).
    let doctor_json: serde_json::Value =
        serde_json::from_str(&run(&["doctor", "--json"], false)).unwrap();
    assert_eq!(doctor_json["clients"]["claude"], false);
    assert_eq!(
        doctor_json["fixes"]
            .as_array()
            .unwrap()
            .first()
            .and_then(|v| v.as_str()),
        Some("magpie-rust setup")
    );
    assert!(doctor_json["fixes"].as_array().unwrap().iter().all(|f| {
        !f.as_str()
            .unwrap_or_default()
            .contains("magpie-rust connect")
    }));

    // 2. Fresh connect creates .magpie-rust.bak / .magpie-rust.json and human output.
    let claude_path = home.path().join(".claude/settings.json");
    fs::create_dir_all(claude_path.parent().unwrap()).unwrap();
    let original_claude = "{\n  \"theme\": \"dark\"\n}\n";
    fs::write(&claude_path, original_claude).unwrap();

    let connect_human = run(&["connect", "claude"], true);
    assert!(connect_human.contains("✓ claude"), "{connect_human}");
    assert!(
        home.path()
            .join(".claude/settings.json.magpie-rust.bak")
            .is_file()
    );
    assert!(
        home.path()
            .join(".claude/settings.json.magpie-rust.json")
            .is_file()
    );

    // 3. Human status shows readable Upstreams & Clients (not raw JSON objects).
    let status_human = run(&["status"], true);
    assert!(status_human.contains("✗ Stopped"), "{status_human}");
    assert!(
        status_human.contains("Upstreams:\n  (none)"),
        "{status_human}"
    );
    assert!(status_human.contains("✓ claude"), "{status_human}");
    assert!(!status_human.contains("{\"claude\""), "{status_human}");

    // 4. Default disconnect outputs human checklist; --json outputs raw JSON.
    let disconnect_human = run(&["disconnect", "claude"], true);
    assert!(
        disconnect_human.contains("Magpie-Rust Disconnect"),
        "{disconnect_human}"
    );
    assert!(disconnect_human.contains("✓ claude"), "{disconnect_human}");
    assert_eq!(fs::read_to_string(&claude_path).unwrap(), original_claude);
    assert!(
        !home
            .path()
            .join(".claude/settings.json.magpie-rust.bak")
            .exists()
    );
    assert!(
        !home
            .path()
            .join(".claude/settings.json.magpie-rust.json")
            .exists()
    );

    let disconnect_json: serde_json::Value =
        serde_json::from_str(&run(&["disconnect", "claude", "--json"], true)).unwrap();
    assert_eq!(disconnect_json["clients"]["claude"], false);
    assert_eq!(disconnect_json["restored"]["claude"], false);
}

#[test]
fn config_path_uses_magpie_rust_on_fresh_home() {
    let run_with_home = |home: &std::path::Path, args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home).env("USERPROFILE", home);
        let out = cmd.args(args).output().unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };

    // 1. Help text documents the canonical default path.
    let help = run_with_home(tempfile::tempdir().unwrap().path(), &["--help"]);
    assert!(
        help.contains("~/.config/magpie-rust/magpie-rust.env"),
        "help should advertise canonical default path: {help}"
    );

    // 2. Fresh HOME uses ~/.config/magpie-rust/magpie-rust.env.
    let fresh_home = tempfile::tempdir().unwrap();
    run_with_home(
        fresh_home.path(),
        &[
            "init",
            "--upstream",
            "http://127.0.0.1:8080",
            "--listen",
            "127.0.0.1:8791",
        ],
    );
    assert!(
        fresh_home
            .path()
            .join(".config/magpie-rust/magpie-rust.env")
            .is_file()
    );
    let fresh_status: serde_json::Value =
        serde_json::from_str(&run_with_home(fresh_home.path(), &["status", "--json"])).unwrap();
    assert_eq!(fresh_status["listen"], "127.0.0.1:8791");
}

#[test]
fn corrupt_magpie_json_reports_parse_error_across_all_commands_without_overwriting() {
    let home = tempfile::tempdir().unwrap();
    let run_raw = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        cmd.env("MAGPIE_RUST_HOME", home.path());
        cmd.args(args).output().unwrap()
    };

    // Baseline: when magpie.json does not exist, doctor reports ✗ No upstream and exits non-zero.
    let missing_doctor = run_raw(&["doctor"]);
    assert!(
        !missing_doctor.status.success(),
        "doctor must exit non-zero when ✗ No upstream or provider configured is reported"
    );
    let missing_doctor_out = String::from_utf8(missing_doctor.stdout).unwrap();
    assert!(
        missing_doctor_out.contains("✗ No upstream or provider configured"),
        "{missing_doctor_out}"
    );
    let missing_status = run_raw(&["status"]);
    assert!(missing_status.status.success());
    let missing_status_out = String::from_utf8(missing_status.stdout).unwrap();
    assert!(
        missing_status_out.contains("Upstreams:\n  (none)"),
        "{missing_status_out}"
    );
    assert!(run_raw(&["quota"]).status.success());
    let missing_serve = run_raw(&["serve"]);
    assert!(!missing_serve.status.success());
    assert!(
        String::from_utf8_lossy(&missing_serve.stderr).contains("no upstream configured"),
        "{}",
        String::from_utf8_lossy(&missing_serve.stderr)
    );

    // Seed a valid provider, then corrupt magpie.json.
    let seed = run_raw(&[
        "provider",
        "add",
        "good",
        "--protocol",
        "openai",
        "--base-url",
        "http://127.0.0.1:19502",
        "--api-key",
        "k",
        "--models",
        "m",
    ]);
    assert!(
        seed.status.success(),
        "{}",
        String::from_utf8_lossy(&seed.stderr)
    );

    let reg_path = home
        .path()
        .join(".config")
        .join("magpie-rust")
        .join("magpie.json");
    assert!(reg_path.is_file());
    let corrupt_bytes = br#"{"providers": [ broken"#;
    fs::write(&reg_path, corrupt_bytes).unwrap();
    let expected_prefix = format!("invalid {}:", reg_path.display());

    // Every command reading magpie.json must fail non-zero with the same parse error + hint
    // and never modify or overwrite the corrupt file.
    let failing_commands: &[&[&str]] = &[
        &["serve"],
        &["serve", "--upstream", "http://127.0.0.1:19502"],
        &["up"],
        &["status"],
        &["status", "--json"],
        &["quota"],
        &["quota", "--json"],
        &["reset", "--dry-run"],
        &["reset"],
        &["disconnect", "claude"],
        &["use", "claude", "good/m"],
        &["use", "work"],
        &["save", "work"],
        &["profile", "list"],
        &["profile", "save", "work"],
        &["profile", "use", "work"],
        &["profile", "remove", "work"],
        &["provider", "list"],
        &["provider", "show", "good"],
        &["provider", "remove", "good"],
        &[
            "provider",
            "add",
            "x",
            "--protocol",
            "openai",
            "--base-url",
            "http://127.0.0.1:19502",
            "--api-key",
            "k",
            "--models",
            "m",
        ],
        &["group", "list"],
        &["group", "add", "pool", "--models", "good/m"],
        &["group", "remove", "pool"],
        &["claude"],
        &["codex"],
        &["opencode"],
        &["gemini"],
    ];

    for args in failing_commands {
        let out = run_raw(args);
        assert!(
            !out.status.success(),
            "{args:?} should fail on corrupt magpie.json; stdout={}, stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains(&expected_prefix),
            "{args:?} stderr missing '{expected_prefix}': {stderr}"
        );
        assert!(
            stderr.contains("at line 1 column"),
            "{args:?} stderr missing line/column: {stderr}"
        );
        assert!(
            stderr.contains("restore magpie.json from a backup"),
            "{args:?} stderr missing next-step hint: {stderr}"
        );
        assert_eq!(
            fs::read(&reg_path).unwrap(),
            corrupt_bytes,
            "{args:?} must not overwrite or modify corrupt magpie.json"
        );
    }

    // doctor must print the full checklist (never abort before printing) AND exit non-zero
    // because of the ✗ parse error line, must list path & line/column, must NOT claim
    // "No upstream or provider configured", and must keep corrupt file intact.
    let doc = run_raw(&["doctor"]);
    assert!(
        !doc.status.success(),
        "doctor must exit non-zero when magpie.json is corrupt (✗ error)"
    );
    let doc_out = String::from_utf8(doc.stdout).unwrap();
    assert!(
        doc_out
            .lines()
            .any(|line| line.trim_start().starts_with('✗')
                && line.contains(&expected_prefix)
                && line.contains("at line 1 column")),
        "doctor missing dedicated ✗ parse error line:\n{doc_out}"
    );
    assert!(
        !doc_out.contains("No upstream"),
        "doctor must not say No upstream when magpie.json is corrupt:\n{doc_out}"
    );
    assert!(
        !doc_out.contains("magpie-rust init --upstream"),
        "doctor must not tell user to run init when magpie.json is corrupt:\n{doc_out}"
    );
    assert!(
        doc_out.contains("restore magpie.json from a backup"),
        "doctor missing recovery hint:\n{doc_out}"
    );
    assert_eq!(fs::read(&reg_path).unwrap(), corrupt_bytes);

    // doctor --json exposes registry_error, exits non-zero, and avoids misleading init/provider fixes.
    let doc_json_out = run_raw(&["doctor", "--json"]);
    assert!(
        !doc_json_out.status.success(),
        "doctor --json must exit non-zero when magpie.json is corrupt"
    );
    let doc_json: serde_json::Value =
        serde_json::from_slice(&doc_json_out.stdout).expect("valid doctor json");
    let reg_err = doc_json["registry_error"]
        .as_str()
        .expect("registry_error string");
    assert!(reg_err.contains(&expected_prefix), "{reg_err}");
    assert!(reg_err.contains("at line 1 column"), "{reg_err}");
    let fixes: Vec<&str> = doc_json["fixes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    assert!(
        fixes.iter().any(|f| f.contains("magpie.json")),
        "doctor --json fixes missing magpie.json guidance: {fixes:?}"
    );
    assert!(
        fixes.iter().all(|f| !f.contains("magpie-rust init")),
        "doctor --json fixes must not suggest init: {fixes:?}"
    );
    assert_eq!(fs::read(&reg_path).unwrap(), corrupt_bytes);

    // Even when a separate magpie-rust.env upstream is configured, doctor still flags the
    // corrupt magpie.json on its own ✗ line and exits non-zero rather than silently ignoring it.
    let init = run_raw(&["init", "--upstream", "http://127.0.0.1:1"]);
    assert!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );
    let doc_with_env = run_raw(&["doctor"]);
    assert!(
        !doc_with_env.status.success(),
        "doctor must still exit non-zero when magpie.json is corrupt even with magpie-rust.env"
    );
    let doc_with_env_out = String::from_utf8(doc_with_env.stdout).unwrap();
    assert!(
        doc_with_env_out.contains("✓ Upstream configured"),
        "{doc_with_env_out}"
    );
    assert!(
        doc_with_env_out
            .lines()
            .any(|line| line.trim_start().starts_with('✗')
                && line.contains(&expected_prefix)
                && line.contains("at line 1 column")),
        "doctor with env upstream still missing ✗ parse error line:\n{doc_with_env_out}"
    );
    assert_eq!(fs::read(&reg_path).unwrap(), corrupt_bytes);
}

#[test]
fn doctor_recognizes_managed_gateway_and_lists_all_enabled_providers() {
    struct DownGuard(std::path::PathBuf, String);
    impl Drop for DownGuard {
        fn drop(&mut self) {
            let _ = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
                .env("MAGPIE_RUST_LISTEN", &self.1)
                .arg("--home")
                .arg(&self.0)
                .arg("down")
                .output();
        }
    }

    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    // Keep all three listeners bound simultaneously while choosing ports so the OS
    // cannot immediately reuse a just-dropped ephemeral port for another socket in
    // this test (e.g. giving `listen` and `good_listener` the exact same port).
    let good_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let good_addr = good_listener.local_addr().unwrap();
    let listen_guard = TcpListener::bind("127.0.0.1:0").unwrap();
    let listen_addr = listen_guard.local_addr().unwrap();
    let bad_guard = TcpListener::bind("127.0.0.1:0").unwrap();
    let bad_addr = bad_guard.local_addr().unwrap();
    assert_ne!(listen_addr.port(), good_addr.port());
    assert_ne!(listen_addr.port(), bad_addr.port());
    assert_ne!(good_addr.port(), bad_addr.port());

    let listen = listen_addr.to_string();
    let good_url = format!("http://{good_addr}");
    let bad_url = format!("http://{bad_addr}");

    let run_env_raw = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("MAGPIE_RUST_HOME", home.path())
            .env("MAGPIE_RUST_LISTEN", &listen)
            .env("MOCK", "x")
            .args(args);
        cmd.output().unwrap()
    };
    let run_env = |args: &[&str]| {
        let out = run_env_raw(args);
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    let run_env_fail = |args: &[&str]| {
        let out = run_env_raw(args);
        assert!(
            !out.status.success(),
            "{args:?} expected non-zero exit due to ✗ error: stdout={}",
            String::from_utf8_lossy(&out.stdout)
        );
        String::from_utf8(out.stdout).unwrap()
    };

    run_env(&[
        "provider",
        "add",
        "bad",
        "--protocol",
        "anthropic",
        "--base-url",
        &bad_url,
        "--api-key-env",
        "MOCK",
        "--models",
        "m",
        "--priority",
        "1",
    ]);
    run_env(&[
        "provider",
        "add",
        "good",
        "--protocol",
        "anthropic",
        "--base-url",
        &good_url,
        "--api-key-env",
        "MOCK",
        "--models",
        "m",
        "--priority",
        "2",
    ]);
    run_env(&[
        "group",
        "add",
        "g",
        "models=bad/m,good/m",
        "routing=failover",
    ]);
    run_env(&["claude", "group/g"]);

    // Release `listen_guard` and `bad_guard` only right before `doctor` so
    // `listen` is genuinely free and `bad_url` refuses connections.
    drop(listen_guard);
    drop(bad_guard);

    // Before `up`: port is available and both enabled providers are checked (`bad` is unreachable -> non-zero exit).
    let before = run_env_fail(&["doctor"]);
    assert!(
        before.contains(&format!("✓ Port {listen} is available")),
        "{before}"
    );
    assert!(before.contains(&format!("✗ bad  {bad_url}/")), "{before}");
    assert!(before.contains(&format!("✓ good  {good_url}/")), "{before}");

    // Start managed gateway and ensure teardown on drop.
    run_env(&["up"]);
    let _guard = DownGuard(home.path().to_path_buf(), listen.clone());
    let pid: u64 = fs::read_to_string(home.path().join(".config/magpie-rust/magpie-rust.pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();

    // Doctor must recognize our managed gateway, NOT flag port conflict, NOT suggest down,
    // and list both enabled providers with their individual reachability (non-zero due to unreachable `bad`).
    let doc_human = run_env_fail(&["doctor"]);
    assert!(
        doc_human.contains(&format!("✓ Gateway running on {listen} (PID {pid})")),
        "expected managed gateway running line:\n{doc_human}"
    );
    assert!(
        !doc_human.contains("is already in use"),
        "doctor falsely flagged own gateway as port conflict:\n{doc_human}"
    );
    assert!(
        !doc_human.contains("magpie-rust down"),
        "doctor should not suggest down for healthy managed gateway:\n{doc_human}"
    );
    assert!(
        doc_human.contains(&format!("✗ bad  {bad_url}/")),
        "doctor missing bad provider:\n{doc_human}"
    );
    assert!(
        doc_human.contains(&format!("✓ good  {good_url}/")),
        "doctor missing good provider:\n{doc_human}"
    );

    let doc_json: serde_json::Value =
        serde_json::from_str(&run_env_fail(&["doctor", "--json"])).unwrap();
    assert_eq!(doc_json["gateway_running"], true);
    assert_eq!(doc_json["gateway_pid"], pid);
    assert_eq!(doc_json["port_available"], false);
    assert!(
        doc_json["fixes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| !f.as_str().unwrap_or_default().contains("magpie-rust down")),
        "fixes should not suggest down: {}",
        doc_json["fixes"]
    );
    let upstreams = doc_json["upstreams"].as_array().unwrap();
    assert_eq!(upstreams.len(), 2, "{upstreams:?}");
    assert_eq!(upstreams[0]["provider"], "bad");
    assert_eq!(upstreams[0]["reachable"], false);
    assert_eq!(upstreams[1]["provider"], "good");
    assert_eq!(upstreams[1]["reachable"], true);

    run_env(&["down"]);
    drop(good_listener);
}

#[test]
fn doctor_reports_external_port_conflict_and_other_home_gateway() {
    struct DownGuard(std::path::PathBuf, String);
    impl Drop for DownGuard {
        fn drop(&mut self) {
            let _ = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
                .env("MAGPIE_RUST_LISTEN", &self.1)
                .arg("--home")
                .arg(&self.0)
                .arg("down")
                .output();
        }
    }

    let run_in_raw = |home: &std::path::Path, listen: &str, args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home)
            .env("USERPROFILE", home)
            .env("MAGPIE_RUST_HOME", home)
            .env("MAGPIE_RUST_LISTEN", listen)
            .args(args);
        cmd.output().unwrap()
    };
    let run_in = |home: &std::path::Path, listen: &str, args: &[&str]| {
        let out = run_in_raw(home, listen, args);
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };
    let run_in_fail = |home: &std::path::Path, listen: &str, args: &[&str]| {
        let out = run_in_raw(home, listen, args);
        assert!(
            out.status.code() == Some(1) && !out.stdout.is_empty(),
            "{args:?} expected a diagnostic and exit 1, got {out:?}"
        );
        String::from_utf8(out.stdout).unwrap()
    };

    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());

    // 1. External non-magpie listener occupying the port -> must report ✗ already in use and exit non-zero.
    let home_a = tempfile::tempdir().unwrap();
    let blocker = TcpListener::bind("127.0.0.1:0").unwrap();
    let blocked_addr = blocker.local_addr().unwrap().to_string();
    // Exercise both report formats against the same occupied socket. A
    // crashed CLI must not count as an expected diagnostic exit.
    let (out_ext, raw_json) = std::thread::scope(|scope| {
        let human = scope.spawn(|| run_in_fail(home_a.path(), &blocked_addr, &["doctor"]));
        let json = run_in_fail(home_a.path(), &blocked_addr, &["doctor", "--json"]);
        (human.join().unwrap(), json)
    });
    assert!(
        out_ext.contains(&format!("✗ Port {blocked_addr} is already in use")),
        "{out_ext}"
    );
    assert!(!out_ext.contains("✓ Gateway running"), "{out_ext}");
    assert!(!out_ext.contains("magpie-rust down"), "{out_ext}");
    assert!(out_ext.contains("magpie-rust up --listen"), "{out_ext}");
    let json_ext: serde_json::Value = serde_json::from_str(&raw_json).unwrap();
    assert_eq!(json_ext["port_available"], false);
    assert_eq!(json_ext["gateway_running"], false);
    assert!(json_ext["gateway_pid"].is_null());
    assert!(out_ext.contains("external process"), "{out_ext}");
    assert!(
        json_ext["port_owner"]
            .as_str()
            .unwrap()
            .contains("external process")
    );
    drop(blocker);

    // 2. A gateway managed by a DIFFERENT home occupying the port -> must still report ✗ and exit non-zero.
    let home_other = tempfile::tempdir().unwrap();
    let home_self = tempfile::tempdir().unwrap();
    let shared_guard = TcpListener::bind("127.0.0.1:0").unwrap();
    let shared_addr = shared_guard.local_addr().unwrap().to_string();
    run_in(
        home_other.path(),
        &shared_addr,
        &[
            "init",
            "--upstream",
            "http://127.0.0.1:1",
            "--listen",
            &shared_addr,
        ],
    );
    drop(shared_guard);
    run_in(home_other.path(), &shared_addr, &["up"]);
    let _guard = DownGuard(home_other.path().to_path_buf(), shared_addr.clone());

    let out_other = run_in_fail(home_self.path(), &shared_addr, &["doctor"]);
    assert!(
        out_other.contains(&format!("✗ Port {shared_addr} is already in use")),
        "other home's gateway should not be treated as this home's managed gateway:\n{out_other}"
    );
    assert!(!out_other.contains("✓ Gateway running"), "{out_other}");
    let json_other: serde_json::Value = serde_json::from_str(&run_in_fail(
        home_self.path(),
        &shared_addr,
        &["doctor", "--json"],
    ))
    .unwrap();
    assert_eq!(json_other["gateway_running"], false);
    assert!(json_other["gateway_pid"].is_null());
    assert!(
        out_other.contains("another Magpie-Rust gateway"),
        "{out_other}"
    );
    assert!(out_other.contains("magpie-rust up --listen"), "{out_other}");
    assert!(
        json_other["port_owner"]
            .as_str()
            .unwrap()
            .contains("another Magpie-Rust gateway")
    );

    // Redirects to a real gateway and oversized hello-shaped bodies must
    // not confer identity on an unrelated listener.
    let runtime = tokio::runtime::Runtime::new().unwrap();
    for (status, body) in [
        (
            axum::http::StatusCode::OK,
            r#"{"pid":42,"upstreams":[]}"#.to_string(),
        ),
        (axum::http::StatusCode::FOUND, String::new()),
        (
            axum::http::StatusCode::OK,
            format!(
                r#"{{"name":"magpie","implementation":"magpie-rust","padding":"{}"}}"#,
                "x".repeat(4096)
            ),
        ),
    ] {
        let listener = runtime
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let location = format!("http://{shared_addr}/api/hello");
        let app = axum::Router::new().route(
            "/api/hello",
            axum::routing::get(move || async move {
                (status, [(axum::http::header::LOCATION, location)], body)
            }),
        );
        let server = runtime.spawn(async move { axum::serve(listener, app).await.unwrap() });
        let output = run_in_fail(home_a.path(), &addr, &["doctor", "--offline"]);
        assert!(
            output.contains("external process") && output.contains("--listen"),
            "{output}"
        );
        assert!(!output.contains("magpie-rust down"), "{output}");
        server.abort();
    }

    run_in(home_other.path(), &shared_addr, &["down"]);
}

#[test]
fn codex_and_gemini_env_preserve_crlf_and_restore_byte_exact() {
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("MAGPIE_RUST_HOME", home.path())
            .env("MAGPIE_RUST_LISTEN", "127.0.0.1:18787")
            .args(args);
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "{args:?}: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    };

    let codex_path = home.path().join(".codex/config.toml");
    std::fs::create_dir_all(codex_path.parent().unwrap()).unwrap();
    let codex_orig = b"# User comment\r\nmodel = \"o3-mini\"\r\n\r\n[profiles.custom]\r\n# Keep me\r\nmodel = \"gpt-4.1\"\r\n";
    std::fs::write(&codex_path, codex_orig).unwrap();

    let gemini_env_path = home.path().join(".gemini/.env");
    std::fs::create_dir_all(gemini_env_path.parent().unwrap()).unwrap();
    let gemini_env_orig = b"EXISTING_VAR=keep\r\n";
    std::fs::write(&gemini_env_path, gemini_env_orig).unwrap();

    run(&[
        "provider",
        "add",
        "deepseek",
        "--api-key-env",
        "DEEPSEEK_API_KEY",
    ]);
    run(&["codex", "deepseek/deepseek-v4"]);
    run(&["gemini", "deepseek/deepseek-v4"]);

    let codex_wired = std::fs::read_to_string(&codex_path).unwrap();
    assert!(codex_wired.contains("\r\n"), "lost CRLF:\n{codex_wired:?}");
    assert!(
        !codex_wired.replace("\r\n", "").contains('\n'),
        "mixed LF into CRLF Codex TOML:\n{codex_wired:?}"
    );
    assert!(codex_wired.contains("# User comment"));
    assert!(codex_wired.contains("# Keep me"));

    let gemini_wired = std::fs::read_to_string(&gemini_env_path).unwrap();
    assert!(
        gemini_wired.contains("\r\n"),
        "lost CRLF in gemini .env:\n{gemini_wired:?}"
    );
    assert!(
        !gemini_wired.replace("\r\n", "").contains('\n'),
        "mixed LF into CRLF gemini .env:\n{gemini_wired:?}"
    );
    assert!(gemini_wired.contains("EXISTING_VAR=keep"));

    run(&["disconnect", "all"]);
    assert_eq!(std::fs::read(&codex_path).unwrap(), codex_orig);
    assert_eq!(std::fs::read(&gemini_env_path).unwrap(), gemini_env_orig);
    assert!(!home.path().join(".gemini/settings.json").exists());
}

#[test]
fn passthrough_group_and_profile_switch_preserve_passthrough_wiring() {
    let home = tempfile::tempdir().unwrap();
    let run = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("MAGPIE_RUST_HOME", home.path())
            .env("MAGPIE_RUST_LISTEN", "127.0.0.1:18788")
            .args(args);
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "{args:?}: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };

    run(&[
        "provider",
        "add",
        "claude-sub",
        "--protocol",
        "anthropic",
        "--base-url",
        "https://api.anthropic.com",
        "--auth",
        "passthrough",
    ]);
    run(&[
        "provider",
        "add",
        "deepseek",
        "--api-key-env",
        "DEEPSEEK_API_KEY",
    ]);
    run(&[
        "group",
        "add",
        "sub-fallback",
        "models=claude-sub/*,deepseek/deepseek-chat",
        "routing=failover",
    ]);

    // Single-step binding of a passthrough-primary group must use passthrough wiring
    // (preserve client auth and model instead of injecting ANTHROPIC_MODEL / fake token).
    let bind_out = run(&["claude", "group/sub-fallback"]);
    assert!(bind_out.contains("passthrough"), "{bind_out}");

    let claude_path = home.path().join(".claude/settings.json");
    let read_claude_env = || -> serde_json::Value {
        serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&claude_path).unwrap())
            .unwrap()["env"]
            .clone()
    };
    let env_sub = read_claude_env();
    assert_eq!(env_sub["ANTHROPIC_BASE_URL"], "http://127.0.0.1:18788");
    assert!(env_sub.get("ANTHROPIC_MODEL").is_none(), "{env_sub}");
    assert!(env_sub.get("ANTHROPIC_AUTH_TOKEN").is_none(), "{env_sub}");

    run(&["save", "sub-mode"]);
    run(&["claude", "deepseek/deepseek-chat"]);
    let env_api = read_claude_env();
    assert_eq!(env_api["ANTHROPIC_MODEL"], "deepseek/deepseek-chat");
    assert_eq!(env_api["ANTHROPIC_AUTH_TOKEN"], "magpie-rust-local");

    // Switching back to the saved passthrough profile must restore passthrough wiring.
    run(&["use", "sub-mode"]);
    let env_restored = read_claude_env();
    assert_eq!(env_restored["ANTHROPIC_BASE_URL"], "http://127.0.0.1:18788");
    assert!(
        env_restored.get("ANTHROPIC_MODEL").is_none(),
        "profile switch leaked ANTHROPIC_MODEL into passthrough wiring: {env_restored}"
    );
    assert!(
        env_restored.get("ANTHROPIC_AUTH_TOKEN").is_none(),
        "profile switch leaked ANTHROPIC_AUTH_TOKEN into passthrough wiring: {env_restored}"
    );
}

#[test]
fn up_surfaces_port_conflict_reason_in_stderr() {
    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    let blocker = TcpListener::bind("127.0.0.1:0").unwrap();
    let listen = blocker.local_addr().unwrap().to_string();

    let mut init_cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    for (k, _) in std::env::vars() {
        if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
            init_cmd.env_remove(k);
        }
    }
    let init_out = init_cmd
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("MAGPIE_RUST_HOME", home.path())
        .args([
            "init",
            "--upstream",
            "http://127.0.0.1:1",
            "--listen",
            &listen,
        ])
        .output()
        .unwrap();
    assert!(init_out.status.success());

    let mut up_cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    for (k, _) in std::env::vars() {
        if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
            up_cmd.env_remove(k);
        }
    }
    let up_out = up_cmd
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("MAGPIE_RUST_HOME", home.path())
        .env("MAGPIE_RUST_LISTEN", &listen)
        .arg("up")
        .output()
        .unwrap();
    assert!(!up_out.status.success());
    let stderr = String::from_utf8_lossy(&up_out.stderr);
    assert!(
        stderr.contains("already in use"),
        "expected port conflict reason directly in `up` stderr, got:\n{stderr}"
    );
    assert!(
        stderr.contains("external process") && stderr.contains("--listen"),
        "{stderr}"
    );
    assert!(!stderr.contains("magpie-rust down"), "{stderr}");
    drop(blocker);
}

#[test]
fn connect_rejects_readonly_config_in_cjk_space_home_and_recovers_after_chmod() {
    let base = tempfile::tempdir().unwrap();
    let home = base.path().join("测试 用户");
    let codex_dir = home.join(".codex");
    fs::create_dir_all(&codex_dir).unwrap();
    let codex_cfg = codex_dir.join("config.toml");
    let original = b"# CJK path test\r\nmodel = \"gpt-orig\"\r\n";
    fs::write(&codex_cfg, original).unwrap();

    let mut ro = fs::metadata(&codex_cfg).unwrap().permissions();
    ro.set_readonly(true);
    fs::set_permissions(&codex_cfg, ro).unwrap();

    let run_cmd = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_")
                || k.starts_with("CODEX_")
                || k == "CLAUDE_CONFIG_DIR"
                || k == "XDG_CONFIG_HOME"
                || k == "APPDATA"
            {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", &home)
            .env("USERPROFILE", &home)
            .env("MAGPIE_RUST_HOME", &home)
            .env("CODEX_HOME", &codex_dir)
            .env("MAGPIE_RUST_LISTEN", "127.0.0.1:18791")
            .args(args)
            .output()
            .unwrap()
    };

    let list_codex = || {
        let mut names: Vec<String> = fs::read_dir(&codex_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };

    // 1. `connect codex` must fail clearly on read-only config.toml and leave zero artifacts.
    let ro_connect = run_cmd(&["connect", "codex"]);
    assert!(
        !ro_connect.status.success(),
        "connect codex unexpectedly succeeded on read-only file: stdout={} stderr={}",
        String::from_utf8_lossy(&ro_connect.stdout),
        String::from_utf8_lossy(&ro_connect.stderr),
    );
    let ro_err = String::from_utf8_lossy(&ro_connect.stderr);
    assert!(
        ro_err.contains("read-only") || ro_err.contains("not writable"),
        "expected read-only error message, got:\n{ro_err}"
    );
    assert_eq!(list_codex(), vec!["config.toml".to_owned()]);
    assert_eq!(fs::read(&codex_cfg).unwrap(), original);
    assert!(fs::metadata(&codex_cfg).unwrap().permissions().readonly());

    // 2. Direct target binding (`codex <provider>/<model>`) must also fail cleanly on read-only file.
    let prov = run_cmd(&[
        "provider",
        "add",
        "p1",
        "--protocol",
        "openai-responses",
        "--base-url",
        "http://127.0.0.1:1",
        "--api-key-env",
        "DUMMY_KEY",
        "--models",
        "gpt-5.5",
    ]);
    assert!(prov.status.success());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert!(
            ro_err.contains(&format!("chmod u+w '{}'", codex_cfg.display())),
            "{ro_err}"
        );
        let claude = home.join(".claude/settings.json");
        fs::create_dir_all(claude.parent().unwrap()).unwrap();
        fs::write(&claude, "{}").unwrap();
        fs::set_permissions(&claude, fs::Permissions::from_mode(0o444)).unwrap();
        let registry = home.join(".config/magpie-rust/magpie.json");
        fs::set_permissions(&registry, fs::Permissions::from_mode(0o644)).unwrap();
        let connect = run_cmd(&["connect", "claude"]);
        let fix = format!("chmod u+w '{}'", claude.display());
        assert!(!connect.status.success());
        assert!(String::from_utf8_lossy(&connect.stderr).contains(&fix));
        let doc = run_cmd(&["doctor", "--offline"]);
        let human = String::from_utf8_lossy(&doc.stdout);
        assert!(
            human.contains(&fix) && human.contains("read-only"),
            "{human}"
        );
        assert!(
            human.contains(&format!("chmod 600 '{}'", registry.display())),
            "{human}"
        );
        let json = run_cmd(&["doctor", "--offline", "--json"]);
        let report: serde_json::Value = serde_json::from_slice(&json.stdout).unwrap();
        assert!(
            report["client_write_errors"]["claude"].is_string(),
            "{report}"
        );
        assert_eq!(fs::read(&claude).unwrap(), b"{}");
        fs::set_permissions(&claude, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let ro_bind = run_cmd(&["codex", "p1/gpt-5.5"]);
    assert!(!ro_bind.status.success());
    assert_eq!(list_codex(), vec!["config.toml".to_owned()]);
    assert_eq!(fs::read(&codex_cfg).unwrap(), original);

    // 3. Restoring write permissions lets `connect codex` succeed and `disconnect all` restore byte-for-byte.
    let mut rw = fs::metadata(&codex_cfg).unwrap().permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        rw.set_mode(0o644);
    }
    #[cfg(not(unix))]
    {
        rw.set_readonly(false);
    }
    fs::set_permissions(&codex_cfg, rw).unwrap();

    let ok_connect = run_cmd(&["connect", "codex"]);
    assert!(
        ok_connect.status.success(),
        "connect codex failed after chmod writable: {}",
        String::from_utf8_lossy(&ok_connect.stderr)
    );
    assert_ne!(fs::read(&codex_cfg).unwrap(), original);

    let ok_disconnect = run_cmd(&["disconnect", "all"]);
    assert!(
        ok_disconnect.status.success(),
        "disconnect all failed: {}",
        String::from_utf8_lossy(&ok_disconnect.stderr)
    );
    assert_eq!(list_codex(), vec!["config.toml".to_owned()]);
    assert_eq!(fs::read(&codex_cfg).unwrap(), original);
}

#[test]
fn up_recovers_from_stale_pid_lease_after_sigkill() {
    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    let listen_guard = TcpListener::bind("127.0.0.1:0").unwrap();
    let listen = listen_guard.local_addr().unwrap().to_string();
    drop(listen_guard);

    let run_env = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        let out = cmd
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("MAGPIE_RUST_HOME", home.path())
            .env("MAGPIE_RUST_LISTEN", &listen)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };

    run_env(&[
        "init",
        "--upstream",
        "http://127.0.0.1:1",
        "--listen",
        &listen,
    ]);
    struct DownGuard(std::path::PathBuf, String);
    impl Drop for DownGuard {
        fn drop(&mut self) {
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
            for (k, _) in std::env::vars() {
                if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                    cmd.env_remove(k);
                }
            }
            let _ = cmd
                .env("HOME", &self.0)
                .env("USERPROFILE", &self.0)
                .env("MAGPIE_RUST_HOME", &self.0)
                .env("MAGPIE_RUST_LISTEN", &self.1)
                .arg("down")
                .output();
        }
    }

    run_env(&["up"]);
    let _guard = DownGuard(home.path().to_path_buf(), listen.clone());

    let pid_file = home.path().join(".config/magpie-rust/magpie-rust.pid");
    let old_pid: u64 = fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();

    // Force-kill the managed gateway abruptly so it cannot clean up its `.pid` lease.
    #[cfg(unix)]
    let kill_status = Command::new("kill")
        .args(["-9", &old_pid.to_string()])
        .status()
        .unwrap();
    #[cfg(windows)]
    let kill_status = Command::new("taskkill")
        .args(["/F", "/PID", &old_pid.to_string()])
        .status()
        .unwrap();
    assert!(kill_status.success(), "failed to force-kill PID {old_pid}");

    // Wait briefly for OS to release the socket and file lock.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        if TcpListener::bind(&listen).is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(
        pid_file.exists(),
        "stale pid file should still exist before recovery"
    );

    // `magpie-rust up` must detect the stale lease, clean it up, and restart cleanly.
    let recovered = run_env(&["up"]);
    assert!(
        recovered.contains("Running"),
        "expected fresh start after SIGKILL, got: {recovered}"
    );
    let status: serde_json::Value = serde_json::from_str(&run_env(&["status", "--json"])).unwrap();
    assert_eq!(status["running"], true);
    let new_pid = status["pid"].as_u64().unwrap();
    assert_ne!(new_pid, old_pid);
    assert_eq!(
        fs::read_to_string(&pid_file).unwrap().trim(),
        new_pid.to_string()
    );

    run_env(&["down"]);
    assert!(!pid_file.exists());
}

#[test]
fn connect_profile_use_and_disconnect_preserve_permissions_for_all_clients() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();

    let codex_cfg = root.join(".codex/config.toml");
    let claude_cfg = root.join(".claude/settings.json");
    let opencode_cfg = root.join(".config/opencode/opencode.json");
    let gemini_cfg = root.join(".gemini/settings.json");
    let gemini_env = root.join(".gemini/.env");

    for p in [
        &codex_cfg,
        &claude_cfg,
        &opencode_cfg,
        &gemini_cfg,
        &gemini_env,
    ] {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
    }

    let orig_codex = b"# Codex\nmodel = \"gpt-orig\"\n";
    let orig_claude = b"{\n  \"theme\": \"dark\"\n}\n";
    let orig_opencode = b"{\n  \"model\": \"orig/m\"\n}\n";
    let orig_gemini = b"{\n  \"selectedAuthType\": \"gemini-api-key\"\n}\n";
    let orig_gemini_env = b"CUSTOM_VAR=1\n";

    fs::write(&codex_cfg, orig_codex).unwrap();
    fs::write(&claude_cfg, orig_claude).unwrap();
    fs::write(&opencode_cfg, orig_opencode).unwrap();
    fs::write(&gemini_cfg, orig_gemini).unwrap();
    fs::write(&gemini_env, orig_gemini_env).unwrap();

    #[cfg(unix)]
    let set_mode = |p: &std::path::Path, mode: u32| {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
    };
    #[cfg(unix)]
    let get_mode = |p: &std::path::Path| -> u32 {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(p).unwrap().permissions().mode() & 0o777
    };

    #[cfg(unix)]
    {
        set_mode(&codex_cfg, 0o644);
        set_mode(&claude_cfg, 0o640);
        set_mode(&opencode_cfg, 0o644);
        set_mode(&gemini_cfg, 0o640);
        set_mode(&gemini_env, 0o640);
    }

    let run_cmd = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_")
                || k.starts_with("CODEX_")
                || k.starts_with("CLAUDE_")
                || k.starts_with("OPENCODE_")
                || k.starts_with("GEMINI_")
                || k == "XDG_CONFIG_HOME"
                || k == "APPDATA"
            {
                cmd.env_remove(k);
            }
        }
        let out = cmd
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("MAGPIE_RUST_HOME", root)
            .env("MAGPIE_RUST_LISTEN", "127.0.0.1:18792")
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };

    let targets: [(&std::path::Path, &[u8], u32); 5] = [
        (&codex_cfg, orig_codex, 0o644),
        (&claude_cfg, orig_claude, 0o640),
        (&opencode_cfg, orig_opencode, 0o644),
        (&gemini_cfg, orig_gemini, 0o640),
        (&gemini_env, orig_gemini_env, 0o640),
    ];

    #[cfg(unix)]
    let assert_modes_and_sidecars = |stage: &str| {
        for (path, _, expected) in targets {
            let actual = get_mode(path);
            assert_eq!(
                actual,
                expected,
                "{stage}: {} mode changed (expected {:o}, got {:o})",
                path.display(),
                expected,
                actual
            );
            for suffix in [".magpie-rust.bak", ".magpie-rust.json"] {
                let mut sidecar = path.as_os_str().to_owned();
                sidecar.push(suffix);
                let sidecar_path = std::path::PathBuf::from(sidecar);
                let sm = get_mode(&sidecar_path);
                assert_eq!(
                    sm & !expected,
                    0,
                    "{stage}: sidecar {} mode {:o} is wider than original {:o}",
                    sidecar_path.display(),
                    sm,
                    expected
                );
                assert_eq!(
                    sm & 0o077,
                    0,
                    "{stage}: sidecar {} should not expose group/other bits (got {:o})",
                    sidecar_path.display(),
                    sm
                );
            }
        }
    };

    // 1. `connect all` preserves every client config's permissions and keeps backups/markers <= original.
    run_cmd(&[
        "init",
        "--upstream",
        "http://127.0.0.1:1",
        "--listen",
        "127.0.0.1:18792",
    ]);
    run_cmd(&["connect", "all"]);
    #[cfg(unix)]
    assert_modes_and_sidecars("after connect all");

    // 2. Direct agent bindings + `save` + `use <profile>` keep permissions intact across all 4 clients.
    run_cmd(&[
        "provider",
        "add",
        "pa",
        "--protocol",
        "anthropic",
        "--base-url",
        "http://127.0.0.1:1",
        "--api-key-env",
        "KEY_A",
        "--models",
        "m-a",
    ]);
    run_cmd(&[
        "provider",
        "add",
        "pb",
        "--protocol",
        "openai-responses",
        "--base-url",
        "http://127.0.0.1:1",
        "--api-key-env",
        "KEY_B",
        "--models",
        "m-b",
    ]);
    run_cmd(&["claude", "pa/m-a"]);
    run_cmd(&["codex", "pb/m-b"]);
    run_cmd(&["opencode", "pb/m-b"]);
    run_cmd(&["gemini", "pa/m-a"]);
    run_cmd(&["save", "prof-a"]);
    #[cfg(unix)]
    assert_modes_and_sidecars("after binding prof-a");

    run_cmd(&["claude", "pb/m-b"]);
    run_cmd(&["codex", "pa/m-a"]);
    run_cmd(&["opencode", "pa/m-a"]);
    run_cmd(&["gemini", "pb/m-b"]);
    run_cmd(&["save", "prof-b"]);
    #[cfg(unix)]
    assert_modes_and_sidecars("after binding prof-b");

    run_cmd(&["use", "prof-a"]);
    #[cfg(unix)]
    assert_modes_and_sidecars("after use prof-a");

    run_cmd(&["use", "prof-b"]);
    #[cfg(unix)]
    assert_modes_and_sidecars("after use prof-b");

    // 3. `disconnect all` restores both exact original bytes AND exact original permissions.
    run_cmd(&["disconnect", "all"]);
    for (path, orig_bytes, expected) in targets {
        assert_eq!(
            fs::read(path).unwrap(),
            orig_bytes,
            "{} bytes not restored",
            path.display()
        );
        #[cfg(unix)]
        assert_eq!(
            get_mode(path),
            expected,
            "{} mode not restored after disconnect (expected {:o}, got {:o})",
            path.display(),
            expected,
            get_mode(path)
        );
        #[cfg(not(unix))]
        let _ = expected;
    }

    // 4. Newly created client file (did not exist before connect) keeps 0600 on Unix and is removed on disconnect.
    fs::remove_file(&claude_cfg).unwrap();
    run_cmd(&["connect", "claude"]);
    assert!(claude_cfg.exists());
    #[cfg(unix)]
    assert_eq!(get_mode(&claude_cfg), 0o600);
    run_cmd(&["disconnect", "claude"]);
    assert!(!claude_cfg.exists());
}

#[cfg(unix)]
#[test]
fn registry_writes_follow_relative_links_and_reject_invalid_targets() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    let home = tempfile::tempdir().unwrap();
    let config = home.path().join("config");
    let registry = config.join("magpie-rust/magpie.json");
    let alias = home.path().join("alias");
    let target = home.path().join("中文 路径/magpie.json");
    let add = |name: &str, option: &str| {
        Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
            .env_clear()
            .env("HOME", home.path())
            .env("XDG_CONFIG_HOME", &config)
            .args([
                "provider",
                "add",
                name,
                "--base-url",
                "http://127.0.0.1:9",
                option,
                "TEST",
            ])
            .output()
            .unwrap()
    };
    assert!(add("alpha", "--api-key-env").status.success());
    fs::create_dir(target.parent().unwrap()).unwrap();
    fs::rename(&registry, &target).unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
    symlink("中文 路径/magpie.json", &alias).unwrap();
    symlink("../../alias", &registry).unwrap();
    let inode = fs::metadata(&target).unwrap().ino();
    let result = add("beta", "--api-key-env");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let meta = fs::metadata(&target).unwrap();
    assert_ne!(inode, meta.ino());
    assert_eq!(meta.mode() & 0o777, 0o640);
    let bytes = fs::read(&target).unwrap();
    let reg: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(reg["providers"]["alpha"]["name"], "alpha");
    assert_eq!(reg["providers"]["beta"]["name"], "beta");
    // Adding a stored key tightens the replacement without replacing either link.
    assert!(add("private", "--api-key").status.success());
    assert_eq!(fs::metadata(&target).unwrap().mode() & 0o777, 0o600);
    let bytes = fs::read(&target).unwrap();
    let reg: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(reg["providers"]["private"]["api_key"], "TEST");
    fs::set_permissions(&target, fs::Permissions::from_mode(0o444)).unwrap();
    let result = add("gamma", "--api-key-env");
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("read-only"));
    assert_eq!(fs::read(&target).unwrap(), bytes);
    fs::remove_file(&target).unwrap();
    let result = add("delta", "--api-key-env");
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("dangling symlink"));
    assert!(!target.exists());
    assert_eq!(
        fs::read_link(&registry).unwrap(),
        std::path::Path::new("../../alias")
    );
    assert_eq!(
        fs::read_link(&alias).unwrap(),
        std::path::Path::new("中文 路径/magpie.json")
    );
}

#[cfg(unix)]
#[test]
fn connect_and_disconnect_preserve_dotfiles_symlinks_and_reject_dangling_symlinks() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let dotfiles = root.join("dotfiles");
    fs::create_dir_all(&dotfiles).unwrap();
    fs::create_dir_all(root.join(".codex")).unwrap();
    fs::create_dir_all(root.join(".claude")).unwrap();

    let codex_target = dotfiles.join("codex-config.toml");
    let claude_target = dotfiles.join("claude-settings.json");
    let codex_link = root.join(".codex/config.toml");
    let claude_link = root.join(".claude/settings.json");

    let orig_codex = b"# dotfiles codex\nmodel = \"gpt-5.2\"\n";
    let orig_claude = b"{\n  \"env\": {\n    \"KEEP\": \"1\"\n  }\n}\n";
    fs::write(&codex_target, orig_codex).unwrap();
    fs::write(&claude_target, orig_claude).unwrap();
    fs::set_permissions(&codex_target, fs::Permissions::from_mode(0o644)).unwrap();
    fs::set_permissions(&claude_target, fs::Permissions::from_mode(0o640)).unwrap();

    // Test both an absolute symlink and a relative symlink.
    let claude_rel = std::path::PathBuf::from("../dotfiles/claude-settings.json");
    symlink(&codex_target, &codex_link).unwrap();
    symlink(&claude_rel, &claude_link).unwrap();

    let run_raw = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_")
                || k.starts_with("CODEX_")
                || k.starts_with("CLAUDE_")
                || k.starts_with("OPENCODE_")
                || k.starts_with("GEMINI_")
                || k == "XDG_CONFIG_HOME"
                || k == "APPDATA"
            {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", root)
            .env("USERPROFILE", root)
            .env("MAGPIE_RUST_HOME", root)
            .env("MAGPIE_RUST_LISTEN", "127.0.0.1:18793")
            .args(args)
            .output()
            .unwrap()
    };

    // 1. Connect both symlinked configs and verify symlinks remain symlinks while targets update.
    for client in ["codex", "claude"] {
        let out = run_raw(&["connect", client]);
        assert!(
            out.status.success(),
            "connect {client} failed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    assert!(
        fs::symlink_metadata(&codex_link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(
        fs::symlink_metadata(&claude_link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read_link(&codex_link).unwrap(), codex_target);
    assert_eq!(fs::read_link(&claude_link).unwrap(), claude_rel);
    assert!(
        fs::read_to_string(&codex_target)
            .unwrap()
            .contains("http://127.0.0.1:18793/v1")
    );
    assert!(
        fs::read_to_string(&claude_target)
            .unwrap()
            .contains("http://127.0.0.1:18793")
    );
    assert_eq!(
        fs::metadata(&codex_target).unwrap().permissions().mode() & 0o777,
        0o644
    );
    assert_eq!(
        fs::metadata(&claude_target).unwrap().permissions().mode() & 0o777,
        0o640
    );

    // Doctor reports both connected.
    let doc = run_raw(&["doctor", "--clients-only", "--json"]);
    assert!(
        doc.status.success(),
        "{}",
        String::from_utf8_lossy(&doc.stderr)
    );
    let doc_json: serde_json::Value = serde_json::from_slice(&doc.stdout).unwrap();
    assert_eq!(doc_json["clients"]["codex"], true);
    assert_eq!(doc_json["clients"]["claude"], true);

    // 2. Disconnect all restores exact target bytes & permissions while preserving symlinks.
    let disc = run_raw(&["disconnect", "all"]);
    assert!(
        disc.status.success(),
        "disconnect all failed: stdout={} stderr={}",
        String::from_utf8_lossy(&disc.stdout),
        String::from_utf8_lossy(&disc.stderr)
    );
    assert!(
        fs::symlink_metadata(&codex_link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(
        fs::symlink_metadata(&claude_link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read_link(&codex_link).unwrap(), codex_target);
    assert_eq!(fs::read_link(&claude_link).unwrap(), claude_rel);
    assert_eq!(fs::read(&codex_target).unwrap(), orig_codex);
    assert_eq!(fs::read(&claude_target).unwrap(), orig_claude);
    assert_eq!(
        fs::metadata(&codex_target).unwrap().permissions().mode() & 0o777,
        0o644
    );
    assert_eq!(
        fs::metadata(&claude_target).unwrap().permissions().mode() & 0o777,
        0o640
    );

    // 3. Read-only symlink target is rejected cleanly without mutating target or creating sidecars.
    fs::set_permissions(&codex_target, fs::Permissions::from_mode(0o444)).unwrap();
    let ro = run_raw(&["connect", "codex"]);
    assert!(!ro.status.success());
    let ro_err = String::from_utf8_lossy(&ro.stderr);
    assert!(ro_err.contains("read-only"), "stderr={ro_err}");
    assert_eq!(fs::read(&codex_target).unwrap(), orig_codex);
    assert!(!root.join(".codex/config.toml.magpie-rust.bak").exists());
    fs::set_permissions(&codex_target, fs::Permissions::from_mode(0o644)).unwrap();

    // 4. Dangling symlink fails cleanly with a readable error and leaves symlink untouched.
    fs::remove_file(&codex_link).unwrap();
    let missing_target = dotfiles.join("missing.toml");
    symlink(&missing_target, &codex_link).unwrap();
    let dangling = run_raw(&["connect", "codex"]);
    assert!(!dangling.status.success());
    let dang_err = String::from_utf8_lossy(&dangling.stderr);
    assert!(
        dang_err.contains("dangling symlink") && dang_err.contains("does not exist"),
        "expected friendly dangling symlink error, got: {dang_err}"
    );
    assert!(
        fs::symlink_metadata(&codex_link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(!missing_target.exists());

    // 5. Symlink pointing to a directory fails cleanly without panic.
    fs::remove_file(&codex_link).unwrap();
    symlink(&dotfiles, &codex_link).unwrap();
    let dir_link = run_raw(&["connect", "codex"]);
    assert!(!dir_link.status.success());
    let dir_err = String::from_utf8_lossy(&dir_link.stderr);
    assert!(
        dir_err.contains("points to a non-file"),
        "expected non-file symlink error, got: {dir_err}"
    );
}

#[test]
fn concurrent_connect_same_and_different_clients_is_serialized_and_restores_cleanly() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    let codex_cfg = root.join(".codex/config.toml");
    let claude_cfg = root.join(".claude/settings.json");
    fs::create_dir_all(codex_cfg.parent().unwrap()).unwrap();
    fs::create_dir_all(claude_cfg.parent().unwrap()).unwrap();

    let orig_codex = b"# concurrent codex\nmodel = \"gpt-5.2\"\n";
    let orig_claude = b"{\n  \"env\": {\n    \"CONCURRENT\": \"1\"\n  }\n}\n";

    let spawn_connect = |client: &str| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_")
                || k.starts_with("CODEX_")
                || k.starts_with("CLAUDE_")
                || k.starts_with("OPENCODE_")
                || k.starts_with("GEMINI_")
                || k == "XDG_CONFIG_HOME"
                || k == "APPDATA"
            {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", root)
            .env("USERPROFILE", root)
            .env("MAGPIE_RUST_HOME", root)
            .env("MAGPIE_RUST_LISTEN", "127.0.0.1:18794")
            .args(["connect", client])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    };

    let run_disconnect_all = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_")
                || k.starts_with("CODEX_")
                || k.starts_with("CLAUDE_")
                || k.starts_with("OPENCODE_")
                || k.starts_with("GEMINI_")
                || k == "XDG_CONFIG_HOME"
                || k == "APPDATA"
            {
                cmd.env_remove(k);
            }
        }
        let out = cmd
            .env("HOME", root)
            .env("USERPROFILE", root)
            .env("MAGPIE_RUST_HOME", root)
            .env("MAGPIE_RUST_LISTEN", "127.0.0.1:18794")
            .args(["disconnect", "all"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "disconnect all failed: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    };

    // 1. Concurrent connect codex + connect claude
    fs::write(&codex_cfg, orig_codex).unwrap();
    fs::write(&claude_cfg, orig_claude).unwrap();
    let p_codex = spawn_connect("codex");
    let p_claude = spawn_connect("claude");
    let o_codex = p_codex.wait_with_output().unwrap();
    let o_claude = p_claude.wait_with_output().unwrap();
    assert!(
        o_codex.status.success(),
        "codex failed: {}",
        String::from_utf8_lossy(&o_codex.stderr)
    );
    assert!(
        o_claude.status.success(),
        "claude failed: {}",
        String::from_utf8_lossy(&o_claude.stderr)
    );
    let parsed: serde_json::Value =
        serde_json::from_slice(&fs::read(&claude_cfg).unwrap()).unwrap();
    assert_eq!(
        parsed["env"]["ANTHROPIC_BASE_URL"],
        "http://127.0.0.1:18794"
    );
    run_disconnect_all();
    assert_eq!(fs::read(&codex_cfg).unwrap(), orig_codex);
    assert_eq!(fs::read(&claude_cfg).unwrap(), orig_claude);

    // 2. Concurrent connect on the SAME client twice (5 rounds each for codex and claude)
    for round in 0..5 {
        fs::write(&codex_cfg, orig_codex).unwrap();
        fs::write(&claude_cfg, orig_claude).unwrap();

        let a = spawn_connect("codex");
        let b = spawn_connect("codex");
        let oa = a.wait_with_output().unwrap();
        let ob = b.wait_with_output().unwrap();
        assert!(
            oa.status.success() && ob.status.success(),
            "round {round} codex x2 failed: a={} b={}",
            String::from_utf8_lossy(&oa.stderr),
            String::from_utf8_lossy(&ob.stderr)
        );

        let c = spawn_connect("claude");
        let d = spawn_connect("claude");
        let oc = c.wait_with_output().unwrap();
        let od = d.wait_with_output().unwrap();
        assert!(
            oc.status.success() && od.status.success(),
            "round {round} claude x2 failed: c={} d={}",
            String::from_utf8_lossy(&oc.stderr),
            String::from_utf8_lossy(&od.stderr)
        );

        run_disconnect_all();
        assert_eq!(fs::read(&codex_cfg).unwrap(), orig_codex);
        assert_eq!(fs::read(&claude_cfg).unwrap(), orig_claude);
    }
}

#[test]
fn up_listen_flag_precedence_and_port_conflict_commands() {
    struct DownGuard(std::path::PathBuf);
    impl Drop for DownGuard {
        fn drop(&mut self) {
            let _ = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
                .arg("--home")
                .arg(&self.0)
                .arg("down")
                .output();
        }
    }

    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();

    // Reserve both the configured port and its neighbor. Other processes can
    // also occupy later ports, so check the actual suggestion in each output.
    let (blocker, _neighbor) = (0..64)
        .find_map(|_| {
            let first = TcpListener::bind("127.0.0.1:0").unwrap();
            let next = first.local_addr().unwrap().port().checked_add(1)?;
            let second = TcpListener::bind(("127.0.0.1", next)).ok()?;
            Some((first, second))
        })
        .expect("two adjacent loopback ports");
    let busy_addr = blocker.local_addr().unwrap();
    let busy_str = busy_addr.to_string();

    let free_guard_a = TcpListener::bind("127.0.0.1:0").unwrap();
    let free_addr_a = free_guard_a.local_addr().unwrap().to_string();
    let free_guard_b = TcpListener::bind("127.0.0.1:0").unwrap();
    let free_addr_b = free_guard_b.local_addr().unwrap().to_string();
    drop(free_guard_a);
    drop(free_guard_b);

    let run_cmd = |extra_env: &[(&str, &str)], args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("MAGPIE_RUST_HOME", home.path());
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        cmd.args(args).output().unwrap()
    };

    // Configure magpie-rust.env to point at the busy port.
    let init_out = run_cmd(
        &[],
        &[
            "init",
            "--upstream",
            "http://127.0.0.1:1",
            "--listen",
            &busy_str,
        ],
    );
    assert!(init_out.status.success());

    let check_hint = |output: &str| {
        let arg = output
            .split_once("`magpie-rust up --listen ")
            .and_then(|(_, rest)| rest.split_once('`'))
            .unwrap_or_else(|| panic!("missing up command: {output}"))
            .0;
        let addr = if cfg!(windows) {
            arg
        } else {
            arg.strip_prefix('\'')
                .and_then(|s| s.strip_suffix('\''))
                .unwrap_or_else(|| panic!("unquoted address: {arg}"))
        };
        let suggested: std::net::SocketAddr = addr.parse().unwrap();
        assert_eq!(suggested.ip(), busy_addr.ip());
        assert!((2..=32).contains(&suggested.port().saturating_sub(busy_addr.port())));
        TcpListener::bind(suggested).expect("suggested port must be bindable");
    };

    // 1. Port occupied -> `up` stderr and `doctor` both suggest copy-pasteable `magpie-rust up --listen ...`.
    let up_conflict = run_cmd(&[], &["up"]);
    assert!(!up_conflict.status.success());
    let up_stderr = String::from_utf8_lossy(&up_conflict.stderr);
    check_hint(&up_stderr);

    let doc_out = run_cmd(&[], &["doctor"]);
    assert!(
        !doc_out.status.success(),
        "doctor should exit non-zero on port conflict (✗ error)"
    );
    let doc_stdout = String::from_utf8_lossy(&doc_out.stdout);
    check_hint(&doc_stdout);

    // 2. `--listen` flag overrides BOTH `MAGPIE_RUST_LISTEN` env var and config file.
    let up_flag = run_cmd(
        &[("MAGPIE_RUST_LISTEN", &busy_str)],
        &["up", "--listen", &free_addr_a],
    );
    let _guard = DownGuard(home.path().to_path_buf());
    assert!(
        up_flag.status.success(),
        "`up --listen` failed: stdout={} stderr={}",
        String::from_utf8_lossy(&up_flag.stdout),
        String::from_utf8_lossy(&up_flag.stderr)
    );
    let up_flag_stdout = String::from_utf8_lossy(&up_flag.stdout);
    assert!(
        up_flag_stdout.contains(&format!("Running http://{free_addr_a}")),
        "{up_flag_stdout}"
    );
    // Verify `up --listen` again sees already running on that port.
    let up_again = run_cmd(
        &[("MAGPIE_RUST_LISTEN", &busy_str)],
        &["up", "--listen", &free_addr_a],
    );
    assert!(up_again.status.success());
    assert!(
        String::from_utf8_lossy(&up_again.stdout)
            .contains(&format!("Already running http://{free_addr_a}"))
    );
    assert!(run_cmd(&[], &["down"]).status.success());

    // 3. Without `--listen`, `MAGPIE_RUST_LISTEN` env var overrides config file (`busy_str`).
    let up_env = run_cmd(&[("MAGPIE_RUST_LISTEN", &free_addr_b)], &["up"]);
    assert!(
        up_env.status.success(),
        "`MAGPIE_RUST_LISTEN` override failed: stdout={} stderr={}",
        String::from_utf8_lossy(&up_env.stdout),
        String::from_utf8_lossy(&up_env.stderr)
    );
    assert!(
        String::from_utf8_lossy(&up_env.stdout).contains(&format!("Running http://{free_addr_b}"))
    );
    assert!(run_cmd(&[], &["down"]).status.success());
    drop(blocker);
}

#[test]
fn doctor_next_steps_priority_up_and_missing_api_key_env() {
    struct DownGuard(std::path::PathBuf, String);
    impl Drop for DownGuard {
        fn drop(&mut self) {
            let _ = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
                .env("MAGPIE_RUST_LISTEN", &self.1)
                .arg("--home")
                .arg(&self.0)
                .arg("down")
                .output();
        }
    }

    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    let mock_upstream = TcpListener::bind("127.0.0.1:0").unwrap();
    let upstream_url = format!("http://{}", mock_upstream.local_addr().unwrap());
    let listen_guard = TcpListener::bind("127.0.0.1:0").unwrap();
    let listen = listen_guard.local_addr().unwrap().to_string();
    drop(listen_guard);

    let run_cmd = |extra_env: &[(&str, &str)], remove_env: &[&str], args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        for k in remove_env {
            cmd.env_remove(k);
        }
        cmd.env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("MAGPIE_RUST_HOME", home.path())
            .env("MAGPIE_RUST_LISTEN", &listen);
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let out = cmd.args(args).output().unwrap();
        assert!(
            out.status.success(),
            "{args:?}: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };

    // 1. Empty HOME: recommends `magpie-rust setup` first, then `provider add`, never `connect`.
    //    Unconfigured home prints `✗ No upstream or provider configured` and exits non-zero.
    let empty_doc_out = {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("MAGPIE_RUST_HOME", home.path())
            .env("MAGPIE_RUST_LISTEN", &listen)
            .env_remove("TEST_DOCTOR_API_KEY")
            .args(["doctor"])
            .output()
            .unwrap()
    };
    assert!(
        !empty_doc_out.status.success(),
        "empty home doctor should exit non-zero"
    );
    let empty_doc = String::from_utf8(empty_doc_out.stdout).unwrap();
    let setup_pos = empty_doc.find("magpie-rust setup").expect(&empty_doc);
    let add_pos = empty_doc
        .find("magpie-rust provider add")
        .expect(&empty_doc);
    assert!(setup_pos < add_pos, "{empty_doc}");
    assert!(
        !empty_doc.contains("magpie-rust connect"),
        "doctor should not suggest deprecated connect:\n{empty_doc}"
    );

    // 2. Add provider with --api-key-env TEST_DOCTOR_API_KEY and wire claude, while env var is unset & gateway stopped.
    run_cmd(
        &[],
        &["TEST_DOCTOR_API_KEY"],
        &[
            "provider",
            "add",
            "demo",
            "--protocol",
            "anthropic",
            "--base-url",
            &upstream_url,
            "--api-key-env",
            "TEST_DOCTOR_API_KEY",
            "--models",
            "claude-opus-5-5",
        ],
    );
    run_cmd(
        &[],
        &["TEST_DOCTOR_API_KEY"],
        &["claude", "demo/claude-opus-5-5"],
    );

    let missing_doc = run_cmd(&[], &["TEST_DOCTOR_API_KEY"], &["doctor"]);
    assert!(
        missing_doc.contains("! demo")
            && missing_doc.contains("missing env var TEST_DOCTOR_API_KEY"),
        "expected missing env var warning instead of green check:\n{missing_doc}"
    );
    assert!(
        !missing_doc.contains(&format!("✓ demo  {upstream_url}")),
        "upstream with missing api-key-env must not get a green check:\n{missing_doc}"
    );
    assert!(
        missing_doc.contains("export TEST_DOCTOR_API_KEY="),
        "expected export hint in Next steps:\n{missing_doc}"
    );
    assert!(
        missing_doc.contains("  magpie-rust up\n"),
        "expected `magpie-rust up` in Next steps when gateway is stopped:\n{missing_doc}"
    );
    assert!(
        !missing_doc.contains("magpie-rust connect"),
        "{missing_doc}"
    );

    let missing_json: serde_json::Value = serde_json::from_str(&run_cmd(
        &[],
        &["TEST_DOCTOR_API_KEY"],
        &["doctor", "--json"],
    ))
    .unwrap();
    assert_eq!(
        missing_json["upstreams"][0]["api_key_env"],
        "TEST_DOCTOR_API_KEY"
    );
    assert_eq!(missing_json["upstreams"][0]["api_key_env_set"], false);
    assert_eq!(
        missing_json["upstreams"][0]["missing_api_key_env"],
        "TEST_DOCTOR_API_KEY"
    );
    assert_eq!(
        missing_json["missing_api_key_envs"],
        serde_json::json!(["TEST_DOCTOR_API_KEY"])
    );

    // 3. With env var set but gateway still stopped: green check on upstream, Next steps still suggests `magpie-rust up`.
    let env_ok_doc = run_cmd(&[("TEST_DOCTOR_API_KEY", "sk-demo-123")], &[], &["doctor"]);
    assert!(
        env_ok_doc.contains(&format!("✓ demo  {upstream_url}/")),
        "{env_ok_doc}"
    );
    assert!(!env_ok_doc.contains("missing env var"), "{env_ok_doc}");
    assert!(
        env_ok_doc.contains("  magpie-rust up\n"),
        "expected `magpie-rust up` when wired client has stopped gateway:\n{env_ok_doc}"
    );

    // 4. Start gateway with env var set -> All checks passed!
    run_cmd(&[("TEST_DOCTOR_API_KEY", "sk-demo-123")], &[], &["up"]);
    let _guard = DownGuard(home.path().to_path_buf(), listen.clone());
    let healthy_doc = run_cmd(&[("TEST_DOCTOR_API_KEY", "sk-demo-123")], &[], &["doctor"]);
    assert!(
        healthy_doc.contains("All checks passed."),
        "expected All checks passed when provider, env, client, and gateway are healthy:\n{healthy_doc}"
    );
    run_cmd(&[("TEST_DOCTOR_API_KEY", "sk-demo-123")], &[], &["down"]);
    drop(mock_upstream);
}

#[test]
fn disconnect_all_distinguishes_restored_vs_skipped_clients() {
    let home = tempfile::tempdir().unwrap();
    let claude_path = home.path().join(".claude/settings.json");
    fs::create_dir_all(claude_path.parent().unwrap()).unwrap();
    let original_claude = "{\n  \"theme\": \"light\"\n}\n";
    fs::write(&claude_path, original_claude).unwrap();

    // Connect ONLY claude.
    run(&home, &["connect", "claude"], true);

    // Disconnect all -> claude restored, codex/opencode/gemini skipped.
    let out = run(&home, &["disconnect", "all"], true);
    assert!(
        out.contains("✓ claude    disconnected (original config restored)"),
        "{out}"
    );
    for skipped in ["codex", "opencode", "gemini"] {
        assert!(
            out.contains(&format!("· {skipped:<9} not connected (skipped)")),
            "expected {skipped} to be marked skipped:\n{out}"
        );
        assert!(
            !out.contains(&format!("✓ {skipped}")),
            "unconnected {skipped} must not be marked restored:\n{out}"
        );
    }

    // Data behavior unchanged: claude restored byte-for-byte, others untouched.
    assert_eq!(fs::read_to_string(&claude_path).unwrap(), original_claude);
    assert!(!home.path().join(".codex/config.toml").exists());
    assert!(!home.path().join(".config/opencode/opencode.json").exists());
    assert!(!home.path().join(".gemini/settings.json").exists());

    // Running disconnect all again reports all skipped in both human and JSON output.
    let out_again = run(&home, &["disconnect", "all"], true);
    assert!(
        !out_again.contains("original config restored"),
        "no client should report restored on second disconnect:\n{out_again}"
    );
    let json_again: serde_json::Value =
        serde_json::from_str(&run(&home, &["disconnect", "all", "--json"], true)).unwrap();
    for client in ["claude", "codex", "opencode", "gemini"] {
        assert_eq!(json_again["clients"][client], false);
        assert_eq!(json_again["restored"][client], false);
    }
}

#[cfg(unix)]
#[test]
fn install_script_selects_shell_rc_for_zsh_bash_fish_and_fallback() {
    let script_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/install.sh");
    let script = fs::read_to_string(&script_path).unwrap();
    let start = script.find("shell_rc() {").expect("shell_rc missing");
    let end = script[start..]
        .find("\n}\n")
        .map(|idx| start + idx + 3)
        .expect("shell_rc closing brace missing");
    let fn_def = &script[start..end];

    let cases = [
        ("Darwin", Some("/bin/zsh"), "~/.zprofile"),
        ("Darwin", Some("/bin/bash"), "~/.bash_profile"),
        ("Darwin", None, "~/.zprofile"),
        ("Linux", Some("/bin/zsh"), "~/.zshrc"),
        ("Linux", Some("/bin/bash"), "~/.bashrc"),
        ("Linux", Some("/bin/sh"), "~/.profile"),
        ("Linux", None, "~/.profile"),
        (
            "Darwin",
            Some("/opt/homebrew/bin/fish"),
            "~/.config/fish/config.fish",
        ),
        ("Linux", Some("/usr/bin/fish"), "~/.config/fish/config.fish"),
    ];
    for (os, shell, expected) in cases {
        let mut cmd = Command::new("sh");
        cmd.arg("-c")
            .arg(format!("{fn_def}\nshell_rc"))
            .env("MAGPIE_INSTALL_OS", os);
        match shell {
            Some(s) => {
                cmd.env("SHELL", s);
            }
            None => {
                cmd.env("SHELL", "");
            }
        }
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "shell_rc failed for ({os}, {shell:?}): {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let actual = String::from_utf8(out.stdout).unwrap();
        assert_eq!(
            actual.trim(),
            expected,
            "unexpected rc for ({os}, {shell:?})"
        );
    }
}

#[test]
fn up_listen_persists_runtime_address_for_status_doctor_and_warns_mismatched_clients() {
    struct DownGuard(std::path::PathBuf, std::path::PathBuf);
    impl Drop for DownGuard {
        fn drop(&mut self) {
            let _ = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
                .env("HOME", &self.0)
                .env("USERPROFILE", &self.0)
                .env("XDG_CONFIG_HOME", &self.1)
                .arg("down")
                .output();
        }
    }

    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    let cfg_dir = home.path().join("xdg-config");
    let data_dir = home.path().join("xdg-data");

    let free_guard = TcpListener::bind("127.0.0.1:0").unwrap();
    let custom_addr = free_guard.local_addr().unwrap().to_string();
    drop(free_guard);

    let run_cmd = |extra_env: &[(&str, &str)], args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_")
                || k == "XDG_CONFIG_HOME"
                || k == "XDG_DATA_HOME"
                || k == "APPDATA"
            {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("XDG_CONFIG_HOME", &cfg_dir)
            .env("XDG_DATA_HOME", &data_dir)
            .env("MOCK_KEY", "sk-test-custom-listen");
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        cmd.args(args).output().unwrap()
    };

    // Add provider and bind Claude to the default 127.0.0.1:8787 address first.
    let mock_upstream = TcpListener::bind("127.0.0.1:0").unwrap();
    let mock_upstream_url = format!("http://{}", mock_upstream.local_addr().unwrap());
    let add_out = run_cmd(
        &[],
        &[
            "provider",
            "add",
            "pa",
            "--protocol",
            "anthropic",
            "--base-url",
            &mock_upstream_url,
            "--api-key-env",
            "MOCK_KEY",
        ],
    );
    assert!(
        add_out.status.success(),
        "provider add failed: {}",
        String::from_utf8_lossy(&add_out.stderr)
    );
    let claude_out = run_cmd(&[], &["claude", "pa/m1"]);
    assert!(
        claude_out.status.success(),
        "claude wire failed: {}",
        String::from_utf8_lossy(&claude_out.stderr)
    );

    // Start the managed gateway on a custom port via `up --listen` (no MAGPIE_RUST_LISTEN env).
    let up_out = run_cmd(&[], &["up", "--listen", &custom_addr]);
    let _guard = DownGuard(home.path().to_path_buf(), cfg_dir.clone());
    assert!(
        up_out.status.success(),
        "up --listen failed: stdout={} stderr={}",
        String::from_utf8_lossy(&up_out.stdout),
        String::from_utf8_lossy(&up_out.stderr)
    );
    let up_stdout = String::from_utf8_lossy(&up_out.stdout);
    assert!(
        up_stdout.contains(&format!("Running http://{custom_addr} PID ")),
        "{up_stdout}"
    );
    let pid: u64 = up_stdout
        .split("PID ")
        .nth(1)
        .unwrap()
        .trim()
        .parse()
        .unwrap();

    // 1. `status --json` and human `status` must detect the custom address, PID, and client port mismatch.
    let status_json_out = run_cmd(&[], &["status", "--json", "--offline"]);
    assert!(status_json_out.status.success());
    let status_json: serde_json::Value = serde_json::from_slice(&status_json_out.stdout).unwrap();
    assert_eq!(status_json["running"], true, "{status_json}");
    assert_eq!(status_json["listen"], custom_addr, "{status_json}");
    assert_eq!(status_json["pid"], pid, "{status_json}");
    assert_eq!(status_json["clients"]["claude"], false, "{status_json}");
    assert_eq!(
        status_json["client_port_mismatches"]["claude"], "127.0.0.1:8787",
        "{status_json}"
    );

    let status_human_out = run_cmd(&[], &["status", "--offline"]);
    assert!(status_human_out.status.success());
    let status_human = String::from_utf8_lossy(&status_human_out.stdout);
    assert!(status_human.contains("✓ Running"), "{status_human}");
    assert!(
        status_human.contains(&format!("http://{custom_addr}")),
        "{status_human}"
    );
    assert!(
        status_human.contains(&format!("PID {pid}")),
        "{status_human}"
    );
    assert!(
        status_human.contains("points to http://127.0.0.1:8787"),
        "{status_human}"
    );

    // 2. `doctor --offline --json` and human `doctor` must report running=true, actual address/PID,
    //    must NOT suggest `magpie-rust up`, and must warn about the mismatched client port.
    let doctor_json_out = run_cmd(&[], &["doctor", "--offline", "--json"]);
    assert!(doctor_json_out.status.success());
    let doctor_json: serde_json::Value = serde_json::from_slice(&doctor_json_out.stdout).unwrap();
    assert_eq!(doctor_json["gateway_running"], true, "{doctor_json}");
    assert_eq!(doctor_json["gateway_pid"], pid, "{doctor_json}");
    assert_eq!(doctor_json["listen"], custom_addr, "{doctor_json}");
    assert_eq!(doctor_json["port_available"], false, "{doctor_json}");
    assert_eq!(
        doctor_json["client_port_mismatches"]["claude"], "127.0.0.1:8787",
        "{doctor_json}"
    );
    let fixes: Vec<&str> = doctor_json["fixes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    assert!(
        !fixes.contains(&"magpie-rust up"),
        "doctor should not suggest `magpie-rust up` when running on --listen: {fixes:?}"
    );
    assert!(
        fixes.iter().any(|f| {
            f.contains("claude") && f.contains("127.0.0.1:8787") && f.contains(&custom_addr)
        }),
        "expected client port mismatch hint in doctor fixes: {fixes:?}"
    );

    let doctor_human_out = run_cmd(&[], &["doctor", "--offline"]);
    assert!(doctor_human_out.status.success());
    let doctor_human = String::from_utf8_lossy(&doctor_human_out.stdout);
    assert!(
        doctor_human.contains(&format!("Gateway running on {custom_addr} (PID {pid})")),
        "{doctor_human}"
    );
    assert!(
        doctor_human.contains("points to http://127.0.0.1:8787"),
        "{doctor_human}"
    );

    // 3. Re-binding Claude to the active custom port clears the mismatch warning.
    let rebind_out = run_cmd(
        &[("MAGPIE_RUST_LISTEN", &custom_addr)],
        &["claude", "pa/m1"],
    );
    assert!(
        rebind_out.status.success(),
        "rebind failed: {}",
        String::from_utf8_lossy(&rebind_out.stderr)
    );
    let doctor_after_out = run_cmd(&[], &["doctor", "--offline", "--json"]);
    assert!(doctor_after_out.status.success());
    let doctor_after: serde_json::Value = serde_json::from_slice(&doctor_after_out.stdout).unwrap();
    assert_eq!(doctor_after["clients"]["claude"], true, "{doctor_after}");
    assert!(
        doctor_after.get("client_port_mismatches").is_none(),
        "{doctor_after}"
    );

    // 4. `down` stops the gateway and clears the runtime listen state.
    let down_out = run_cmd(&[], &["down"]);
    assert!(down_out.status.success());
    let status_stopped_out = run_cmd(&[], &["status", "--json", "--offline"]);
    assert!(status_stopped_out.status.success());
    let status_stopped: serde_json::Value =
        serde_json::from_slice(&status_stopped_out.stdout).unwrap();
    assert_eq!(status_stopped["running"], false, "{status_stopped}");
    assert_eq!(
        status_stopped["listen"], "127.0.0.1:8787",
        "{status_stopped}"
    );
}

#[test]
fn disconnect_reports_active_custom_listen_port_matching_doctor() {
    struct DownGuard(std::path::PathBuf, std::path::PathBuf);
    impl Drop for DownGuard {
        fn drop(&mut self) {
            let _ = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
                .env("HOME", &self.0)
                .env("USERPROFILE", &self.0)
                .env("XDG_CONFIG_HOME", &self.1)
                .arg("down")
                .output();
        }
    }

    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    let cfg_dir = home.path().join("xdg-config");
    let data_dir = home.path().join("xdg-data");

    let free_guard = TcpListener::bind("127.0.0.1:0").unwrap();
    let custom_addr = free_guard.local_addr().unwrap().to_string();
    drop(free_guard);

    let run_cmd = |extra_env: &[(&str, &str)], args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_")
                || k == "XDG_CONFIG_HOME"
                || k == "XDG_DATA_HOME"
                || k == "APPDATA"
            {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("XDG_CONFIG_HOME", &cfg_dir)
            .env("XDG_DATA_HOME", &data_dir)
            .env("MOCK_KEY", "sk-test-disconnect-listen");
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        cmd.args(args).output().unwrap()
    };

    let mock_upstream = TcpListener::bind("127.0.0.1:0").unwrap();
    let mock_upstream_url = format!("http://{}", mock_upstream.local_addr().unwrap());
    let add_out = run_cmd(
        &[],
        &[
            "provider",
            "add",
            "pa",
            "--protocol",
            "anthropic",
            "--base-url",
            &mock_upstream_url,
            "--api-key-env",
            "MOCK_KEY",
        ],
    );
    assert!(
        add_out.status.success(),
        "provider add failed: {}",
        String::from_utf8_lossy(&add_out.stderr)
    );

    let up_out = run_cmd(&[], &["up", "--listen", &custom_addr]);
    let _guard = DownGuard(home.path().to_path_buf(), cfg_dir.clone());
    assert!(
        up_out.status.success(),
        "up --listen failed: stdout={} stderr={}",
        String::from_utf8_lossy(&up_out.stdout),
        String::from_utf8_lossy(&up_out.stderr)
    );

    // Bind claude to the custom port, then run doctor and disconnect WITHOUT MAGPIE_RUST_LISTEN.
    let bind_out = run_cmd(
        &[("MAGPIE_RUST_LISTEN", &custom_addr)],
        &["claude", "pa/m1"],
    );
    assert!(
        bind_out.status.success(),
        "claude wire failed: {}",
        String::from_utf8_lossy(&bind_out.stderr)
    );

    let doctor_out = run_cmd(&[], &["doctor", "--offline"]);
    assert!(doctor_out.status.success());
    let doctor_human = String::from_utf8_lossy(&doctor_out.stdout);
    assert!(
        doctor_human.contains(&format!("Magpie-Rust Doctor ({custom_addr})")),
        "{doctor_human}"
    );

    let disconnect_human_out = run_cmd(&[], &["disconnect", "claude"]);
    assert!(
        disconnect_human_out.status.success(),
        "disconnect failed: {}",
        String::from_utf8_lossy(&disconnect_human_out.stderr)
    );
    let disconnect_human = String::from_utf8_lossy(&disconnect_human_out.stdout);
    assert!(
        disconnect_human.contains(&format!("Magpie-Rust Disconnect ({custom_addr})")),
        "expected disconnect header to report active custom listen {custom_addr}, got:\n{disconnect_human}"
    );
    assert!(
        !disconnect_human.contains("Magpie-Rust Disconnect (127.0.0.1:8787)"),
        "{disconnect_human}"
    );

    // Re-bind and verify `disconnect --json` also reports the active custom listen port.
    let rebind_out = run_cmd(
        &[("MAGPIE_RUST_LISTEN", &custom_addr)],
        &["claude", "pa/m1"],
    );
    assert!(rebind_out.status.success());

    let disconnect_json_out = run_cmd(&[], &["disconnect", "claude", "--json"]);
    assert!(disconnect_json_out.status.success());
    let disconnect_json: serde_json::Value =
        serde_json::from_slice(&disconnect_json_out.stdout).unwrap();
    assert_eq!(disconnect_json["listen"], custom_addr, "{disconnect_json}");
    assert_eq!(
        disconnect_json["restored"]["claude"], true,
        "{disconnect_json}"
    );

    // After `down`, disconnect falls back to the configured default listen address just like doctor.
    let down_out = run_cmd(&[], &["down"]);
    assert!(down_out.status.success());

    let disconnect_after_down_out = run_cmd(&[], &["disconnect", "claude", "--json"]);
    assert!(disconnect_after_down_out.status.success());
    let disconnect_after_down: serde_json::Value =
        serde_json::from_slice(&disconnect_after_down_out.stdout).unwrap();
    assert_eq!(
        disconnect_after_down["listen"], "127.0.0.1:8787",
        "{disconnect_after_down}"
    );
}

#[test]
fn up_accepts_boolish_env_vars_and_surfaces_real_clap_startup_error() {
    struct DownGuard(std::path::PathBuf);
    impl Drop for DownGuard {
        fn drop(&mut self) {
            let _ = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
                .arg("--home")
                .arg(&self.0)
                .arg("down")
                .output();
        }
    }

    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    let free_guard = TcpListener::bind("127.0.0.1:0").unwrap();
    let listen_addr = free_guard.local_addr().unwrap().to_string();
    drop(free_guard);

    let run_cmd = |extra_env: &[(&str, &str)], args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("MAGPIE_RUST_HOME", home.path())
            .env("MOCK_KEY", "sk-test-bool");
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        cmd.args(args).output().unwrap()
    };

    let mock_upstream = TcpListener::bind("127.0.0.1:0").unwrap();
    let mock_upstream_url = format!("http://{}", mock_upstream.local_addr().unwrap());
    let add_out = run_cmd(
        &[],
        &[
            "provider",
            "add",
            "pa",
            "--protocol",
            "anthropic",
            "--base-url",
            &mock_upstream_url,
            "--api-key-env",
            "MOCK_KEY",
        ],
    );
    assert!(add_out.status.success());

    // 1. Boolean env vars accept 1/0, yes/no, true/false.
    let _guard = DownGuard(home.path().to_path_buf());
    for (shared, failover, persist, privacy, share, req_local) in [
        ("1", "yes", "TRUE", "0", "no", "false"),
        ("0", "no", "false", "1", "0", "0"),
    ] {
        let up_out = run_cmd(
            &[
                ("MAGPIE_RUST_SHARED_IDEMPOTENCY", shared),
                ("MAGPIE_RUST_FAILOVER_ON_5XX", failover),
                ("MAGPIE_RUST_PERSIST_SESSIONS", persist),
                ("MAGPIE_RUST_PRIVACY", privacy),
                ("MAGPIE_RUST_SHARE", share),
                ("MAGPIE_RUST_REQUIRE_KEY_LOCAL", req_local),
            ],
            &["up", "--listen", &listen_addr],
        );
        assert!(
            up_out.status.success(),
            "expected boolish env vars ({shared},{failover},{persist},{privacy},{share},{req_local}) to succeed; stdout={} stderr={}",
            String::from_utf8_lossy(&up_out.stdout),
            String::from_utf8_lossy(&up_out.stderr)
        );
        assert!(run_cmd(&[], &["down"]).status.success());
    }

    // 2. Invalid env var value must surface the real clap error instead of `For more information, try '--help'.`.
    let bad_out = run_cmd(
        &[("MAGPIE_RUST_SHARED_IDEMPOTENCY", "maybe")],
        &["up", "--listen", &listen_addr],
    );
    assert!(!bad_out.status.success());
    let stderr = String::from_utf8_lossy(&bad_out.stderr);
    assert!(
        stderr.contains("invalid value 'maybe'") && stderr.contains("--shared-idempotency"),
        "expected real clap error in stderr, got:\n{stderr}"
    );
    assert!(
        !stderr.contains("For more information, try '--help'"),
        "should not surface only the trailing clap help hint:\n{stderr}"
    );
}

#[test]
fn daemon_version_mismatch_same_old_and_legacy_lease_without_version() {
    use fs2::FileExt;

    struct DownGuard(std::path::PathBuf, std::path::PathBuf);
    impl Drop for DownGuard {
        fn drop(&mut self) {
            let _ = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
                .env("HOME", &self.0)
                .env("USERPROFILE", &self.0)
                .env("XDG_CONFIG_HOME", &self.1)
                .arg("down")
                .output();
        }
    }

    struct MockStatusServer {
        addr: std::net::SocketAddr,
        stop: Option<tokio::sync::oneshot::Sender<()>>,
        handle: Option<std::thread::JoinHandle<()>>,
    }
    impl MockStatusServer {
        fn start(body: String) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let addr = listener.local_addr().unwrap();
            let (stop, stopped) = tokio::sync::oneshot::channel();
            let (ready, started) = mpsc::channel();
            let handle = std::thread::spawn(move || {
                // Serve complete HTTP requests independently. A partial or idle
                // socket must not block the next 500 ms status probe.
                tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap()
                    .block_on(async move {
                        let listener = tokio::net::TcpListener::from_std(listener).unwrap();
                        let app = axum::Router::new().route(
                            "/api/status",
                            axum::routing::get(move || async move {
                                (
                                    [(axum::http::header::CONTENT_TYPE, "application/json")],
                                    body,
                                )
                            }),
                        );
                        ready.send(()).unwrap();
                        tokio::select! {
                            result = axum::serve(listener, app) => result.unwrap(),
                            _ = stopped => {}
                        }
                    });
            });
            started.recv().unwrap();
            Self {
                addr,
                stop: Some(stop),
                handle: Some(handle),
            }
        }
    }
    impl Drop for MockStatusServer {
        fn drop(&mut self) {
            let _ = self.stop.take().unwrap().send(());
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let cli_ver = env!("CARGO_PKG_VERSION");

    // Helper to invoke the CLI with an isolated HOME + XDG_CONFIG_HOME.
    let run_in = |home: &std::path::Path, cfg_dir: &std::path::Path, args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_")
                || k == "XDG_CONFIG_HOME"
                || k == "XDG_DATA_HOME"
                || k == "APPDATA"
            {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home)
            .env("USERPROFILE", home)
            .env("XDG_CONFIG_HOME", cfg_dir)
            .env("XDG_DATA_HOME", home.join("xdg-data"))
            .env("MOCK_KEY", "sk-test-ver");
        cmd.args(args).output().unwrap()
    };

    #[cfg(unix)]
    let run_install_warn = |home: &std::path::Path, cfg_dir: &std::path::Path| -> String {
        let script_path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/install.sh");
        let script = fs::read_to_string(&script_path).unwrap();
        let start = script
            .find("warn_stale_gateway() {")
            .expect("warn_stale_gateway missing");
        let end = script[start..]
            .find("\n}\n")
            .map(|idx| start + idx + 3)
            .expect("warn_stale_gateway closing brace missing");
        let fn_def = &script[start..end];
        let mut cmd = Command::new("sh");
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_")
                || k == "XDG_CONFIG_HOME"
                || k == "XDG_DATA_HOME"
                || k == "APPDATA"
            {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home)
            .env("XDG_CONFIG_HOME", cfg_dir)
            .env("XDG_DATA_HOME", home.join("xdg-data"))
            .arg("-c")
            .arg(format!(
                "{fn_def}\nwarn_stale_gateway \"{}\" \"v{cli_ver}\"",
                env!("CARGO_BIN_EXE_magpie-rust")
            ));
        let out = cmd.output().unwrap();
        assert!(
            out.status.success(),
            "warn_stale_gateway failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };

    // Reachable dummy upstream so `doctor` checks pass cleanly when version matches.
    let dummy_upstream = MockStatusServer::start("{}".to_owned());
    let upstream_url = format!("http://{}", dummy_upstream.addr);

    // -------------------------------------------------------------------------
    // Case 1: Same version (real managed daemon started via `magpie-rust up`)
    // -------------------------------------------------------------------------
    {
        let home = tempfile::tempdir().unwrap();
        let cfg_dir = home.path().join("xdg-config");
        let free_guard = TcpListener::bind("127.0.0.1:0").unwrap();
        let listen_addr = free_guard.local_addr().unwrap().to_string();
        drop(free_guard);

        assert!(
            run_in(
                home.path(),
                &cfg_dir,
                &[
                    "provider",
                    "add",
                    "pa",
                    "--protocol",
                    "anthropic",
                    "--base-url",
                    &upstream_url,
                    "--api-key-env",
                    "MOCK_KEY",
                ],
            )
            .status
            .success()
        );
        let mut wire_cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                wire_cmd.env_remove(k);
            }
        }
        assert!(
            wire_cmd
                .env("HOME", home.path())
                .env("USERPROFILE", home.path())
                .env("XDG_CONFIG_HOME", &cfg_dir)
                .env("MAGPIE_RUST_LISTEN", &listen_addr)
                .args(["claude", "pa/m1"])
                .output()
                .unwrap()
                .status
                .success()
        );

        let up_out = run_in(home.path(), &cfg_dir, &["up", "--listen", &listen_addr]);
        let _guard = DownGuard(home.path().to_path_buf(), cfg_dir.clone());
        assert!(
            up_out.status.success(),
            "up failed: {}",
            String::from_utf8_lossy(&up_out.stderr)
        );

        let lease_dir = cfg_dir.join("magpie-rust");
        let version_lease = lease_dir.join("magpie-rust.version");
        assert_eq!(fs::read_to_string(&version_lease).unwrap().trim(), cli_ver);

        let status_json: serde_json::Value = serde_json::from_slice(
            &run_in(home.path(), &cfg_dir, &["status", "--json", "--offline"]).stdout,
        )
        .unwrap();
        assert_eq!(status_json["running"], true, "{status_json}");
        assert_eq!(status_json["daemon_version"], cli_ver, "{status_json}");
        assert_eq!(status_json["cli_version"], cli_ver, "{status_json}");
        assert_eq!(status_json["version_mismatch"], false, "{status_json}");

        let status_human =
            String::from_utf8(run_in(home.path(), &cfg_dir, &["status", "--offline"]).stdout)
                .unwrap();
        assert!(status_human.contains("✓ Running"), "{status_human}");
        assert!(!status_human.contains("⚠"), "{status_human}");

        let doctor_json: serde_json::Value = serde_json::from_slice(
            &run_in(home.path(), &cfg_dir, &["doctor", "--json", "--offline"]).stdout,
        )
        .unwrap();
        assert_eq!(doctor_json["gateway_running"], true, "{doctor_json}");
        assert_eq!(doctor_json["daemon_version"], cli_ver, "{doctor_json}");
        assert_eq!(doctor_json["version_mismatch"], false, "{doctor_json}");

        let doctor_human =
            String::from_utf8(run_in(home.path(), &cfg_dir, &["doctor", "--offline"]).stdout)
                .unwrap();
        assert!(
            doctor_human.contains("All checks passed."),
            "{doctor_human}"
        );
        assert!(!doctor_human.contains("⚠"), "{doctor_human}");

        let up_again = String::from_utf8(run_in(home.path(), &cfg_dir, &["up"]).stdout).unwrap();
        assert!(up_again.contains("Already running"), "{up_again}");
        assert!(!up_again.contains("⚠"), "{up_again}");

        #[cfg(unix)]
        {
            let warn = run_install_warn(home.path(), &cfg_dir);
            assert!(
                warn.trim().is_empty(),
                "expected no install.sh warning on same version, got: {warn}"
            );
        }

        // `down` must remove the `.version` sidecar lease file cleanly.
        assert!(run_in(home.path(), &cfg_dir, &["down"]).status.success());
        assert!(!version_lease.exists());
    }

    // -------------------------------------------------------------------------
    // Case 2: Different version (running daemon v0.12.5 vs current CLI)
    // -------------------------------------------------------------------------
    {
        let home = tempfile::tempdir().unwrap();
        let cfg_dir = home.path().join("xdg-config");
        let lease_dir = cfg_dir.join("magpie-rust");
        fs::create_dir_all(&lease_dir).unwrap();

        let mock_pid = 42424u32;
        let server = MockStatusServer::start(
            serde_json::json!({
                "pid": mock_pid,
                "version": "0.12.5",
                "upstreams": [],
                "failover_count": 0,
                "recent_requests": [],
                "cooldowns": []
            })
            .to_string(),
        );
        let listen_str = server.addr.to_string();

        fs::write(lease_dir.join("magpie-rust.pid"), mock_pid.to_string()).unwrap();
        fs::write(lease_dir.join("magpie-rust.listen"), &listen_str).unwrap();
        fs::write(lease_dir.join("magpie-rust.version"), "0.12.5").unwrap();
        let running_lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(lease_dir.join("magpie-rust.running"))
            .unwrap();
        running_lock.try_lock_exclusive().unwrap();

        let status_json: serde_json::Value = serde_json::from_slice(
            &run_in(home.path(), &cfg_dir, &["status", "--json", "--offline"]).stdout,
        )
        .unwrap();
        assert_eq!(status_json["running"], true, "{status_json}");
        assert_eq!(status_json["daemon_version"], "0.12.5", "{status_json}");
        assert_eq!(status_json["cli_version"], cli_ver, "{status_json}");
        assert_eq!(status_json["version_mismatch"], true, "{status_json}");

        let status_human =
            String::from_utf8(run_in(home.path(), &cfg_dir, &["status", "--offline"]).stdout)
                .unwrap();
        assert!(status_human.contains("⚠"), "{status_human}");
        assert!(status_human.contains("v0.12.5"), "{status_human}");
        assert!(
            status_human.contains("magpie-rust down && magpie-rust up"),
            "{status_human}"
        );

        let doctor_json: serde_json::Value = serde_json::from_slice(
            &run_in(home.path(), &cfg_dir, &["doctor", "--json", "--offline"]).stdout,
        )
        .unwrap();
        assert_eq!(doctor_json["gateway_running"], true, "{doctor_json}");
        assert_eq!(doctor_json["daemon_version"], "0.12.5", "{doctor_json}");
        assert_eq!(doctor_json["version_mismatch"], true, "{doctor_json}");
        assert!(
            doctor_json["fixes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f.as_str() == Some("magpie-rust down && magpie-rust up")),
            "{doctor_json}"
        );

        let doctor_human =
            String::from_utf8(run_in(home.path(), &cfg_dir, &["doctor", "--offline"]).stdout)
                .unwrap();
        assert!(doctor_human.contains("⚠"), "{doctor_human}");
        assert!(doctor_human.contains("v0.12.5"), "{doctor_human}");
        assert!(
            doctor_human.contains("magpie-rust down && magpie-rust up"),
            "{doctor_human}"
        );
        assert!(
            !doctor_human.contains("All checks passed."),
            "{doctor_human}"
        );

        let up_out = String::from_utf8(run_in(home.path(), &cfg_dir, &["up"]).stdout).unwrap();
        assert!(up_out.contains("Already running"), "{up_out}");
        assert!(up_out.contains("⚠"), "{up_out}");
        assert!(up_out.contains("v0.12.5"), "{up_out}");
        assert!(
            up_out.contains("magpie-rust down && magpie-rust up"),
            "{up_out}"
        );

        #[cfg(unix)]
        {
            let warn = run_install_warn(home.path(), &cfg_dir);
            assert!(
                warn.contains("v0.12.5") && warn.contains("magpie-rust down && magpie-rust up"),
                "expected install.sh stale daemon warning, got: {warn}"
            );
        }

        drop(running_lock);
    }

    // -------------------------------------------------------------------------
    // Case 3: Legacy lease with no `.version` file and no `version` in /api/status
    // -------------------------------------------------------------------------
    {
        let home = tempfile::tempdir().unwrap();
        let cfg_dir = home.path().join("xdg-config");
        let lease_dir = cfg_dir.join("magpie-rust");
        fs::create_dir_all(&lease_dir).unwrap();

        let mock_pid = 42425u32;
        let server = MockStatusServer::start(
            serde_json::json!({
                "pid": mock_pid,
                "upstreams": [],
                "failover_count": 0,
                "recent_requests": [],
                "cooldowns": []
            })
            .to_string(),
        );
        let listen_str = server.addr.to_string();
        // A pending connection must not prevent the independent status and
        // doctor probes from receiving the legacy status response.
        let _idle = std::net::TcpStream::connect(server.addr).unwrap();

        fs::write(lease_dir.join("magpie-rust.pid"), mock_pid.to_string()).unwrap();
        fs::write(lease_dir.join("magpie-rust.listen"), &listen_str).unwrap();
        // Deliberately do NOT write `magpie-rust.version`.
        let running_lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(lease_dir.join("magpie-rust.running"))
            .unwrap();
        running_lock.try_lock_exclusive().unwrap();

        let status_json: serde_json::Value = serde_json::from_slice(
            &run_in(home.path(), &cfg_dir, &["status", "--json", "--offline"]).stdout,
        )
        .unwrap();
        assert_eq!(status_json["running"], true, "{status_json}");
        assert!(status_json["daemon_version"].is_null(), "{status_json}");
        assert_eq!(status_json["cli_version"], cli_ver, "{status_json}");
        assert_eq!(status_json["version_mismatch"], true, "{status_json}");

        let status_human =
            String::from_utf8(run_in(home.path(), &cfg_dir, &["status", "--offline"]).stdout)
                .unwrap();
        assert!(status_human.contains("⚠"), "{status_human}");
        assert!(
            status_human.contains("unknown (older release)"),
            "{status_human}"
        );
        assert!(
            status_human.contains("magpie-rust down && magpie-rust up"),
            "{status_human}"
        );

        let doctor_json: serde_json::Value = serde_json::from_slice(
            &run_in(home.path(), &cfg_dir, &["doctor", "--json", "--offline"]).stdout,
        )
        .unwrap();
        assert_eq!(doctor_json["gateway_running"], true, "{doctor_json}");
        assert!(doctor_json["daemon_version"].is_null(), "{doctor_json}");
        assert_eq!(doctor_json["version_mismatch"], true, "{doctor_json}");
        assert!(
            doctor_json["fixes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f.as_str() == Some("magpie-rust down && magpie-rust up")),
            "{doctor_json}"
        );

        let doctor_human =
            String::from_utf8(run_in(home.path(), &cfg_dir, &["doctor", "--offline"]).stdout)
                .unwrap();
        assert!(doctor_human.contains("⚠"), "{doctor_human}");
        assert!(
            doctor_human.contains("unknown (older release)"),
            "{doctor_human}"
        );
        assert!(
            doctor_human.contains("magpie-rust down && magpie-rust up"),
            "{doctor_human}"
        );
        assert!(
            !doctor_human.contains("All checks passed."),
            "{doctor_human}"
        );

        let up_out = String::from_utf8(run_in(home.path(), &cfg_dir, &["up"]).stdout).unwrap();
        assert!(up_out.contains("Already running"), "{up_out}");
        assert!(up_out.contains("⚠"), "{up_out}");
        assert!(up_out.contains("unknown (older release)"), "{up_out}");
        assert!(
            up_out.contains("magpie-rust down && magpie-rust up"),
            "{up_out}"
        );

        #[cfg(unix)]
        {
            let warn = run_install_warn(home.path(), &cfg_dir);
            assert!(
                warn.contains("older/unknown version")
                    && warn.contains("magpie-rust down && magpie-rust up"),
                "expected install.sh legacy lease warning, got: {warn}"
            );
        }

        drop(running_lock);
    }
}

#[test]
fn managed_serve_claims_own_pid_lease_without_premature_shutdown() {
    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    let cfg_dir = home.path().join(".config/magpie-rust");
    fs::create_dir_all(&cfg_dir).unwrap();
    let lease_path = cfg_dir.join("magpie-rust.pid");

    let free_guard = TcpListener::bind("127.0.0.1:0").unwrap();
    let listen = free_guard.local_addr().unwrap().to_string();
    drop(free_guard);

    // Launch `serve` with MAGPIE_RUST_BACKGROUND_LEASE pointing to a NOT-YET-EXISTING
    // `.pid` file (simulating a parent whose post-spawn write stalls past 250ms).
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    for (k, _) in std::env::vars() {
        if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
            cmd.env_remove(k);
        }
    }
    let mut child = cmd
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("MAGPIE_RUST_HOME", home.path())
        .env("MAGPIE_RUST_BACKGROUND_LEASE", &lease_path)
        .args([
            "serve",
            "--upstream",
            "http://127.0.0.1:9",
            "--listen",
            &listen,
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn managed serve");
    let pid_str = child.id().to_string();

    // Wait for `serve` to claim the lease file itself.
    let claim_deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < claim_deadline {
        if child.try_wait().unwrap().is_some() {
            let out = child.wait_with_output().unwrap();
            panic!(
                "serve exited prematurely before claiming lease; stderr={}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        if fs::read_to_string(&lease_path)
            .ok()
            .is_some_and(|s| s.trim() == pid_str)
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    assert_eq!(
        fs::read_to_string(&lease_path).unwrap().trim(),
        pid_str,
        "serve must claim its own PID lease file"
    );

    // Stay alive past the 250ms lease_watcher polling tick.
    std::thread::sleep(Duration::from_millis(400));
    assert!(
        child.try_wait().unwrap().is_none(),
        "serve must remain alive after claiming its own PID lease"
    );

    // Removing the PID lease file must still trigger prompt graceful shutdown.
    fs::remove_file(&lease_path).unwrap();
    let exit_deadline = std::time::Instant::now() + Duration::from_secs(5);
    let mut exited = None;
    while std::time::Instant::now() < exit_deadline {
        if let Some(status) = child.try_wait().unwrap() {
            exited = Some(status);
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let Some(status) = exited else {
        let _ = child.kill();
        let _ = child.wait();
        panic!("serve did not shut down after lease removal");
    };
    assert!(status.success(), "expected clean shutdown, got {status}");
}

#[test]
fn serve_rejects_mismatched_relative_and_symlinked_background_lease_without_mutating_config() {
    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    let cfg_dir = home.path().join(".config/magpie-rust");
    fs::create_dir_all(&cfg_dir).unwrap();
    let env_cfg = cfg_dir.join("magpie-rust.env");
    let original_cfg = "MAGPIE_RUST_MAX_ATTEMPTS=3\n";
    fs::write(&env_cfg, original_cfg).unwrap();

    let free_guard = TcpListener::bind("127.0.0.1:0").unwrap();
    let listen = free_guard.local_addr().unwrap().to_string();
    drop(free_guard);

    let run_serve = |lease_val: &std::ffi::OsStr, extra_cfg: Option<&std::path::Path>| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("MAGPIE_RUST_HOME", home.path())
            .env("MAGPIE_RUST_BACKGROUND_LEASE", lease_val);
        if let Some(cfg) = extra_cfg {
            cmd.env("MAGPIE_RUST_CONFIG", cfg);
        }
        cmd.args([
            "serve",
            "--upstream",
            "http://127.0.0.1:9",
            "--listen",
            &listen,
        ])
        .output()
        .unwrap()
    };

    // 1. Mismatched lease pointing directly at `magpie-rust.env` must fail BEFORE any side effects.
    let mismatch = run_serve(env_cfg.as_os_str(), None);
    assert!(
        !mismatch.status.success(),
        "serve must reject MAGPIE_RUST_BACKGROUND_LEASE pointing at magpie-rust.env"
    );
    assert_eq!(
        fs::read_to_string(&env_cfg).unwrap(),
        original_cfg,
        "magpie-rust.env must not be overwritten with PID"
    );
    assert!(
        !cfg_dir.join("magpie-rust.running").exists(),
        "no .running lock should be created on rejected lease"
    );
    assert!(
        !cfg_dir.join("magpie-rust.pid").exists(),
        "no .pid file should be created on rejected lease"
    );

    // 2. Relative lease path must be rejected without side effects.
    let relative = run_serve(std::ffi::OsStr::new("magpie-rust.pid"), None);
    assert!(
        !relative.status.success(),
        "serve must reject relative MAGPIE_RUST_BACKGROUND_LEASE"
    );
    assert_eq!(fs::read_to_string(&env_cfg).unwrap(), original_cfg);

    // 3. Custom config file with reserved lease extension (e.g. `.pid`) must be rejected by `up`.
    let custom_pid_cfg = cfg_dir.join("custom.pid");
    fs::write(&custom_pid_cfg, original_cfg).unwrap();
    let mut up_cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    for (k, _) in std::env::vars() {
        if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
            up_cmd.env_remove(k);
        }
    }
    let bad_up = up_cmd
        .env("HOME", home.path())
        .env("USERPROFILE", home.path())
        .env("MAGPIE_RUST_CONFIG", &custom_pid_cfg)
        .args(["up", "--listen", &listen])
        .output()
        .unwrap();
    assert!(
        !bad_up.status.success(),
        "up must reject custom config ending in .pid"
    );
    assert_eq!(
        fs::read_to_string(&custom_pid_cfg).unwrap(),
        original_cfg,
        "custom.pid config must remain untouched"
    );
    fs::remove_file(&custom_pid_cfg).unwrap();

    // 4. Symlinked `.pid` targeting `magpie-rust.env` must be rejected before any write.
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let pid_link = cfg_dir.join("magpie-rust.pid");
        symlink(&env_cfg, &pid_link).unwrap();
        let sym_out = run_serve(pid_link.as_os_str(), None);
        assert!(
            !sym_out.status.success(),
            "serve must reject symlinked .pid lease"
        );
        assert_eq!(
            fs::read_to_string(&env_cfg).unwrap(),
            original_cfg,
            "symlink target magpie-rust.env must remain untouched"
        );
        fs::remove_file(&pid_link).unwrap();
    }
}

#[test]
fn up_respects_env_only_share_and_require_key_local_without_downgrading_auth() {
    struct DownGuard(std::path::PathBuf);
    impl Drop for DownGuard {
        fn drop(&mut self) {
            let _ = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
                .arg("--home")
                .arg(&self.0)
                .arg("down")
                .output();
        }
    }

    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    let free_guard = TcpListener::bind("127.0.0.1:0").unwrap();
    let listen = free_guard.local_addr().unwrap().to_string();
    drop(free_guard);

    let run_in_home = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("MAGPIE_RUST_HOME", home.path())
            .args(args)
            .output()
            .unwrap()
    };

    assert!(
        run_in_home(&[
            "init",
            "--upstream",
            "http://127.0.0.1:9",
            "--listen",
            &listen
        ])
        .status
        .success()
    );
    let env_cfg = home.path().join(".config/magpie-rust/magpie-rust.env");
    let mut cfg = fs::read_to_string(&env_cfg).unwrap();
    cfg.push_str("MAGPIE_RUST_SHARE=true\nMAGPIE_RUST_REQUIRE_KEY_LOCAL=true\n");
    fs::write(&env_cfg, cfg).unwrap();

    let _guard = DownGuard(home.path().to_path_buf());
    let up_out = run_in_home(&["up"]);
    assert!(
        up_out.status.success(),
        "up must succeed when SHARE and REQUIRE_KEY_LOCAL come only from magpie-rust.env; stdout={} stderr={}",
        String::from_utf8_lossy(&up_out.stdout),
        String::from_utf8_lossy(&up_out.stderr)
    );

    // Unauthenticated /api/status must still return 401 (zero auth downgrade).
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let st_code = rt
        .block_on(client.get(format!("http://{listen}/api/status")).send())
        .unwrap()
        .status();
    assert_eq!(st_code, reqwest::StatusCode::UNAUTHORIZED);

    // Repeated `up` must recognize this home's managed instance as already running.
    let up_again = run_in_home(&["up"]);
    assert!(
        up_again.status.success(),
        "repeated up failed: stderr={}",
        String::from_utf8_lossy(&up_again.stderr)
    );
    assert!(
        String::from_utf8_lossy(&up_again.stdout).contains("Already running"),
        "{}",
        String::from_utf8_lossy(&up_again.stdout)
    );

    assert!(run_in_home(&["down"]).status.success());
}

#[test]
fn up_rejects_external_service_and_other_home_gateway_without_claiming_or_stopping_them() {
    struct DownGuard(std::path::PathBuf);
    impl Drop for DownGuard {
        fn drop(&mut self) {
            let _ = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
                .arg("--home")
                .arg(&self.0)
                .arg("down")
                .output();
        }
    }

    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let run_for = |home: &std::path::Path, args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home)
            .env("USERPROFILE", home)
            .env("MAGPIE_RUST_HOME", home)
            .args(args)
            .output()
            .unwrap()
    };

    // 1. External non-Magpie service returning `{"pid":42,"upstreams":[]}` on /api/status.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let ext_addr = listener.local_addr().unwrap();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let (ready_tx, ready_rx) = mpsc::channel();
    let ext_thread = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            let app = axum::Router::new().route(
                "/api/status",
                axum::routing::get(|| async {
                    (
                        axum::http::StatusCode::OK,
                        [(axum::http::header::CONTENT_TYPE, "application/json")],
                        r#"{"pid":42,"upstreams":[]}"#,
                    )
                }),
            );
            let _ = ready_tx.send(());
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = stop_rx.await;
                })
                .await;
        });
    });
    ready_rx.recv_timeout(Duration::from_secs(5)).unwrap();

    let home_ext = tempfile::tempdir().unwrap();
    let ext_out = run_for(home_ext.path(), &["up", "--listen", &ext_addr.to_string()]);
    assert!(
        !ext_out.status.success(),
        "up must reject external service on port; stdout={} stderr={}",
        String::from_utf8_lossy(&ext_out.stdout),
        String::from_utf8_lossy(&ext_out.stderr)
    );
    assert!(
        !String::from_utf8_lossy(&ext_out.stdout).contains("Already running"),
        "must not claim external service is Already running"
    );
    assert!(
        !home_ext
            .path()
            .join(".config/magpie-rust/magpie-rust.pid")
            .exists()
    );
    let err = String::from_utf8_lossy(&ext_out.stderr);
    assert!(
        err.contains("external process") && err.contains("--listen"),
        "{err}"
    );
    assert!(!err.contains("another Magpie-Rust gateway"), "{err}");
    let _ = stop_tx.send(());
    let _ = ext_thread.join();

    // 2. Another HOME's real Magpie-Rust gateway running on the same port.
    let home_a = tempfile::tempdir().unwrap();
    let home_b = tempfile::tempdir().unwrap();
    let free_guard = TcpListener::bind("127.0.0.1:0").unwrap();
    let shared_addr = free_guard.local_addr().unwrap().to_string();
    drop(free_guard);

    assert!(
        run_for(
            home_a.path(),
            &[
                "init",
                "--upstream",
                "http://127.0.0.1:9",
                "--listen",
                &shared_addr
            ],
        )
        .status
        .success()
    );
    let _guard_a = DownGuard(home_a.path().to_path_buf());
    assert!(run_for(home_a.path(), &["up"]).status.success());
    let pid_a = fs::read_to_string(home_a.path().join(".config/magpie-rust/magpie-rust.pid"))
        .unwrap()
        .trim()
        .to_owned();

    let up_b = run_for(home_b.path(), &["up", "--listen", &shared_addr]);
    assert!(
        !up_b.status.success(),
        "second HOME must not accept first HOME's gateway as Already running; stdout={} stderr={}",
        String::from_utf8_lossy(&up_b.stdout),
        String::from_utf8_lossy(&up_b.stderr)
    );
    assert!(
        !String::from_utf8_lossy(&up_b.stdout).contains("Already running"),
        "second HOME must not print Already running"
    );
    assert!(
        !home_b
            .path()
            .join(".config/magpie-rust/magpie-rust.pid")
            .exists(),
        "second HOME must not create lease files on conflict"
    );
    let err = String::from_utf8_lossy(&up_b.stderr);
    assert!(
        err.contains("another Magpie-Rust gateway") && err.contains("--listen"),
        "{err}"
    );
    // First HOME's gateway must remain healthy and untouched.
    let status_a = run_for(home_a.path(), &["status", "--json"]);
    assert!(status_a.status.success());
    let status_a_json: serde_json::Value = serde_json::from_slice(&status_a.stdout).unwrap();
    assert_eq!(status_a_json["running"], true);
    assert_eq!(status_a_json["pid"].to_string(), pid_a);
    assert!(run_for(home_a.path(), &["down"]).status.success());
}

#[test]
fn up_and_down_support_relative_home_flag() {
    struct DownGuard(std::path::PathBuf);
    impl Drop for DownGuard {
        fn drop(&mut self) {
            let _ = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
                .arg("--home")
                .arg(&self.0)
                .arg("down")
                .output();
        }
    }

    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let parent = tempfile::tempdir().unwrap();
    let rel_home = "./rel-home";
    let abs_home = parent.path().join("rel-home");
    fs::create_dir_all(&abs_home).unwrap();
    let _guard = DownGuard(abs_home);

    let free_guard = TcpListener::bind("127.0.0.1:0").unwrap();
    let listen = free_guard.local_addr().unwrap().to_string();
    drop(free_guard);

    let run_rel = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        cmd.current_dir(parent.path())
            .arg("--home")
            .arg(rel_home)
            .args(args)
            .output()
            .unwrap()
    };

    assert!(
        run_rel(&[
            "init",
            "--upstream",
            "http://127.0.0.1:9",
            "--listen",
            &listen
        ])
        .status
        .success()
    );
    let up = run_rel(&["up"]);
    assert!(
        up.status.success(),
        "relative --home up failed: stdout={} stderr={}",
        String::from_utf8_lossy(&up.stdout),
        String::from_utf8_lossy(&up.stderr)
    );
    let st = run_rel(&["status", "--json"]);
    assert!(st.status.success());
    let st_json: serde_json::Value = serde_json::from_slice(&st.stdout).unwrap();
    assert_eq!(st_json["running"], true, "{st_json}");
    let down = run_rel(&["down"]);
    assert!(
        down.status.success(),
        "relative --home down failed: stderr={}",
        String::from_utf8_lossy(&down.stderr)
    );
}

#[cfg(unix)]
#[test]
fn home_symlink_parent_dotdot_resolves_physically_not_lexically() {
    use std::os::unix::fs::symlink;

    struct DownGuard(std::path::PathBuf);
    impl Drop for DownGuard {
        fn drop(&mut self) {
            let _ = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
                .arg("--home")
                .arg(&self.0)
                .arg("down")
                .output();
        }
    }

    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = tempfile::tempdir().unwrap();
    let nested = root.path().join("b/nested");
    fs::create_dir_all(&nested).unwrap();
    symlink(&nested, root.path().join("a")).unwrap();
    let home_via_link_parent = root.path().join("a/..");
    let expected_home = root.path().join("b");

    let up_guard = TcpListener::bind("127.0.0.1:0").unwrap();
    let upstream_addr = up_guard.local_addr().unwrap();
    let listen_guard = TcpListener::bind("127.0.0.1:0").unwrap();
    let listen_addr = listen_guard.local_addr().unwrap().to_string();
    drop(up_guard);
    drop(listen_guard);

    let run_phys = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        cmd.arg("--home")
            .arg(&home_via_link_parent)
            .args(args)
            .output()
            .unwrap()
    };

    let init = run_phys(&[
        "init",
        "--upstream",
        &format!("http://{upstream_addr}"),
        "--listen",
        &listen_addr,
    ]);
    assert!(
        init.status.success(),
        "init via H/a/.. failed: stderr={}",
        String::from_utf8_lossy(&init.stderr)
    );
    assert!(
        expected_home
            .join(".config/magpie-rust/magpie-rust.env")
            .is_file(),
        "H/a/.. must resolve physically to H/b/.config"
    );
    assert!(
        !root.path().join(".config").exists(),
        "H/a/.. must not lexically collapse to H/.config"
    );

    let _guard = DownGuard(expected_home);
    let up = run_phys(&["up"]);
    assert!(
        up.status.success(),
        "up via H/a/.. failed: stderr={}",
        String::from_utf8_lossy(&up.stderr)
    );
    let st = run_phys(&["status", "--json"]);
    assert!(st.status.success());
    let st_json: serde_json::Value = serde_json::from_slice(&st.stdout).unwrap();
    assert_eq!(st_json["running"], true, "{st_json}");
    assert!(run_phys(&["down"]).status.success());
}

#[test]
fn relative_magpie_rust_config_without_home_works_for_up_status_down() {
    struct DownGuard(std::path::PathBuf, std::path::PathBuf);
    impl Drop for DownGuard {
        fn drop(&mut self) {
            let _ = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
                .current_dir(&self.0)
                .env_remove("MAGPIE_RUST_HOME")
                .env("MAGPIE_RUST_CONFIG", &self.1)
                .arg("down")
                .output();
        }
    }

    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let work = tempfile::tempdir().unwrap();
    let rel_dir = work.path().join("rel-cfg");
    fs::create_dir_all(&rel_dir).unwrap();

    let free_guard = TcpListener::bind("127.0.0.1:0").unwrap();
    let listen = free_guard.local_addr().unwrap().to_string();
    drop(free_guard);

    let rel_cfg = std::path::PathBuf::from("rel-cfg/custom.env");
    fs::write(
        work.path().join(&rel_cfg),
        format!("MAGPIE_RUST_UPSTREAM=http://127.0.0.1:9\nMAGPIE_RUST_LISTEN={listen}\n"),
    )
    .unwrap();

    let run_cfg = |cfg_rel: &std::path::Path, args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        cmd.current_dir(work.path())
            .env("HOME", work.path())
            .env("USERPROFILE", work.path())
            .env("MAGPIE_RUST_CONFIG", cfg_rel)
            .args(args)
            .output()
            .unwrap()
    };

    let _guard = DownGuard(work.path().to_path_buf(), rel_cfg.clone());
    let up = run_cfg(&rel_cfg, &["up"]);
    assert!(
        up.status.success(),
        "relative MAGPIE_RUST_CONFIG up failed: stdout={} stderr={}",
        String::from_utf8_lossy(&up.stdout),
        String::from_utf8_lossy(&up.stderr)
    );
    let st = run_cfg(&rel_cfg, &["status", "--json"]);
    assert!(st.status.success());
    let st_json: serde_json::Value = serde_json::from_slice(&st.stdout).unwrap();
    assert_eq!(st_json["running"], true, "{st_json}");
    let up_again = run_cfg(&rel_cfg, &["up"]);
    assert!(up_again.status.success());
    assert!(
        String::from_utf8_lossy(&up_again.stdout).contains("Already running"),
        "{}",
        String::from_utf8_lossy(&up_again.stdout)
    );
    assert!(run_cfg(&rel_cfg, &["down"]).status.success());

    // Relative config using reserved `.pid` extension must still be rejected.
    let bad_rel = std::path::PathBuf::from("rel-cfg/custom.pid");
    let bad_content = "MAGPIE_RUST_UPSTREAM=http://127.0.0.1:9\n";
    fs::write(work.path().join(&bad_rel), bad_content).unwrap();
    let bad_up = run_cfg(&bad_rel, &["up", "--listen", &listen]);
    assert!(!bad_up.status.success());
    assert_eq!(
        fs::read_to_string(work.path().join(&bad_rel)).unwrap(),
        bad_content
    );
}

#[test]
fn auth_gateway_cross_port_401_and_status_external_service_are_not_misidentified() {
    struct DownGuard(std::path::PathBuf);
    impl Drop for DownGuard {
        fn drop(&mut self) {
            let _ = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
                .arg("--home")
                .arg(&self.0)
                .arg("down")
                .output();
        }
    }

    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let run_for = |home: &std::path::Path, extra_env: &[(&str, &str)], args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home)
            .env("USERPROFILE", home)
            .env("MAGPIE_RUST_HOME", home);
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        cmd.args(args).output().unwrap()
    };

    // 1. Start managed gateway on port A with `share on --require-key-local`.
    let home = tempfile::tempdir().unwrap();
    let guard_a = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr_a = guard_a.local_addr().unwrap().to_string();
    drop(guard_a);

    assert!(
        run_for(
            home.path(),
            &[],
            &[
                "init",
                "--upstream",
                "http://127.0.0.1:9",
                "--listen",
                &addr_a
            ],
        )
        .status
        .success()
    );
    assert!(
        run_for(
            home.path(),
            &[],
            &["share", "on", "--listen", &addr_a, "--require-key-local"],
        )
        .status
        .success()
    );
    let _guard = DownGuard(home.path().to_path_buf());
    let up_a = run_for(home.path(), &[], &["up"]);
    assert!(
        up_a.status.success(),
        "up on port A failed: stderr={}",
        String::from_utf8_lossy(&up_a.stderr)
    );

    // Mock port B serving /api/status -> 401 and /healthz -> 200 "ok".
    let listener_b = TcpListener::bind("127.0.0.1:0").unwrap();
    listener_b.set_nonblocking(true).unwrap();
    let addr_b = listener_b.local_addr().unwrap().to_string();
    let (stop_b_tx, stop_b_rx) = tokio::sync::oneshot::channel::<()>();
    let (ready_b_tx, ready_b_rx) = mpsc::channel();
    let thread_b = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener_b).unwrap();
            let app = axum::Router::new()
                .route(
                    "/api/status",
                    axum::routing::get(|| async { axum::http::StatusCode::UNAUTHORIZED }),
                )
                .route("/healthz", axum::routing::get(|| async { "ok" }));
            let _ = ready_b_tx.send(());
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = stop_b_rx.await;
                })
                .await;
        });
    });
    ready_b_rx.recv_timeout(Duration::from_secs(5)).unwrap();

    // `up --listen B` must NOT misreport port A's PID as Already running on port B!
    let up_b = run_for(home.path(), &[], &["up", "--listen", &addr_b]);
    assert!(
        !up_b.status.success(),
        "up --listen B must reject cross-port 401 fallback; stdout={} stderr={}",
        String::from_utf8_lossy(&up_b.stdout),
        String::from_utf8_lossy(&up_b.stderr)
    );
    assert!(
        !String::from_utf8_lossy(&up_b.stdout).contains("Already running"),
        "must not claim port A is Already running on port B"
    );

    // Repeating `up --listen A` must still recognize port A as Already running.
    let up_a_again = run_for(home.path(), &[], &["up", "--listen", &addr_a]);
    assert!(up_a_again.status.success());
    assert!(
        String::from_utf8_lossy(&up_a_again.stdout).contains("Already running"),
        "{}",
        String::from_utf8_lossy(&up_a_again.stdout)
    );
    assert!(run_for(home.path(), &[], &["down"]).status.success());
    let _ = stop_b_tx.send(());
    let _ = thread_b.join();

    // 2. External service returning only `{"pid":42,"upstreams":[]}` on /api/status must
    //    report `running=false` in `status --json` (not `running=true`).
    let listener_ext = TcpListener::bind("127.0.0.1:0").unwrap();
    listener_ext.set_nonblocking(true).unwrap();
    let addr_ext = listener_ext.local_addr().unwrap().to_string();
    let (stop_e_tx, stop_e_rx) = tokio::sync::oneshot::channel::<()>();
    let (ready_e_tx, ready_e_rx) = mpsc::channel();
    let thread_e = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener_ext).unwrap();
            let app = axum::Router::new().route(
                "/api/status",
                axum::routing::get(|| async {
                    (
                        axum::http::StatusCode::OK,
                        [(axum::http::header::CONTENT_TYPE, "application/json")],
                        r#"{"pid":42,"upstreams":[]}"#,
                    )
                }),
            );
            let _ = ready_e_tx.send(());
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = stop_e_rx.await;
                })
                .await;
        });
    });
    ready_e_rx.recv_timeout(Duration::from_secs(5)).unwrap();

    let home_ext = tempfile::tempdir().unwrap();
    let st_ext = run_for(
        home_ext.path(),
        &[("MAGPIE_RUST_LISTEN", &addr_ext)],
        &["status", "--json", "--offline"],
    );
    assert!(st_ext.status.success());
    let st_ext_json: serde_json::Value = serde_json::from_slice(&st_ext.stdout).unwrap();
    assert_eq!(
        st_ext_json["running"], false,
        "external /api/status stub must not be reported as running=true: {st_ext_json}"
    );
    assert!(st_ext_json["pid"].is_null(), "{st_ext_json}");
    let _ = stop_e_tx.send(());
    let _ = thread_e.join();
}

#[test]
fn up_rejects_hardlinked_log_and_lease_files_without_mutating_config() {
    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    let free_guard = TcpListener::bind("127.0.0.1:0").unwrap();
    let listen = free_guard.local_addr().unwrap().to_string();
    drop(free_guard);

    let run_in = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("MAGPIE_RUST_HOME", home.path())
            .args(args)
            .output()
            .unwrap()
    };

    assert!(
        run_in(&[
            "init",
            "--upstream",
            "http://127.0.0.1:9",
            "--listen",
            &listen
        ])
        .status
        .success()
    );
    let cfg_dir = home.path().join(".config/magpie-rust");
    let env_cfg = cfg_dir.join("magpie-rust.env");
    let original_bytes = fs::read(&env_cfg).unwrap();

    // 1. Hardlink magpie-rust.log -> magpie-rust.env: `up` must fail without appending logs to config!
    let log_path = cfg_dir.join("magpie-rust.log");
    fs::hard_link(&env_cfg, &log_path).unwrap();
    let up_log_hl = run_in(&["up"]);
    assert!(
        !up_log_hl.status.success(),
        "up must reject hardlinked magpie-rust.log; stdout={} stderr={}",
        String::from_utf8_lossy(&up_log_hl.stdout),
        String::from_utf8_lossy(&up_log_hl.stderr)
    );
    assert_eq!(
        fs::read(&env_cfg).unwrap(),
        original_bytes,
        "magpie-rust.env must not be polluted by hardlinked magpie-rust.log"
    );
    assert!(!cfg_dir.join("magpie-rust.pid").exists());
    fs::remove_file(&log_path).unwrap();

    // 2. Hardlink magpie-rust.pid -> magpie-rust.env: `up` must fail and leave config untouched!
    let pid_path = cfg_dir.join("magpie-rust.pid");
    fs::hard_link(&env_cfg, &pid_path).unwrap();
    let up_pid_hl = run_in(&["up"]);
    assert!(
        !up_pid_hl.status.success(),
        "up must reject hardlinked magpie-rust.pid"
    );
    assert_eq!(
        fs::read(&env_cfg).unwrap(),
        original_bytes,
        "magpie-rust.env must remain untouched when .pid is hardlinked to it"
    );
    fs::remove_file(&pid_path).unwrap();
}

#[test]
fn http_200_cross_port_pid_spoof_and_empty_ledger_status_rejected_while_multi_serve_works() {
    struct DownGuard(std::path::PathBuf);
    impl Drop for DownGuard {
        fn drop(&mut self) {
            let _ = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
                .arg("--home")
                .arg(&self.0)
                .arg("down")
                .output();
        }
    }

    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let run_for = |home: &std::path::Path, extra_env: &[(&str, &str)], args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home)
            .env("USERPROFILE", home)
            .env("MAGPIE_RUST_HOME", home);
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        cmd.args(args).output().unwrap()
    };

    // 1. Managed gateway A running on port A; mock B returns HTTP 200 with A's exact PID.
    let home_a = tempfile::tempdir().unwrap();
    let guard_a = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr_a = guard_a.local_addr().unwrap().to_string();
    drop(guard_a);

    assert!(
        run_for(
            home_a.path(),
            &[],
            &[
                "init",
                "--upstream",
                "http://127.0.0.1:9",
                "--listen",
                &addr_a
            ],
        )
        .status
        .success()
    );
    let _guard_a = DownGuard(home_a.path().to_path_buf());
    assert!(run_for(home_a.path(), &[], &["up"]).status.success());
    let pid_a: u64 = fs::read_to_string(home_a.path().join(".config/magpie-rust/magpie-rust.pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();

    let listener_b = TcpListener::bind("127.0.0.1:0").unwrap();
    listener_b.set_nonblocking(true).unwrap();
    let addr_b = listener_b.local_addr().unwrap().to_string();
    let (stop_b_tx, stop_b_rx) = tokio::sync::oneshot::channel::<()>();
    let (ready_b_tx, ready_b_rx) = mpsc::channel();
    let body_b = serde_json::json!({"pid": pid_a, "upstreams": []}).to_string();
    let thread_b = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener_b).unwrap();
            let app = axum::Router::new().route(
                "/api/status",
                axum::routing::get(move || {
                    let body = body_b.clone();
                    async move {
                        (
                            axum::http::StatusCode::OK,
                            [(axum::http::header::CONTENT_TYPE, "application/json")],
                            body,
                        )
                    }
                }),
            );
            let _ = ready_b_tx.send(());
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = stop_b_rx.await;
                })
                .await;
        });
    });
    ready_b_rx.recv_timeout(Duration::from_secs(5)).unwrap();

    let up_b = run_for(home_a.path(), &[], &["up", "--listen", &addr_b]);
    assert!(
        !up_b.status.success(),
        "up --listen B must reject HTTP 200 cross-port PID spoof; stdout={} stderr={}",
        String::from_utf8_lossy(&up_b.stdout),
        String::from_utf8_lossy(&up_b.stderr)
    );
    assert!(
        !String::from_utf8_lossy(&up_b.stdout).contains("Already running"),
        "must not report Already running on port B"
    );
    // Gateway A on port A must still be healthy and recognized by `up --listen A`.
    let up_a_again = run_for(home_a.path(), &[], &["up", "--listen", &addr_a]);
    assert!(up_a_again.status.success());
    assert!(
        String::from_utf8_lossy(&up_a_again.stdout).contains("Already running"),
        "{}",
        String::from_utf8_lossy(&up_a_again.stdout)
    );
    assert!(run_for(home_a.path(), &[], &["down"]).status.success());
    let _ = stop_b_tx.send(());
    let _ = thread_b.join();

    // 2. Unleased external service returning empty `totals: {}` and `state_path: null`
    //    must report `running=false` and `pid=null` in `status --json`.
    let listener_c = TcpListener::bind("127.0.0.1:0").unwrap();
    listener_c.set_nonblocking(true).unwrap();
    let addr_c = listener_c.local_addr().unwrap().to_string();
    let (stop_c_tx, stop_c_rx) = tokio::sync::oneshot::channel::<()>();
    let (ready_c_tx, ready_c_rx) = mpsc::channel();
    let thread_c = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener_c).unwrap();
            let app = axum::Router::new().route(
                "/api/status",
                axum::routing::get(|| async {
                    (
                        axum::http::StatusCode::OK,
                        [(axum::http::header::CONTENT_TYPE, "application/json")],
                        r#"{"pid":42,"upstreams":[],"usage_ledger":{"totals":{},"state_path":null}}"#,
                    )
                }),
            );
            let _ = ready_c_tx.send(());
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = stop_c_rx.await;
                })
                .await;
        });
    });
    ready_c_rx.recv_timeout(Duration::from_secs(5)).unwrap();

    let home_c = tempfile::tempdir().unwrap();
    let st_c = run_for(
        home_c.path(),
        &[("MAGPIE_RUST_LISTEN", &addr_c)],
        &["status", "--json", "--offline"],
    );
    assert!(st_c.status.success());
    let st_c_json: serde_json::Value = serde_json::from_slice(&st_c.stdout).unwrap();
    assert_eq!(
        st_c_json["running"], false,
        "empty-ledger unleased external stub must not report running=true: {st_c_json}"
    );
    assert!(st_c_json["pid"].is_null(), "{st_c_json}");
    let _ = stop_c_tx.send(());
    let _ = thread_c.join();

    // 3. Two foreground `serve` instances sharing the same HOME must both be recognized
    //    on their respective ports by `status --json` via `live-gateways/`.
    let home_multi = tempfile::tempdir().unwrap();
    let spawn_fg = |home: &std::path::Path| -> (std::process::Child, String) {
        use std::io::{BufRead, BufReader};
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        let mut child = cmd
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env("MAGPIE_RUST_HOME", home)
            .args([
                "serve",
                "--upstream",
                "http://127.0.0.1:9",
                "--listen",
                "127.0.0.1:0",
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn foreground serve");
        let stderr = child.stderr.take().unwrap();
        let mut reader = BufReader::new(stderr);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let ready: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(ready["event"], "listening", "{line}");
        let addr = ready["address"].as_str().unwrap().to_owned();
        std::thread::spawn(move || {
            let mut sink = String::new();
            while reader.read_line(&mut sink).is_ok_and(|n| n > 0) {
                sink.clear();
            }
        });
        (child, addr)
    };
    let (mut fg1, addr1) = spawn_fg(home_multi.path());
    let (mut fg2, addr2) = spawn_fg(home_multi.path());
    let pid1 = fg1.id();
    let pid2 = fg2.id();

    let st1 = run_for(
        home_multi.path(),
        &[("MAGPIE_RUST_LISTEN", &addr1)],
        &["status", "--json", "--offline"],
    );
    let st2 = run_for(
        home_multi.path(),
        &[("MAGPIE_RUST_LISTEN", &addr2)],
        &["status", "--json", "--offline"],
    );
    let _ = fg1.kill();
    let _ = fg1.wait();
    let _ = fg2.kill();
    let _ = fg2.wait();

    assert!(st1.status.success());
    assert!(st2.status.success());
    let j1: serde_json::Value = serde_json::from_slice(&st1.stdout).unwrap();
    let j2: serde_json::Value = serde_json::from_slice(&st2.stdout).unwrap();
    assert_eq!(j1["running"], true, "{j1}");
    assert_eq!(j1["pid"], pid1, "{j1}");
    assert_eq!(j2["running"], true, "{j2}");
    assert_eq!(j2["pid"], pid2, "{j2}");
}

#[test]
fn down_propagates_final_ledger_flush_failure_and_preserves_legacy_compat() {
    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let run_for = |home: &std::path::Path, extra_env: &[(&str, &str)], args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home)
            .env("USERPROFILE", home)
            .env("MAGPIE_RUST_HOME", home)
            .args(args);
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        cmd.output().expect("run magpie-rust")
    };

    // 1. Legacy compatibility: empty `.running` (older pre-fix daemon) exits 0 on `down`.
    {
        use fs2::FileExt;
        let legacy_home = tempfile::tempdir().unwrap();
        let cfg_dir = legacy_home.path().join(".config").join("magpie-rust");
        fs::create_dir_all(&cfg_dir).unwrap();
        fs::write(cfg_dir.join("magpie-rust.pid"), "99991").unwrap();
        let run_path = cfg_dir.join("magpie-rust.running");
        let lock_file = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&run_path)
            .unwrap();
        lock_file.try_lock_exclusive().unwrap();
        let pid_path = cfg_dir.join("magpie-rust.pid");
        let releaser = std::thread::spawn(move || {
            for _ in 0..80 {
                if !pid_path.exists() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            drop(lock_file);
        });
        let down_legacy = run_for(legacy_home.path(), &[], &["down"]);
        releaser.join().unwrap();
        assert!(
            down_legacy.status.success(),
            "legacy empty .running must succeed on down: stderr={}",
            String::from_utf8_lossy(&down_legacy.stderr)
        );
        assert!(
            String::from_utf8_lossy(&down_legacy.stdout).contains("Released gateway PID 99991")
        );
    }

    // 2. Real managed gateway with mock upstream: normal `down` exits 0; read-only final flush
    //    failure makes `down` exit non-zero with sanitized pending counts.
    let upstream_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    upstream_listener.set_nonblocking(true).unwrap();
    let upstream_addr = upstream_listener.local_addr().unwrap();
    let (stop_up_tx, stop_up_rx) = tokio::sync::oneshot::channel::<()>();
    let (ready_up_tx, ready_up_rx) = mpsc::channel();
    let up_thread = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(upstream_listener).unwrap();
            let app = axum::Router::new().fallback(|| async {
                (
                    axum::http::StatusCode::OK,
                    [(axum::http::header::CONTENT_TYPE, "application/json")],
                    r#"{"id":"msg_1","type":"message","role":"assistant","model":"claude-test","content":[{"type":"text","text":"ok"}],"stop_reason":"end_turn","usage":{"input_tokens":10,"output_tokens":5}}"#,
                )
            });
            let _ = ready_up_tx.send(());
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = stop_up_rx.await;
                })
                .await;
        });
    });
    ready_up_rx.recv_timeout(Duration::from_secs(5)).unwrap();

    let home = tempfile::tempdir().unwrap();
    let probe = TcpListener::bind("127.0.0.1:0").unwrap();
    let gw_addr = probe.local_addr().unwrap().to_string();
    drop(probe);
    assert!(
        run_for(
            home.path(),
            &[],
            &[
                "init",
                "--upstream",
                &format!("http://{upstream_addr}"),
                "--listen",
                &gw_addr,
            ],
        )
        .status
        .success()
    );

    // 2a. Clean shutdown succeeds with exit 0.
    let up1 = run_for(home.path(), &[], &["up"]);
    assert!(
        up1.status.success(),
        "up1 failed: {}",
        String::from_utf8_lossy(&up1.stderr)
    );
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let http = reqwest::Client::builder()
        .no_proxy()
        .pool_max_idle_per_host(0)
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let send_one = |tag: &str| {
        rt.block_on(async {
            let resp = http
                .post(format!("http://{gw_addr}/v1/messages"))
                .header("anthropic-version", "2023-06-01")
                .header("x-api-key", "local")
                .json(&serde_json::json!({
                    "model": "claude-test",
                    "max_tokens": 8,
                    "messages": [{"role": "user", "content": tag}]
                }))
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), 200);
            let _ = resp.bytes().await.unwrap();
        });
    };
    send_one("clean-1");
    let down1 = run_for(home.path(), &[], &["down"]);
    assert!(
        down1.status.success(),
        "clean down must exit 0: stderr={}",
        String::from_utf8_lossy(&down1.stderr)
    );
    assert!(String::from_utf8_lossy(&down1.stdout).contains("Released gateway PID"));

    // 2b. Final flush failure (read-only usage.jsonl) must make `down` exit non-zero
    //     and report sanitized pending count from that instance.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let up2 = run_for(home.path(), &[], &["up"]);
        assert!(
            up2.status.success(),
            "up2 failed: {}",
            String::from_utf8_lossy(&up2.stderr)
        );
        send_one("ro-before");
        let flushed: serde_json::Value = rt.block_on(async {
            http.get(format!("http://{gw_addr}/api/status?flush=true"))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap()
        });
        assert_eq!(flushed["usage_ledger"]["flush"]["persisted"], true);
        let cfg_dir = home.path().join(".config").join("magpie-rust");
        let jsonl = cfg_dir.join("usage.jsonl");
        fs::set_permissions(&jsonl, fs::Permissions::from_mode(0o444)).unwrap();

        send_one("ro-pending");
        let pending_st: serde_json::Value = rt.block_on(async {
            http.get(format!("http://{gw_addr}/api/status?flush=true"))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap()
        });
        assert_eq!(
            pending_st["usage_ledger"]["flush"]["status"],
            "pending_retry"
        );
        assert_eq!(pending_st["usage_ledger"]["flush"]["pending_events"], 1);

        let down2 = run_for(home.path(), &[], &["down"]);
        fs::set_permissions(&jsonl, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(
            !down2.status.success(),
            "down MUST exit non-zero when final ledger flush fails! stdout={} stderr={}",
            String::from_utf8_lossy(&down2.stdout),
            String::from_utf8_lossy(&down2.stderr)
        );
        let err_text = String::from_utf8_lossy(&down2.stderr);
        assert!(
            err_text.contains("status=pending_retry") && err_text.contains("pending_events=1"),
            "down stderr must report sanitized pending counts: {err_text}"
        );
    }

    let _ = stop_up_tx.send(());
    let _ = up_thread.join();
}

#[test]
fn missing_listen_unleased_spoof_and_foreground_auth_status_boundaries() {
    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let run_for = |home: &std::path::Path, extra_env: &[(&str, &str)], args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home)
            .env("USERPROFILE", home)
            .env("MAGPIE_RUST_HOME", home)
            .args(args);
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        cmd.output().expect("run magpie-rust")
    };

    // 1. Managed gateway on port A; delete `.listen`; port B spoofs A's PID ->
    //    `up --listen B` must fail (not Already running), while `up --listen A` succeeds.
    let home_a = tempfile::tempdir().unwrap();
    let probe_a = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr_a = probe_a.local_addr().unwrap().to_string();
    drop(probe_a);
    assert!(
        run_for(
            home_a.path(),
            &[],
            &[
                "init",
                "--upstream",
                "http://127.0.0.1:9",
                "--listen",
                &addr_a
            ],
        )
        .status
        .success()
    );
    let up_a = run_for(home_a.path(), &[], &["up"]);
    assert!(
        up_a.status.success(),
        "{}",
        String::from_utf8_lossy(&up_a.stderr)
    );
    let cfg_a = home_a.path().join(".config").join("magpie-rust");
    let pid_a: u64 = fs::read_to_string(cfg_a.join("magpie-rust.pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    fs::remove_file(cfg_a.join("magpie-rust.listen")).unwrap();

    let listener_b = TcpListener::bind("127.0.0.1:0").unwrap();
    listener_b.set_nonblocking(true).unwrap();
    let addr_b = listener_b.local_addr().unwrap().to_string();
    let (stop_b_tx, stop_b_rx) = tokio::sync::oneshot::channel::<()>();
    let (ready_b_tx, ready_b_rx) = mpsc::channel();
    let thread_b = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener_b).unwrap();
            let body = format!(r#"{{"pid":{pid_a},"upstreams":[]}}"#);
            let app = axum::Router::new().route(
                "/api/status",
                axum::routing::get(move || {
                    let body = body.clone();
                    async move {
                        (
                            axum::http::StatusCode::OK,
                            [(axum::http::header::CONTENT_TYPE, "application/json")],
                            body,
                        )
                    }
                }),
            );
            let _ = ready_b_tx.send(());
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = stop_b_rx.await;
                })
                .await;
        });
    });
    ready_b_rx.recv_timeout(Duration::from_secs(5)).unwrap();

    let up_b = run_for(home_a.path(), &[], &["up", "--listen", &addr_b]);
    assert!(
        !up_b.status.success(),
        "up --listen B must fail when .listen is missing and B spoofs A's PID! stdout={} stderr={}",
        String::from_utf8_lossy(&up_b.stdout),
        String::from_utf8_lossy(&up_b.stderr)
    );
    let up_a_again = run_for(home_a.path(), &[], &["up", "--listen", &addr_a]);
    assert!(
        up_a_again.status.success()
            && String::from_utf8_lossy(&up_a_again.stdout).contains("Already running"),
        "up --listen A must still confirm ownership via live-gateways/: stdout={} stderr={}",
        String::from_utf8_lossy(&up_a_again.stdout),
        String::from_utf8_lossy(&up_a_again.stderr)
    );
    assert!(run_for(home_a.path(), &[], &["down"]).status.success());
    let _ = stop_b_tx.send(());
    let _ = thread_b.join();

    // 2. Unleased external spoof returning matching `state_path` and core fields must report
    //    `running=false`, `pid=null`, `ownership="unknown"` and human `? Unknown`.
    let home_c = tempfile::tempdir().unwrap();
    let expected_state = home_c
        .path()
        .join(".config")
        .join("magpie-rust")
        .join("usage-state.json")
        .display()
        .to_string();
    let listener_c = TcpListener::bind("127.0.0.1:0").unwrap();
    listener_c.set_nonblocking(true).unwrap();
    let addr_c = listener_c.local_addr().unwrap().to_string();
    let (stop_c_tx, stop_c_rx) = tokio::sync::oneshot::channel::<()>();
    let (ready_c_tx, ready_c_rx) = mpsc::channel();
    let thread_c = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener_c).unwrap();
            let body = serde_json::json!({
                "pid": 777,
                "upstreams": [],
                "failover_count": 0,
                "recent_requests": [],
                "usage_ledger": {
                    "totals": {"requests": 3},
                    "state_path": expected_state,
                }
            })
            .to_string();
            let app = axum::Router::new().route(
                "/api/status",
                axum::routing::get(move || {
                    let body = body.clone();
                    async move {
                        (
                            axum::http::StatusCode::OK,
                            [(axum::http::header::CONTENT_TYPE, "application/json")],
                            body,
                        )
                    }
                }),
            );
            let _ = ready_c_tx.send(());
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = stop_c_rx.await;
                })
                .await;
        });
    });
    ready_c_rx.recv_timeout(Duration::from_secs(5)).unwrap();

    let st_c = run_for(
        home_c.path(),
        &[("MAGPIE_RUST_LISTEN", &addr_c)],
        &["status", "--json", "--offline"],
    );
    assert!(st_c.status.success());
    let st_c_json: serde_json::Value = serde_json::from_slice(&st_c.stdout).unwrap();
    assert_eq!(st_c_json["running"], false, "{st_c_json}");
    assert!(st_c_json["pid"].is_null(), "{st_c_json}");
    assert_eq!(st_c_json["ownership"], "unknown", "{st_c_json}");

    let st_c_human = run_for(
        home_c.path(),
        &[("MAGPIE_RUST_LISTEN", &addr_c)],
        &["status", "--offline"],
    );
    assert!(st_c_human.status.success());
    let human_text = String::from_utf8_lossy(&st_c_human.stdout);
    assert!(
        human_text.contains("? Unknown"),
        "expected ? Unknown for unverified listener, got: {human_text}"
    );
    let _ = stop_c_tx.send(());
    let _ = thread_c.join();

    // 3. Foreground `serve` with `share on --require-key-local`: unauth HTTP returns 401,
    //    same HOME `status --json` recognizes running+pid, other HOME reports unknown.
    let home_fg = tempfile::tempdir().unwrap();
    let home_other = tempfile::tempdir().unwrap();
    assert!(
        run_for(home_fg.path(), &[], &["share", "on", "--require-key-local"],)
            .status
            .success()
    );
    use std::io::{BufRead, BufReader};
    let mut fg_cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    for (k, _) in std::env::vars() {
        if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
            fg_cmd.env_remove(k);
        }
    }
    let mut fg_child = fg_cmd
        .env("HOME", home_fg.path())
        .env("USERPROFILE", home_fg.path())
        .env("MAGPIE_RUST_HOME", home_fg.path())
        .args([
            "serve",
            "--upstream",
            "http://127.0.0.1:9",
            "--listen",
            "127.0.0.1:0",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn foreground auth serve");
    let fg_pid = fg_child.id();
    let stderr = fg_child.stderr.take().unwrap();
    let mut reader = BufReader::new(stderr);
    let mut ready_line = String::new();
    reader.read_line(&mut ready_line).unwrap();
    let ready: serde_json::Value = serde_json::from_str(&ready_line).unwrap();
    assert_eq!(ready["event"], "listening", "{ready_line}");
    let fg_addr = ready["address"].as_str().unwrap().to_owned();
    std::thread::spawn(move || {
        let mut sink = String::new();
        while reader.read_line(&mut sink).is_ok_and(|n| n > 0) {
            sink.clear();
        }
    });

    // Unauthenticated HTTP must still return 401.
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let unauth_status = rt.block_on(async {
        reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap()
            .get(format!("http://{fg_addr}/api/status"))
            .send()
            .await
            .unwrap()
            .status()
    });
    assert_eq!(unauth_status, reqwest::StatusCode::UNAUTHORIZED);

    // Same HOME recognizes its foreground authenticated serve.
    let st_own = run_for(
        home_fg.path(),
        &[("MAGPIE_RUST_LISTEN", &fg_addr)],
        &["status", "--json", "--offline"],
    );
    // Another HOME must NOT claim ownership.
    let st_other = run_for(
        home_other.path(),
        &[("MAGPIE_RUST_LISTEN", &fg_addr)],
        &["status", "--json", "--offline"],
    );
    let _ = fg_child.kill();
    let _ = fg_child.wait();

    assert!(st_own.status.success());
    let own_json: serde_json::Value = serde_json::from_slice(&st_own.stdout).unwrap();
    assert_eq!(own_json["running"], true, "{own_json}");
    assert_eq!(own_json["pid"], fg_pid, "{own_json}");
    assert_eq!(own_json["ownership"], "confirmed", "{own_json}");

    assert!(st_other.status.success());
    let other_json: serde_json::Value = serde_json::from_slice(&st_other.stdout).unwrap();
    assert_eq!(other_json["running"], false, "{other_json}");
    assert!(other_json["pid"].is_null(), "{other_json}");
    assert_eq!(other_json["ownership"], "unknown", "{other_json}");
}

#[test]
fn quota_lock_failure_distinguishes_readonly_recoverable_and_unsynchronized() {
    let run_for = |home: &std::path::Path, args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home)
            .env("USERPROFILE", home)
            .env("MAGPIE_RUST_HOME", home)
            .env("MAGPIE_RUST_LISTEN", "127.0.0.1:1")
            .args(args)
            .output()
            .expect("run magpie-rust")
    };

    let home = tempfile::tempdir().unwrap();
    let cfg_dir = home.path().join(".config").join("magpie-rust");
    fs::create_dir_all(&cfg_dir).unwrap();
    // Seed a valid persisted ledger file directly without starting any daemon.
    let event = serde_json::json!({
        "time_unix_ms": 1_750_000_000_000u64,
        "provider": "mock-p",
        "agent": "claude",
        "client": "claude",
        "model": "claude-test",
        "route": "/v1/messages",
        "status": 200,
        "failed": false,
        "failover": false,
        "input_bytes": 32,
        "output_bytes": 64,
        "input_tokens": 10,
        "output_tokens": 5,
        "cache_read_tokens": 0,
        "cache_write_tokens": 0,
        "estimated_input_tokens": 0,
        "estimated_output_tokens": 0,
        "cost_usd": 0.0,
        "priced": false,
        "cache_saved_usd": 0.0,
        "ttfb_ms": 1.0,
        "duration_ms": 2.0
    });
    fs::write(cfg_dir.join("usage.jsonl"), format!("{event}\n")).unwrap();

    // 1. Healthy writable dir -> locked & disk_synced=true.
    let q_ok = run_for(home.path(), &["quota", "--json", "--offline"]);
    assert!(q_ok.status.success());
    let j_ok: serde_json::Value = serde_json::from_slice(&q_ok.stdout).unwrap();
    assert_eq!(j_ok["totals"]["requests"], 1, "{j_ok}");
    assert_eq!(j_ok["lock_status"], "locked", "{j_ok}");
    assert_eq!(j_ok["ledger_sync"], "synced", "{j_ok}");
    assert_eq!(j_ok["disk_synced"], true, "{j_ok}");

    // 2. Corrupt `usage.lock` (directory) -> unsynchronized & disk_synced=false.
    let lock_path = cfg_dir.join("usage.lock");
    let _ = fs::remove_file(&lock_path);
    fs::create_dir(&lock_path).unwrap();
    let q_bad = run_for(home.path(), &["quota", "--json", "--offline"]);
    assert!(q_bad.status.success());
    let j_bad: serde_json::Value = serde_json::from_slice(&q_bad.stdout).unwrap();
    assert_eq!(j_bad["totals"]["requests"], 1, "{j_bad}");
    assert_eq!(j_bad["lock_status"], "unsynchronized", "{j_bad}");
    assert_eq!(j_bad["ledger_sync"], "unsynchronized", "{j_bad}");
    assert_eq!(j_bad["disk_synced"], false, "{j_bad}");
    fs::remove_dir(&lock_path).unwrap();

    // 3. Read-only directory (`0555`) -> read-only quota remains usable and reports
    //    `readonly_recoverable` / `readonly_unlocked` without falsely claiming disk_synced=true.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&cfg_dir, fs::Permissions::from_mode(0o555)).unwrap();
        let q_ro = run_for(home.path(), &["quota", "--json", "--offline"]);
        fs::set_permissions(&cfg_dir, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            q_ro.status.success(),
            "read-only quota must stay usable: stderr={}",
            String::from_utf8_lossy(&q_ro.stderr)
        );
        let j_ro: serde_json::Value = serde_json::from_slice(&q_ro.stdout).unwrap();
        assert_eq!(j_ro["totals"]["requests"], 1, "{j_ro}");
        assert_eq!(j_ro["lock_status"], "readonly_recoverable", "{j_ro}");
        assert_eq!(j_ro["ledger_sync"], "readonly_unlocked", "{j_ro}");
        assert_eq!(j_ro["disk_synced"], false, "{j_ro}");
    }
}

#[test]
fn quota_in_memory_and_unreadable_or_corrupt_jsonl_never_claim_disk_synced() {
    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let run_env = |home: &std::path::Path, extra_env: &[(&str, &str)], args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home).env("USERPROFILE", home).args(args);
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        cmd.output().expect("run magpie-rust")
    };

    // 1. In-memory only (MAGPIE_RUST_CONFIG under nonexistent/local.env):
    //    must NEVER report disk_synced=true, and must separate live in-memory requests from disk.
    let mem_home = tempfile::tempdir().unwrap();
    let nonexistent_dir = mem_home.path().join("nonexistent");
    let mem_cfg = nonexistent_dir.join("local.env");
    let mem_cfg_str = mem_cfg.to_string_lossy().into_owned();

    // 1a. Offline (no live gateway): not_configured and disk_synced=false, no dir created.
    let q_off = run_env(
        mem_home.path(),
        &[
            ("MAGPIE_RUST_CONFIG", mem_cfg_str.as_str()),
            ("MAGPIE_RUST_LISTEN", "127.0.0.1:1"),
        ],
        &["quota", "--offline", "--json"],
    );
    assert!(q_off.status.success());
    let j_off: serde_json::Value = serde_json::from_slice(&q_off.stdout).unwrap();
    assert_eq!(j_off["lock_status"], "not_configured", "{j_off}");
    assert_eq!(j_off["ledger_sync"], "not_configured", "{j_off}");
    assert_eq!(j_off["disk_synced"], false, "{j_off}");
    assert!(!nonexistent_dir.exists(), "must not create nonexistent dir");

    // 1b. Live foreground in-memory serve with 1 request: disk totals stay 0, in-memory totals show 1.
    let upstream_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    upstream_listener.set_nonblocking(true).unwrap();
    let upstream_addr = upstream_listener.local_addr().unwrap();
    let (stop_up_tx, stop_up_rx) = tokio::sync::oneshot::channel::<()>();
    let (ready_up_tx, ready_up_rx) = mpsc::channel();
    let up_thread = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(upstream_listener).unwrap();
            let app = axum::Router::new().fallback(|| async {
                (
                    axum::http::StatusCode::OK,
                    [(axum::http::header::CONTENT_TYPE, "application/json")],
                    r#"{"id":"msg_m","type":"message","role":"assistant","model":"claude-mem","content":[{"type":"text","text":"ok"}],"stop_reason":"end_turn","usage":{"input_tokens":11,"output_tokens":4}}"#,
                )
            });
            let _ = ready_up_tx.send(());
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = stop_up_rx.await;
                })
                .await;
        });
    });
    ready_up_rx.recv_timeout(Duration::from_secs(5)).unwrap();

    use std::io::{BufRead, BufReader};
    let mut fg_cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    for (k, _) in std::env::vars() {
        if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
            fg_cmd.env_remove(k);
        }
    }
    let mut fg_child = fg_cmd
        .env("HOME", mem_home.path())
        .env("USERPROFILE", mem_home.path())
        .env("MAGPIE_RUST_CONFIG", &mem_cfg_str)
        .args([
            "serve",
            "--upstream",
            &format!("http://{upstream_addr}"),
            "--listen",
            "127.0.0.1:0",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn in-memory serve");
    let stderr = fg_child.stderr.take().unwrap();
    let mut reader = BufReader::new(stderr);
    let mut ready_line = String::new();
    reader.read_line(&mut ready_line).unwrap();
    let ready: serde_json::Value = serde_json::from_str(&ready_line).unwrap();
    assert_eq!(ready["event"], "listening", "{ready_line}");
    let fg_addr = ready["address"].as_str().unwrap().to_owned();
    std::thread::spawn(move || {
        let mut sink = String::new();
        while reader.read_line(&mut sink).is_ok_and(|n| n > 0) {
            sink.clear();
        }
    });

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let resp = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap()
            .post(format!("http://{fg_addr}/v1/messages"))
            .header("anthropic-version", "2023-06-01")
            .header("x-api-key", "local")
            .json(&serde_json::json!({
                "model": "claude-mem",
                "max_tokens": 8,
                "messages": [{"role": "user", "content": "mem-1"}]
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), 200);
        let _ = resp.bytes().await.unwrap();
    });

    let q_mem = run_env(
        mem_home.path(),
        &[
            ("MAGPIE_RUST_CONFIG", mem_cfg_str.as_str()),
            ("MAGPIE_RUST_LISTEN", fg_addr.as_str()),
        ],
        &["quota", "--offline", "--json"],
    );
    let q_mem_human = run_env(
        mem_home.path(),
        &[
            ("MAGPIE_RUST_CONFIG", mem_cfg_str.as_str()),
            ("MAGPIE_RUST_LISTEN", fg_addr.as_str()),
        ],
        &["quota", "--offline"],
    );
    let _ = fg_child.kill();
    let _ = fg_child.wait();
    let _ = stop_up_tx.send(());
    let _ = up_thread.join();

    assert!(q_mem.status.success());
    let j_mem: serde_json::Value = serde_json::from_slice(&q_mem.stdout).unwrap();
    assert_eq!(j_mem["lock_status"], "not_configured", "{j_mem}");
    assert_eq!(j_mem["ledger_sync"], "in_memory", "{j_mem}");
    assert_eq!(j_mem["disk_synced"], false, "{j_mem}");
    assert_eq!(j_mem["totals"]["requests"], 0, "{j_mem}");
    assert_eq!(j_mem["in_memory_only"], true, "{j_mem}");
    assert_eq!(j_mem["in_memory_requests"], 1, "{j_mem}");
    assert_eq!(j_mem["in_memory_totals"]["requests"], 1, "{j_mem}");
    let mem_human_text = String::from_utf8_lossy(&q_mem_human.stdout);
    assert!(
        mem_human_text.contains("in-memory only")
            && mem_human_text.contains("live in-memory requests: 1"),
        "{mem_human_text}"
    );
    assert!(!nonexistent_dir.exists(), "must not create nonexistent dir");

    // 2. Unreadable, wholly corrupt, and partially corrupt `usage.jsonl` without valid snapshot.
    let home = tempfile::tempdir().unwrap();
    let cfg_dir = home.path().join(".config").join("magpie-rust");
    fs::create_dir_all(&cfg_dir).unwrap();
    let jsonl_path = cfg_dir.join("usage.jsonl");
    let valid_event = serde_json::json!({
        "time_unix_ms": 1_750_000_000_000u64,
        "provider": "mock-p",
        "agent": "claude",
        "client": "claude",
        "model": "claude-test",
        "route": "/v1/messages",
        "status": 200,
        "failed": false,
        "failover": false,
        "input_bytes": 32,
        "output_bytes": 64,
        "input_tokens": 10,
        "output_tokens": 5,
        "cache_read_tokens": 0,
        "cache_write_tokens": 0,
        "estimated_input_tokens": 0,
        "estimated_output_tokens": 0,
        "cost_usd": 0.0,
        "priced": false,
        "cache_saved_usd": 0.0,
        "ttfb_ms": 1.0,
        "duration_ms": 2.0
    })
    .to_string();

    let run_q = |args: &[&str]| {
        run_env(
            home.path(),
            &[
                ("MAGPIE_RUST_HOME", home.path().to_str().unwrap()),
                ("MAGPIE_RUST_LISTEN", "127.0.0.1:1"),
            ],
            args,
        )
    };

    // 2a. Unreadable `usage.jsonl` (`chmod 000`) -> unsynchronized, disk_synced=false, warning printed.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::write(&jsonl_path, format!("{valid_event}\n")).unwrap();
        fs::set_permissions(&jsonl_path, fs::Permissions::from_mode(0o000)).unwrap();
        let q_unr = run_q(&["quota", "--offline", "--json"]);
        let q_unr_human = run_q(&["quota", "--offline"]);
        fs::set_permissions(&jsonl_path, fs::Permissions::from_mode(0o600)).unwrap();

        assert!(q_unr.status.success());
        let j_unr: serde_json::Value = serde_json::from_slice(&q_unr.stdout).unwrap();
        assert_eq!(j_unr["disk_read_status"], "unreadable", "{j_unr}");
        assert_eq!(j_unr["ledger_sync"], "unsynchronized", "{j_unr}");
        assert_eq!(j_unr["disk_synced"], false, "{j_unr}");
        assert!(
            String::from_utf8_lossy(&q_unr_human.stdout).contains("unreadable"),
            "{}",
            String::from_utf8_lossy(&q_unr_human.stdout)
        );

        let q_rec = run_q(&["quota", "--offline", "--json"]);
        let j_rec: serde_json::Value = serde_json::from_slice(&q_rec.stdout).unwrap();
        assert_eq!(j_rec["totals"]["requests"], 1, "{j_rec}");
        assert_eq!(j_rec["disk_synced"], true, "{j_rec}");
    }

    // 2b. Wholly corrupt `usage.jsonl` -> corrupt, unsynchronized, disk_synced=false.
    fs::write(&jsonl_path, "not-json\n{broken\n").unwrap();
    let q_corrupt = run_q(&["quota", "--offline", "--json"]);
    let q_corrupt_human = run_q(&["quota", "--offline"]);
    let j_corrupt: serde_json::Value = serde_json::from_slice(&q_corrupt.stdout).unwrap();
    assert_eq!(j_corrupt["totals"]["requests"], 0, "{j_corrupt}");
    assert_eq!(j_corrupt["corrupt_lines"], 2, "{j_corrupt}");
    assert_eq!(j_corrupt["disk_read_status"], "corrupt", "{j_corrupt}");
    assert_eq!(j_corrupt["ledger_sync"], "unsynchronized", "{j_corrupt}");
    assert_eq!(j_corrupt["disk_synced"], false, "{j_corrupt}");
    assert!(
        String::from_utf8_lossy(&q_corrupt_human.stdout).contains("corrupt"),
        "{}",
        String::from_utf8_lossy(&q_corrupt_human.stdout)
    );

    // 2c. Partially corrupt `usage.jsonl` -> preserves valid row, partial_recovery, disk_synced=false.
    fs::write(&jsonl_path, format!("{valid_event}\n{{broken-tail\n")).unwrap();
    let q_part = run_q(&["quota", "--offline", "--json"]);
    let q_part_human = run_q(&["quota", "--offline"]);
    let j_part: serde_json::Value = serde_json::from_slice(&q_part.stdout).unwrap();
    assert_eq!(j_part["totals"]["requests"], 1, "{j_part}");
    assert_eq!(j_part["corrupt_lines"], 1, "{j_part}");
    assert_eq!(j_part["disk_read_status"], "partial_recovery", "{j_part}");
    assert_eq!(j_part["ledger_sync"], "partial_recovery", "{j_part}");
    assert_eq!(j_part["disk_synced"], false, "{j_part}");
    assert!(
        String::from_utf8_lossy(&q_part_human.stdout).contains("partially recovered"),
        "{}",
        String::from_utf8_lossy(&q_part_human.stdout)
    );
}

#[cfg(unix)]
#[test]
fn down_reports_unknown_when_running_lock_missing_or_replaced() {
    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let run_for = |home: &std::path::Path, args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home)
            .env("USERPROFILE", home)
            .env("MAGPIE_RUST_HOME", home)
            .args(args)
            .output()
            .expect("run magpie-rust")
    };

    let upstream_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    upstream_listener.set_nonblocking(true).unwrap();
    let upstream_addr = upstream_listener.local_addr().unwrap();
    let (stop_up_tx, stop_up_rx) = tokio::sync::oneshot::channel::<()>();
    let (ready_up_tx, ready_up_rx) = mpsc::channel();
    let up_thread = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(upstream_listener).unwrap();
            let app = axum::Router::new().fallback(|| async {
                (
                    axum::http::StatusCode::OK,
                    [(axum::http::header::CONTENT_TYPE, "application/json")],
                    r#"{"id":"msg_d","type":"message","role":"assistant","model":"claude-down","content":[{"type":"text","text":"ok"}],"stop_reason":"end_turn","usage":{"input_tokens":10,"output_tokens":5}}"#,
                )
            });
            let _ = ready_up_tx.send(());
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = stop_up_rx.await;
                })
                .await;
        });
    });
    ready_up_rx.recv_timeout(Duration::from_secs(5)).unwrap();

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let http = reqwest::Client::builder()
        .no_proxy()
        .pool_max_idle_per_host(0)
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();

    // 1. `.running` moved away / deleted while usage.jsonl is 0444 and 1 event is pending:
    //    `down` must NOT recreate `.running`, must exit non-zero with unknown + pre-flush failure.
    {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let probe = TcpListener::bind("127.0.0.1:0").unwrap();
        let gw_addr = probe.local_addr().unwrap().to_string();
        drop(probe);
        assert!(
            run_for(
                home.path(),
                &[
                    "init",
                    "--upstream",
                    &format!("http://{upstream_addr}"),
                    "--listen",
                    &gw_addr,
                ],
            )
            .status
            .success()
        );
        assert!(run_for(home.path(), &["up"]).status.success());

        let send_one = |tag: &str| {
            rt.block_on(async {
                let resp = http
                    .post(format!("http://{gw_addr}/v1/messages"))
                    .header("anthropic-version", "2023-06-01")
                    .header("x-api-key", "local")
                    .json(&serde_json::json!({
                        "model": "claude-down",
                        "max_tokens": 8,
                        "messages": [{"role": "user", "content": tag}]
                    }))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(resp.status(), 200);
                let _ = resp.bytes().await.unwrap();
            });
        };
        send_one("before-ro");
        let _ = rt.block_on(async {
            http.get(format!("http://{gw_addr}/api/status?flush=true"))
                .send()
                .await
                .unwrap()
                .bytes()
                .await
                .unwrap()
        });
        let cfg_dir = home.path().join(".config").join("magpie-rust");
        let jsonl = cfg_dir.join("usage.jsonl");
        let running = cfg_dir.join("magpie-rust.running");
        fs::set_permissions(&jsonl, fs::Permissions::from_mode(0o444)).unwrap();
        send_one("pending-ro");
        fs::remove_file(&running).unwrap();

        let down_missing = run_for(home.path(), &["down"]);
        fs::set_permissions(&jsonl, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(
            !running.exists(),
            "down must not recreate an empty .running file when it was missing"
        );
        assert!(
            !down_missing.status.success(),
            "down must exit non-zero when .running is missing! stdout={} stderr={}",
            String::from_utf8_lossy(&down_missing.stdout),
            String::from_utf8_lossy(&down_missing.stderr)
        );
        let err = String::from_utf8_lossy(&down_missing.stderr);
        assert!(
            err.contains("missing") && err.contains("unknown") && err.contains("pending_events=1"),
            "expected missing/unknown/pending_events=1 diagnostic: {err}"
        );
    }

    // 2. `.running` replaced with a fresh empty file while daemon is running:
    //    `down` must detect the unlocked replacement and exit non-zero as unknown.
    {
        let home = tempfile::tempdir().unwrap();
        let probe = TcpListener::bind("127.0.0.1:0").unwrap();
        let gw_addr = probe.local_addr().unwrap().to_string();
        drop(probe);
        assert!(
            run_for(
                home.path(),
                &[
                    "init",
                    "--upstream",
                    &format!("http://{upstream_addr}"),
                    "--listen",
                    &gw_addr,
                ],
            )
            .status
            .success()
        );
        assert!(run_for(home.path(), &["up"]).status.success());

        let cfg_dir = home.path().join(".config").join("magpie-rust");
        let running = cfg_dir.join("magpie-rust.running");
        let moved = cfg_dir.join("magpie-rust.running.old");
        fs::rename(&running, &moved).unwrap();
        fs::write(&running, b"").unwrap();

        let down_replaced = run_for(home.path(), &["down"]);
        assert!(
            !down_replaced.status.success(),
            "down must exit non-zero when .running was replaced! stdout={} stderr={}",
            String::from_utf8_lossy(&down_replaced.stdout),
            String::from_utf8_lossy(&down_replaced.stderr)
        );
        let err = String::from_utf8_lossy(&down_replaced.stderr);
        assert!(
            err.contains("replaced") && err.contains("unknown"),
            "expected replaced/unknown diagnostic: {err}"
        );
    }

    let _ = stop_up_tx.send(());
    let _ = up_thread.join();
}

#[test]
fn quota_snapshot_preserved_flags_unreadable_missing_corrupt_and_post_restart_log_across_windows() {
    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let run_for = |home: &std::path::Path, extra_env: &[(&str, &str)], args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home)
            .env("USERPROFILE", home)
            .env("MAGPIE_RUST_HOME", home)
            .args(args);
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        cmd.output().expect("run magpie-rust")
    };

    let upstream_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    upstream_listener.set_nonblocking(true).unwrap();
    let upstream_addr = upstream_listener.local_addr().unwrap();
    let (stop_up_tx, stop_up_rx) = tokio::sync::oneshot::channel::<()>();
    let (ready_up_tx, ready_up_rx) = mpsc::channel();
    let up_thread = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(upstream_listener).unwrap();
            let app = axum::Router::new().fallback(|| async {
                (
                    axum::http::StatusCode::OK,
                    [(axum::http::header::CONTENT_TYPE, "application/json")],
                    r#"{"id":"msg_q","type":"message","role":"assistant","model":"claude-q","content":[{"type":"text","text":"ok"}],"stop_reason":"end_turn","usage":{"input_tokens":10,"output_tokens":5}}"#,
                )
            });
            let _ = ready_up_tx.send(());
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = stop_up_rx.await;
                })
                .await;
        });
    });
    ready_up_rx.recv_timeout(Duration::from_secs(5)).unwrap();

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let http = reqwest::Client::builder()
        .no_proxy()
        .pool_max_idle_per_host(0)
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();

    // Scenario A: Snapshot retained; `usage.jsonl` chmod 000 OR moved away ->
    // ALL windows (all, --today, --7d, --30d) must flag unreadable / log_missing, never synced!
    {
        let home = tempfile::tempdir().unwrap();
        let probe = TcpListener::bind("127.0.0.1:0").unwrap();
        let gw_addr = probe.local_addr().unwrap().to_string();
        drop(probe);
        assert!(
            run_for(
                home.path(),
                &[],
                &[
                    "init",
                    "--upstream",
                    &format!("http://{upstream_addr}"),
                    "--listen",
                    &gw_addr,
                ],
            )
            .status
            .success()
        );
        assert!(run_for(home.path(), &[], &["up"]).status.success());
        rt.block_on(async {
            let resp = http
                .post(format!("http://{gw_addr}/v1/messages"))
                .header("anthropic-version", "2023-06-01")
                .header("x-api-key", "local")
                .json(&serde_json::json!({
                    "model": "claude-q",
                    "max_tokens": 8,
                    "messages": [{"role": "user", "content": "snap-a-1"}]
                }))
                .send()
                .await
                .unwrap();
            assert_eq!(resp.status(), 200);
            let _ = resp.bytes().await.unwrap();
            let fl: serde_json::Value = http
                .get(format!("http://{gw_addr}/api/status?flush=true"))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(fl["usage_ledger"]["flush"]["persisted"], true);
        });
        assert!(run_for(home.path(), &[], &["down"]).status.success());

        let cfg_dir = home.path().join(".config").join("magpie-rust");
        let jsonl = cfg_dir.join("usage.jsonl");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let state = cfg_dir.join("usage-state.json");
            let orig_jsonl = fs::read(&jsonl).unwrap();
            let orig_state = fs::read(&state).unwrap();
            fs::set_permissions(&jsonl, fs::Permissions::from_mode(0o000)).unwrap();
            for (flag, expected_req) in [
                (None, 1u64),
                (Some("--today"), 0u64),
                (Some("--7d"), 0u64),
                (Some("--30d"), 0u64),
            ] {
                let mut args = vec!["quota", "--offline", "--json"];
                if let Some(f) = flag {
                    args.push(f);
                }
                let out = run_for(home.path(), &[("MAGPIE_RUST_LISTEN", "127.0.0.1:1")], &args);
                assert!(out.status.success());
                let j: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
                assert_eq!(j["disk_read_status"], "unreadable", "flag={flag:?} {j}");
                assert_eq!(j["ledger_sync"], "unsynchronized", "flag={flag:?} {j}");
                assert_eq!(j["disk_synced"], false, "flag={flag:?} {j}");
                assert_eq!(j["totals"]["requests"], expected_req, "flag={flag:?} {j}");
            }
            let human = run_for(
                home.path(),
                &[("MAGPIE_RUST_LISTEN", "127.0.0.1:1")],
                &["quota", "--offline"],
            );
            assert!(
                String::from_utf8_lossy(&human.stdout).contains("unreadable"),
                "{}",
                String::from_utf8_lossy(&human.stdout)
            );
            fs::set_permissions(&jsonl, fs::Permissions::from_mode(0o600)).unwrap();
            assert_eq!(fs::read(&jsonl).unwrap(), orig_jsonl);
            assert_eq!(fs::read(&state).unwrap(), orig_state);
            let rec: serde_json::Value = serde_json::from_slice(
                &run_for(
                    home.path(),
                    &[("MAGPIE_RUST_LISTEN", "127.0.0.1:1")],
                    &["quota", "--offline", "--json"],
                )
                .stdout,
            )
            .unwrap();
            assert_eq!(rec["disk_synced"], true, "{rec}");
            assert_eq!(rec["totals"]["requests"], 1, "{rec}");
        }

        // Move JSONL away while keeping snapshot: All (1) & Today (0) both report log_missing/false.
        let moved = cfg_dir.join("usage.jsonl.moved");
        fs::rename(&jsonl, &moved).unwrap();
        for (flag, expected_req) in [(None, 1u64), (Some("--today"), 0u64)] {
            let mut args = vec!["quota", "--offline", "--json"];
            if let Some(f) = flag {
                args.push(f);
            }
            let out = run_for(home.path(), &[("MAGPIE_RUST_LISTEN", "127.0.0.1:1")], &args);
            let j: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(j["disk_read_status"], "log_missing", "flag={flag:?} {j}");
            assert_eq!(j["ledger_sync"], "unsynchronized", "flag={flag:?} {j}");
            assert_eq!(j["disk_synced"], false, "flag={flag:?} {j}");
            assert_eq!(j["totals"]["requests"], expected_req, "flag={flag:?} {j}");
        }
        let human_missing = run_for(
            home.path(),
            &[("MAGPIE_RUST_LISTEN", "127.0.0.1:1")],
            &["quota", "--offline"],
        );
        assert!(
            String::from_utf8_lossy(&human_missing.stdout).contains("missing"),
            "{}",
            String::from_utf8_lossy(&human_missing.stdout)
        );
        fs::rename(&moved, &jsonl).unwrap();
    }

    // Scenario B: Partial corruption persists across restart + 3rd request + snapshot refresh,
    // AND same-length corruption preserving original mtime is detected across all windows.
    {
        let home = tempfile::tempdir().unwrap();
        let probe = TcpListener::bind("127.0.0.1:0").unwrap();
        let gw_addr = probe.local_addr().unwrap().to_string();
        drop(probe);
        assert!(
            run_for(
                home.path(),
                &[],
                &[
                    "init",
                    "--upstream",
                    &format!("http://{upstream_addr}"),
                    "--listen",
                    &gw_addr,
                ],
            )
            .status
            .success()
        );
        let send_one = |tag: &str| {
            rt.block_on(async {
                let resp = http
                    .post(format!("http://{gw_addr}/v1/messages"))
                    .header("anthropic-version", "2023-06-01")
                    .header("x-api-key", "local")
                    .json(&serde_json::json!({
                        "model": "claude-q",
                        "max_tokens": 8,
                        "messages": [{"role": "user", "content": tag}]
                    }))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(resp.status(), 200);
                let _ = resp.bytes().await.unwrap();
            });
        };
        assert!(run_for(home.path(), &[], &["up"]).status.success());
        send_one("b-1");
        send_one("b-2");
        assert!(run_for(home.path(), &[], &["down"]).status.success());

        let cfg_dir = home.path().join(".config").join("magpie-rust");
        let jsonl = cfg_dir.join("usage.jsonl");
        let orig_text = fs::read_to_string(&jsonl).unwrap();
        let lines: Vec<&str> = orig_text.lines().collect();
        assert_eq!(lines.len(), 2);

        // B1. Same-length corruption of line 1 preserving original mtime -> BOTH All & Today flag partial_recovery.
        let orig_mtime = fs::metadata(&jsonl).unwrap().modified().unwrap();
        let corrupt_same_len = "x".repeat(lines[0].len());
        let tampered_same_len = format!("{corrupt_same_len}\n{}\n", lines[1]);
        assert_eq!(tampered_same_len.len(), orig_text.len());
        fs::write(&jsonl, &tampered_same_len).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&jsonl)
            .unwrap()
            .set_modified(orig_mtime)
            .unwrap();
        for (flag, expected_req) in [(None, 2u64), (Some("--today"), 1u64)] {
            let mut args = vec!["quota", "--offline", "--json"];
            if let Some(f) = flag {
                args.push(f);
            }
            let out = run_for(home.path(), &[("MAGPIE_RUST_LISTEN", "127.0.0.1:1")], &args);
            let j: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(
                j["disk_read_status"], "partial_recovery",
                "same-len flag={flag:?} {j}"
            );
            assert_eq!(
                j["ledger_sync"], "partial_recovery",
                "same-len flag={flag:?} {j}"
            );
            assert_eq!(j["disk_synced"], false, "same-len flag={flag:?} {j}");
            assert_eq!(j["corrupt_lines"], 1, "same-len flag={flag:?} {j}");
            assert_eq!(
                j["totals"]["requests"], expected_req,
                "same-len flag={flag:?} {j}"
            );
        }

        // B2. Restart, write 3rd record, clean down -> snapshot refreshes to 3, but BOTH All (3)
        //     and Today (2) MUST STILL report partial_recovery (alert is NOT erased by restart/snapshot refresh!).
        assert!(run_for(home.path(), &[], &["up"]).status.success());
        send_one("b-3");
        assert!(run_for(home.path(), &[], &["down"]).status.success());

        for (flag, expected_req) in [(None, 3u64), (Some("--today"), 2u64)] {
            let mut args = vec!["quota", "--offline", "--json"];
            if let Some(f) = flag {
                args.push(f);
            }
            let out = run_for(home.path(), &[("MAGPIE_RUST_LISTEN", "127.0.0.1:1")], &args);
            let j: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            assert_eq!(
                j["disk_read_status"], "partial_recovery",
                "post-restart flag={flag:?} {j}"
            );
            assert_eq!(
                j["ledger_sync"], "partial_recovery",
                "post-restart flag={flag:?} {j}"
            );
            assert_eq!(j["disk_synced"], false, "post-restart flag={flag:?} {j}");
            assert_eq!(j["corrupt_lines"], 1, "post-restart flag={flag:?} {j}");
            assert_eq!(
                j["totals"]["requests"], expected_req,
                "post-restart flag={flag:?} {j}"
            );
        }
        // Log still contains the original corrupted line untouched (never overwritten).
        assert!(
            fs::read_to_string(&jsonl)
                .unwrap()
                .starts_with(&corrupt_same_len),
            "usage.jsonl must not be overwritten"
        );
    }

    let _ = stop_up_tx.send(());
    let _ = up_thread.join();
}

#[test]
fn opencode_jsonc_and_complex_multi_client_profiles_restore_byte_for_byte() {
    let home = tempfile::tempdir().unwrap();
    let opencode_path = home.path().join(".config/opencode/opencode.json");
    let codex_path = home.path().join(".codex/config.toml");
    let gemini_path = home.path().join(".gemini/settings.json");
    let gemini_env_path = home.path().join(".gemini/.env");
    let claude_path = home.path().join(".claude/settings.json");

    fs::create_dir_all(opencode_path.parent().unwrap()).unwrap();
    fs::create_dir_all(codex_path.parent().unwrap()).unwrap();
    fs::create_dir_all(gemini_path.parent().unwrap()).unwrap();
    fs::create_dir_all(claude_path.parent().unwrap()).unwrap();

    let opencode_orig = concat!(
        "// OpenCode JSONC user config\n",
        "{\n",
        "  /* 3 existing providers + custom env */\n",
        "  \"$schema\": \"https://opencode.ai/config.json\",\n",
        "  \"env\": { \"MY_OPENCODE_VAR\": \"alpha-1\", \"DEBUG_FLAG\": \"true\" },\n",
        "  \"model\": \"acme/acme-fast\",\n",
        "  \"provider\": {\n",
        "    \"acme\": { \"name\": \"Acme\", \"options\": { \"baseURL\": \"https://acme.example/v1\" }, \"models\": { \"acme-fast\": {} } },\n",
        "    \"beta\": { \"name\": \"Beta\", \"options\": { \"baseURL\": \"https://beta.example/v1\" }, \"models\": { \"beta-pro\": {} } },\n",
        "    \"gamma\": { \"name\": \"Gamma\", \"options\": { \"baseURL\": \"https://gamma.example/v1\" }, \"models\": { \"gamma-x\": {} } },\n",
        "  },\n",
        "}\n"
    )
    .as_bytes()
    .to_vec();
    let codex_orig = concat!(
        "# Codex multi-profile CRLF config\r\n",
        "model = \"gpt-5\"\r\n",
        "approval_policy = \"on-request\"\r\n",
        "\r\n",
        "[profiles.fast]\r\n",
        "model = \"gpt-5-mini\"\r\n",
        "\r\n",
        "[profiles.deep]\r\n",
        "model = \"gpt-5-pro\"\r\n"
    )
    .as_bytes()
    .to_vec();
    let gemini_orig = br#"{
  "theme": "Default",
  "mcpServers": {
    "filesystem": { "command": "npx", "args": ["-y", "@modelcontextprotocol/server-filesystem", "/tmp"] }
  }
}
"#
    .to_vec();
    let gemini_env_orig = b"# existing gemini env\nUSER_GEMINI_FLAG=keep\n".to_vec();
    let claude_orig = br#"{
  "env": { "MY_CLAUDE_CUSTOM": "stay-intact" },
  "permissions": { "allow": ["Read"] }
}
"#
    .to_vec();

    fs::write(&opencode_path, &opencode_orig).unwrap();
    fs::write(&codex_path, &codex_orig).unwrap();
    fs::write(&gemini_path, &gemini_orig).unwrap();
    fs::write(&gemini_env_path, &gemini_env_orig).unwrap();
    fs::write(&claude_path, &claude_orig).unwrap();

    let run_isolated = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
            .env("HOME", home.path())
            .env("XDG_CONFIG_HOME", home.path().join(".config"))
            .env("MAGPIE_RUST_LISTEN", "127.0.0.1:18399")
            .env("DUMMY_JSONC_KEY", "sk-test-jsonc")
            .env_remove("OPENCODE_CONFIG")
            .env_remove("CODEX_HOME")
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("GEMINI_CONFIG_DIR")
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?} failed:\nstdout={}\nstderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    };

    run_isolated(&[
        "provider",
        "add",
        "prov-a",
        "--protocol",
        "anthropic",
        "--base-url",
        "http://127.0.0.1:18991",
        "--api-key-env",
        "DUMMY_JSONC_KEY",
    ]);
    run_isolated(&[
        "provider",
        "add",
        "prov-b",
        "--protocol",
        "openai",
        "--base-url",
        "http://127.0.0.1:18992",
        "--api-key-env",
        "DUMMY_JSONC_KEY",
    ]);

    for client in ["opencode", "codex", "gemini", "claude"] {
        run_isolated(&[client, "prov-a/model-a"]);
    }

    // Verify OpenCode JSONC kept comments, all 3 providers, and custom env while wired.
    let oc_wired = fs::read_to_string(&opencode_path).unwrap();
    for needle in [
        "// OpenCode JSONC user config",
        "/* 3 existing providers + custom env */",
        "\"MY_OPENCODE_VAR\": \"alpha-1\"",
        "\"acme\"",
        "\"beta\"",
        "\"gamma\"",
        "\"magpie-rust/prov-a/model-a\"",
    ] {
        assert!(
            oc_wired.contains(needle),
            "opencode.json missing {needle} after bind:\n{oc_wired}"
        );
    }

    run_isolated(&["profile", "save", "prof-a"]);
    for client in ["opencode", "codex", "gemini", "claude"] {
        run_isolated(&[client, "prov-b/model-b"]);
    }
    run_isolated(&["profile", "save", "prof-b"]);

    // Switch profiles back and forth 3 times.
    for _ in 0..3 {
        run_isolated(&["profile", "use", "prof-a"]);
        run_isolated(&["profile", "use", "prof-b"]);
    }

    let oc_after_switches = fs::read_to_string(&opencode_path).unwrap();
    assert!(oc_after_switches.contains("// OpenCode JSONC user config"));
    assert!(oc_after_switches.contains("\"magpie-rust/prov-b/model-b\""));
    assert!(oc_after_switches.contains("\"acme\""));
    assert!(oc_after_switches.contains("\"beta\""));
    assert!(oc_after_switches.contains("\"gamma\""));

    // Disconnect all and verify exact byte-for-byte restoration across every file.
    run_isolated(&["disconnect", "all"]);
    assert_eq!(fs::read(&opencode_path).unwrap(), opencode_orig);
    assert_eq!(fs::read(&codex_path).unwrap(), codex_orig);
    assert_eq!(fs::read(&gemini_path).unwrap(), gemini_orig);
    assert_eq!(fs::read(&gemini_env_path).unwrap(), gemini_env_orig);
    assert_eq!(fs::read(&claude_path).unwrap(), claude_orig);
}

#[test]
fn opencode_config_resolution_covers_jsonc_only_json_only_both_and_neither() {
    let run_isolated = |home: &std::path::Path, args: &[&str]| -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
            .env("HOME", home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("MAGPIE_RUST_LISTEN", "127.0.0.1:18398")
            .env("DUMMY_OC_KEY", "sk-test-oc")
            .env_remove("OPENCODE_CONFIG")
            .env_remove("OPENCODE_CONFIG_DIR")
            .env_remove("CODEX_HOME")
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("GEMINI_CONFIG_DIR")
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?} failed:\nstdout={}\nstderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    };

    let oc_upstream = TcpListener::bind("127.0.0.1:0").unwrap();
    let oc_upstream_url = format!("http://{}", oc_upstream.local_addr().unwrap());
    let seed_provider = |home: &std::path::Path| {
        run_isolated(
            home,
            &[
                "provider",
                "add",
                "prov-oc",
                "--protocol",
                "anthropic",
                "--base-url",
                &oc_upstream_url,
                "--api-key-env",
                "DUMMY_OC_KEY",
            ],
        );
    };

    // Case 1: Only opencode.jsonc exists -> edits .jsonc, never creates .json,
    // doctor/status show .jsonc path, disconnect restores .jsonc byte-for-byte.
    {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".config").join("opencode");
        let jsonc_path = dir.join("opencode.jsonc");
        let json_path = dir.join("opencode.json");
        fs::create_dir_all(&dir).unwrap();
        let orig_jsonc = concat!(
            "// jsonc-only user config\n",
            "{\n",
            "  \"env\": { \"KEEP_JSONC\": \"1\" },\n",
            "  \"provider\": { \"acme\": { \"name\": \"Acme\" } },\n",
            "}\n"
        )
        .as_bytes()
        .to_vec();
        fs::write(&jsonc_path, &orig_jsonc).unwrap();

        seed_provider(home.path());
        let bind_out = run_isolated(home.path(), &["opencode", "prov-oc/model-1"]);
        assert!(
            !bind_out.contains("Note: both"),
            "unexpected dual-file notice when only .jsonc exists:\n{bind_out}"
        );
        assert!(
            !json_path.exists(),
            "binding jsonc-only must not create opencode.json"
        );
        let wired = fs::read_to_string(&jsonc_path).unwrap();
        assert!(wired.contains("// jsonc-only user config"), "{wired}");
        assert!(wired.contains("\"magpie-rust/prov-oc/model-1\""), "{wired}");

        let jsonc_str = jsonc_path.display().to_string();
        let doc_human = run_isolated(home.path(), &["doctor", "--offline"]);
        assert!(
            doc_human.contains(&format!("✓ opencode  connected ({jsonc_str})")),
            "{doc_human}"
        );
        let doc_json: serde_json::Value = serde_json::from_str(&run_isolated(
            home.path(),
            &["doctor", "--offline", "--json"],
        ))
        .unwrap();
        assert_eq!(doc_json["clients"]["opencode"], true);
        assert_eq!(doc_json["client_paths"]["opencode"], jsonc_str);

        let st_human = run_isolated(home.path(), &["status", "--offline"]);
        assert!(
            st_human.contains(&format!("✓ opencode  connected ({jsonc_str})")),
            "{st_human}"
        );
        let st_json: serde_json::Value = serde_json::from_str(&run_isolated(
            home.path(),
            &["status", "--offline", "--json"],
        ))
        .unwrap();
        assert_eq!(st_json["clients"]["opencode"], true);
        assert_eq!(st_json["client_paths"]["opencode"], jsonc_str);

        run_isolated(home.path(), &["disconnect", "all"]);
        assert_eq!(fs::read(&jsonc_path).unwrap(), orig_jsonc);
        assert!(!json_path.exists());
        assert!(!dir.join("opencode.jsonc.magpie-rust.bak").exists());
        assert!(!dir.join("opencode.jsonc.magpie-rust.json").exists());
    }

    // Case 2: Only opencode.json exists -> edits .json, never creates .jsonc,
    // doctor/status show .json path, disconnect restores .json byte-for-byte.
    {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".config").join("opencode");
        let jsonc_path = dir.join("opencode.jsonc");
        let json_path = dir.join("opencode.json");
        fs::create_dir_all(&dir).unwrap();
        let orig_json = b"{\n  \"model\": \"acme/m1\"\n}\n".to_vec();
        fs::write(&json_path, &orig_json).unwrap();

        seed_provider(home.path());
        let bind_out = run_isolated(home.path(), &["opencode", "prov-oc/model-2"]);
        assert!(!bind_out.contains("Note: both"), "{bind_out}");
        assert!(!jsonc_path.exists());

        let json_str = json_path.display().to_string();
        let doc_json: serde_json::Value = serde_json::from_str(&run_isolated(
            home.path(),
            &["doctor", "--offline", "--json"],
        ))
        .unwrap();
        assert_eq!(doc_json["clients"]["opencode"], true);
        assert_eq!(doc_json["client_paths"]["opencode"], json_str);
        let st_human = run_isolated(home.path(), &["status", "--offline"]);
        assert!(
            st_human.contains(&format!("✓ opencode  connected ({json_str})")),
            "{st_human}"
        );

        run_isolated(home.path(), &["disconnect", "all"]);
        assert_eq!(fs::read(&json_path).unwrap(), orig_json);
        assert!(!jsonc_path.exists());
    }

    // Case 3: Both opencode.jsonc and opencode.json exist -> follows MCP priority (.jsonc),
    // prints clear one-line notice, leaves .json untouched, doctor/status report .jsonc,
    // and disconnect restores .jsonc byte-for-byte while keeping .json untouched.
    {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".config").join("opencode");
        let jsonc_path = dir.join("opencode.jsonc");
        let json_path = dir.join("opencode.json");
        fs::create_dir_all(&dir).unwrap();
        let orig_jsonc = b"// priority jsonc\n{\n  \"model\": \"acme/jsonc\"\n}\n".to_vec();
        let orig_json = b"{\n  \"model\": \"acme/json\"\n}\n".to_vec();
        fs::write(&jsonc_path, &orig_jsonc).unwrap();
        fs::write(&json_path, &orig_json).unwrap();

        seed_provider(home.path());
        let bind_out = run_isolated(home.path(), &["opencode", "prov-oc/model-3"]);
        let jsonc_str = jsonc_path.display().to_string();
        assert!(
            bind_out.contains("Note: both")
                && bind_out.contains(&jsonc_str)
                && bind_out.contains("OPENCODE_CONFIG"),
            "expected clear dual-config notice on bind:\n{bind_out}"
        );
        // .jsonc updated, .json completely untouched
        assert!(
            fs::read_to_string(&jsonc_path)
                .unwrap()
                .contains("\"magpie-rust/prov-oc/model-3\"")
        );
        assert_eq!(fs::read(&json_path).unwrap(), orig_json);

        let doc_human = run_isolated(home.path(), &["doctor", "--offline"]);
        assert!(
            doc_human.contains(&format!("✓ opencode  connected ({jsonc_str})")),
            "{doc_human}"
        );
        assert!(doc_human.contains("Note: both"), "{doc_human}");
        let st_human = run_isolated(home.path(), &["status", "--offline"]);
        assert!(
            st_human.contains(&format!("✓ opencode  connected ({jsonc_str})")),
            "{st_human}"
        );
        assert!(st_human.contains("Note: both"), "{st_human}");
        let st_json: serde_json::Value = serde_json::from_str(&run_isolated(
            home.path(),
            &["status", "--offline", "--json"],
        ))
        .unwrap();
        assert_eq!(st_json["client_paths"]["opencode"], jsonc_str);

        run_isolated(home.path(), &["disconnect", "all"]);
        assert_eq!(fs::read(&jsonc_path).unwrap(), orig_jsonc);
        assert_eq!(fs::read(&json_path).unwrap(), orig_json);
        assert!(!dir.join("opencode.jsonc.magpie-rust.bak").exists());
        assert!(!dir.join("opencode.json.magpie-rust.bak").exists());
    }

    // Case 4: Neither exists -> keeps current behavior (creates opencode.json) and removes on disconnect.
    {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".config").join("opencode");
        let jsonc_path = dir.join("opencode.jsonc");
        let json_path = dir.join("opencode.json");

        seed_provider(home.path());
        run_isolated(home.path(), &["opencode", "prov-oc/model-4"]);
        assert!(json_path.exists());
        assert!(!jsonc_path.exists());

        let json_str = json_path.display().to_string();
        let doc_json: serde_json::Value = serde_json::from_str(&run_isolated(
            home.path(),
            &["doctor", "--offline", "--json"],
        ))
        .unwrap();
        assert_eq!(doc_json["client_paths"]["opencode"], json_str);

        run_isolated(home.path(), &["disconnect", "all"]);
        assert!(!json_path.exists());
        assert!(!jsonc_path.exists());
    }
}

#[test]
fn kill9_cleans_stale_live_gateways_and_leases_while_preserving_live_and_concurrent_up() {
    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let run_for = |home: &std::path::Path, args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home)
            .env("USERPROFILE", home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("XDG_DATA_HOME", home.join(".local/share"))
            .env("MAGPIE_RUST_HOME", home)
            .env("MOCK_KEY", "sk-test")
            .args(args)
            .output()
            .expect("run magpie-rust")
    };
    let force_kill = |pid: u64, listen: &str| {
        #[cfg(unix)]
        let status = Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status()
            .unwrap();
        #[cfg(windows)]
        let status = Command::new("taskkill")
            .args(["/F", "/PID", &pid.to_string()])
            .status()
            .unwrap();
        assert!(status.success(), "failed to force-kill PID {pid}");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if TcpListener::bind(listen).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let list_names = |dir: &std::path::Path| -> Vec<String> {
        let Ok(entries) = fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        names.sort();
        names
    };

    // 1. Exact kill -9 repro: up -> kill -9 -> up -> down leaves live-gateways/ empty,
    //    and after the second up only the live gateway's entry remains.
    {
        let home = tempfile::tempdir().unwrap();
        let probe = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = probe.local_addr().unwrap();
        let listen = addr.to_string();
        drop(probe);

        let add = run_for(
            home.path(),
            &[
                "provider",
                "add",
                "p1",
                "--protocol",
                "anthropic",
                "--base-url",
                "http://127.0.0.1:18421",
                "--api-key-env",
                "MOCK_KEY",
                "--models",
                "m1",
            ],
        );
        assert!(
            add.status.success(),
            "{}",
            String::from_utf8_lossy(&add.stderr)
        );

        let up1 = run_for(home.path(), &["up", "--listen", &listen]);
        assert!(
            up1.status.success(),
            "{}",
            String::from_utf8_lossy(&up1.stderr)
        );
        let cfg_dir = home.path().join(".config/magpie-rust");
        let live_dir = cfg_dir.join("live-gateways");
        let pid1: u64 = fs::read_to_string(cfg_dir.join("magpie-rust.pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(
            live_dir
                .join(format!("{pid1}-{}.json", addr.port()))
                .exists()
        );
        assert!(
            live_dir
                .join(format!("{pid1}-{}.lock", addr.port()))
                .exists()
        );

        force_kill(pid1, &listen);
        assert!(
            live_dir
                .join(format!("{pid1}-{}.json", addr.port()))
                .exists(),
            "orphan json should exist right after kill -9 before cleanup"
        );

        let up2 = run_for(home.path(), &["up", "--listen", &listen]);
        assert!(
            up2.status.success(),
            "{}",
            String::from_utf8_lossy(&up2.stderr)
        );
        let pid2: u64 = fs::read_to_string(cfg_dir.join("magpie-rust.pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert_ne!(pid1, pid2);
        assert_eq!(
            list_names(&live_dir),
            vec![
                format!("{pid2}-{}.json", addr.port()),
                format!("{pid2}-{}.lock", addr.port()),
            ],
            "only the live gateway entry should remain after recovery up"
        );

        let down = run_for(home.path(), &["down"]);
        assert!(
            down.status.success(),
            "{}",
            String::from_utf8_lossy(&down.stderr)
        );
        assert!(
            list_names(&live_dir).is_empty(),
            "live-gateways/ must be empty after down, found: {:?}",
            list_names(&live_dir)
        );
    }

    // 2. After kill -9: `status --offline`, `doctor --offline`, and direct `down` each clean
    //    stale live-gateways/ entries and stale lease files while leaving unrelated files alone.
    for cmd_args in [
        vec!["status", "--offline"],
        vec!["doctor", "--offline"],
        vec!["down"],
    ] {
        let home = tempfile::tempdir().unwrap();
        let probe = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = probe.local_addr().unwrap();
        let listen = addr.to_string();
        drop(probe);

        let upstream_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let upstream_url = format!("http://{}", upstream_listener.local_addr().unwrap());
        assert!(
            run_for(
                home.path(),
                &["init", "--upstream", &upstream_url, "--listen", &listen,],
            )
            .status
            .success()
        );
        let up = run_for(home.path(), &["up", "--listen", &listen]);
        assert!(
            up.status.success(),
            "{}",
            String::from_utf8_lossy(&up.stderr)
        );
        let cfg_dir = home.path().join(".config/magpie-rust");
        let live_dir = cfg_dir.join("live-gateways");
        let pid: u64 = fs::read_to_string(cfg_dir.join("magpie-rust.pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let keep_file = live_dir.join("keep.txt");
        fs::write(&keep_file, "do-not-delete").unwrap();

        force_kill(pid, &listen);

        let out = run_for(home.path(), &cmd_args);
        assert!(
            out.status.success(),
            "cmd {:?} failed: stdout={} stderr={}",
            cmd_args,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            list_names(&live_dir),
            vec!["keep.txt".to_owned()],
            "cmd {cmd_args:?} must remove stale live-gateway files and keep unrelated files"
        );
        assert!(!cfg_dir.join("magpie-rust.pid").exists());
        assert!(!cfg_dir.join("magpie-rust.listen").exists());
        assert!(!cfg_dir.join("magpie-rust.version").exists());
        if cmd_args[0] == "status" || cmd_args[0] == "doctor" {
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                stdout.contains("Cleaned 1 stale live-gateway entry"),
                "expected cleanup notice in `{}` output:\n{stdout}",
                cmd_args[0]
            );
        }
    }

    // 3. Live gateway entry is never removed by concurrent `up`, `status`, and `doctor`
    //    even while stale entries are present and cleaned simultaneously.
    {
        let home = tempfile::tempdir().unwrap();
        let probe = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = probe.local_addr().unwrap();
        let listen = addr.to_string();
        drop(probe);

        let upstream_listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let upstream_url = format!("http://{}", upstream_listener.local_addr().unwrap());
        assert!(
            run_for(
                home.path(),
                &["init", "--upstream", &upstream_url, "--listen", &listen,],
            )
            .status
            .success()
        );
        let cfg_dir = home.path().join(".config/magpie-rust");
        let live_dir = cfg_dir.join("live-gateways");
        fs::create_dir_all(&live_dir).unwrap();
        fs::write(
            live_dir.join("999999990-18999.json"),
            r#"{"pid":999999990,"address":"127.0.0.1:18999","token":"mgp_stale_concurrent"}"#,
        )
        .unwrap();
        fs::write(live_dir.join("999999990-18999.lock"), b"").unwrap();

        // Race 3 concurrent cold `up` calls + `status` + `doctor`.
        let mut handles = Vec::new();
        for kind in ["up", "up", "up", "status", "doctor"] {
            let home_dir = home.path().to_path_buf();
            let listen_arg = listen.clone();
            handles.push(std::thread::spawn(move || {
                let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
                for (k, _) in std::env::vars() {
                    if k.starts_with("MAGPIE_RUST_") || k == "XDG_CONFIG_HOME" || k == "APPDATA" {
                        cmd.env_remove(k);
                    }
                }
                cmd.env("HOME", &home_dir)
                    .env("USERPROFILE", &home_dir)
                    .env("XDG_CONFIG_HOME", home_dir.join(".config"))
                    .env("XDG_DATA_HOME", home_dir.join(".local/share"))
                    .env("MAGPIE_RUST_HOME", &home_dir);
                match kind {
                    "up" => {
                        cmd.args(["up", "--listen", &listen_arg]);
                    }
                    "status" => {
                        cmd.args(["status", "--offline"]);
                    }
                    _ => {
                        cmd.args(["doctor", "--offline"]);
                    }
                }
                // Only the exit status matters. On macOS a concurrently
                // spawned daemon can inherit a sibling's capture pipe and
                // hold it open until the very shutdown this test awaits.
                let status = cmd
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .expect("run concurrent magpie-rust");
                (kind, status)
            }));
        }
        let mut up_succeeded = 0usize;
        for h in handles {
            let (kind, status) = h.join().unwrap();
            if kind == "up" && status.success() {
                up_succeeded += 1;
            }
        }
        // Ensure the gateway is up (in case `status` momentarily held `magpie-rust.lock`).
        if up_succeeded == 0 {
            let up = run_for(home.path(), &["up", "--listen", &listen]);
            assert!(
                up.status.success(),
                "{}",
                String::from_utf8_lossy(&up.stderr)
            );
        }

        let live_pid: u64 = fs::read_to_string(cfg_dir.join("magpie-rust.pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert_eq!(
            list_names(&live_dir),
            vec![
                format!("{live_pid}-{}.json", addr.port()),
                format!("{live_pid}-{}.lock", addr.port()),
            ],
            "stale entry must be cleaned and live gateway entry must survive concurrent up/status/doctor"
        );

        let st_json: serde_json::Value = serde_json::from_slice(
            &run_for(home.path(), &["status", "--offline", "--json"]).stdout,
        )
        .unwrap();
        assert_eq!(st_json["running"], true);
        assert_eq!(st_json["pid"], live_pid);

        let down = run_for(home.path(), &["down"]);
        assert!(
            down.status.success(),
            "{}",
            String::from_utf8_lossy(&down.stderr)
        );
        assert!(list_names(&live_dir).is_empty());
    }
}

#[test]
fn connect_uses_active_custom_listen_port_and_doctor_suggests_custom_up_when_stopped() {
    struct DownGuard(std::path::PathBuf, std::path::PathBuf);
    impl Drop for DownGuard {
        fn drop(&mut self) {
            let _ = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
                .env("HOME", &self.0)
                .env("USERPROFILE", &self.0)
                .env("XDG_CONFIG_HOME", &self.1)
                .arg("down")
                .output();
        }
    }

    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    let cfg_dir = home.path().join("xdg-config");
    let data_dir = home.path().join("xdg-data");

    let alloc_port = || {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().to_string()
    };
    let custom_addr = alloc_port();
    let env_override_addr = alloc_port();
    let flag_override_addr = alloc_port();

    let run_cmd = |extra_env: &[(&str, &str)], args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_")
                || k == "XDG_CONFIG_HOME"
                || k == "XDG_DATA_HOME"
                || k == "APPDATA"
                || k == "CLAUDE_CONFIG_DIR"
                || k == "CODEX_HOME"
                || k == "OPENCODE_CONFIG"
                || k == "OPENCODE_CONFIG_DIR"
                || k == "GEMINI_CONFIG_DIR"
            {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("XDG_CONFIG_HOME", &cfg_dir)
            .env("XDG_DATA_HOME", &data_dir)
            .env("MOCK_KEY", "sk-test-connect-custom-listen");
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        cmd.args(args).output().unwrap()
    };

    let mock_upstream = TcpListener::bind("127.0.0.1:0").unwrap();
    let mock_upstream_url = format!("http://{}", mock_upstream.local_addr().unwrap());
    let add_out = run_cmd(
        &[],
        &[
            "provider",
            "add",
            "pa",
            "--protocol",
            "anthropic",
            "--base-url",
            &mock_upstream_url,
            "--api-key-env",
            "MOCK_KEY",
        ],
    );
    assert!(
        add_out.status.success(),
        "provider add failed: {}",
        String::from_utf8_lossy(&add_out.stderr)
    );

    // Also seed a default MAGPIE_RUST_LISTEN=127.0.0.1:8787 in magpie-rust.env to ensure
    // the active gateway's runtime port still beats the config file default.
    let magpie_dir = cfg_dir.join("magpie-rust");
    fs::create_dir_all(&magpie_dir).unwrap();
    fs::write(
        magpie_dir.join("magpie-rust.env"),
        "MAGPIE_RUST_LISTEN=127.0.0.1:8787\n",
    )
    .unwrap();

    let up_out = run_cmd(&[], &["up", "--listen", &custom_addr]);
    let _guard = DownGuard(home.path().to_path_buf(), cfg_dir.clone());
    assert!(
        up_out.status.success(),
        "up --listen failed: stdout={} stderr={}",
        String::from_utf8_lossy(&up_out.stdout),
        String::from_utf8_lossy(&up_out.stderr)
    );

    // 1. `connect claude` without MAGPIE_RUST_LISTEN or --listen must use the active custom port.
    let connect_claude = run_cmd(&[], &["connect", "claude"]);
    assert!(
        connect_claude.status.success(),
        "connect claude failed: {}",
        String::from_utf8_lossy(&connect_claude.stderr)
    );
    let connect_claude_out = String::from_utf8_lossy(&connect_claude.stdout);
    assert!(
        connect_claude_out.contains(&format!("Magpie-Rust Connect ({custom_addr})")),
        "expected Connect header with {custom_addr}, got:\n{connect_claude_out}"
    );
    assert!(
        !connect_claude_out.contains("127.0.0.1:8787"),
        "{connect_claude_out}"
    );
    let claude_cfg: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(home.path().join(".claude/settings.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        claude_cfg["env"]["ANTHROPIC_BASE_URL"],
        format!("http://{custom_addr}"),
        "{claude_cfg}"
    );
    let doc_claude: serde_json::Value =
        serde_json::from_slice(&run_cmd(&[], &["doctor", "--offline", "--json"]).stdout).unwrap();
    assert_eq!(doc_claude["listen"], custom_addr, "{doc_claude}");
    assert_eq!(doc_claude["clients"]["claude"], true, "{doc_claude}");
    assert!(
        doc_claude.get("client_port_mismatches").is_none(),
        "doctor must not report port mismatch after connect: {doc_claude}"
    );
    assert!(run_cmd(&[], &["disconnect", "claude"]).status.success());

    // 2. `connect all` must wire claude, codex, opencode, and gemini to the active custom port.
    let connect_all = run_cmd(&[], &["connect", "all"]);
    assert!(
        connect_all.status.success(),
        "connect all failed: {}",
        String::from_utf8_lossy(&connect_all.stderr)
    );
    let connect_all_out = String::from_utf8_lossy(&connect_all.stdout);
    assert!(
        connect_all_out.contains(&format!("Magpie-Rust Connect ({custom_addr})")),
        "{connect_all_out}"
    );
    let claude_raw = fs::read_to_string(home.path().join(".claude/settings.json")).unwrap();
    let codex_raw = fs::read_to_string(home.path().join(".codex/config.toml")).unwrap();
    let opencode_raw = fs::read_to_string(cfg_dir.join("opencode/opencode.json")).unwrap();
    let gemini_env_raw = fs::read_to_string(home.path().join(".gemini/.env")).unwrap();
    for (name, content) in [
        ("claude", &claude_raw),
        ("codex", &codex_raw),
        ("opencode", &opencode_raw),
        ("gemini-env", &gemini_env_raw),
    ] {
        assert!(
            content.contains(&format!("http://{custom_addr}")),
            "{name} should point to http://{custom_addr}, got:\n{content}"
        );
        assert!(
            !content.contains("127.0.0.1:8787"),
            "{name} should not point to 8787, got:\n{content}"
        );
    }
    let doc_all: serde_json::Value =
        serde_json::from_slice(&run_cmd(&[], &["doctor", "--offline", "--json"]).stdout).unwrap();
    for name in ["claude", "codex", "opencode", "gemini"] {
        assert_eq!(doc_all["clients"][name], true, "{name}: {doc_all}");
    }
    assert!(doc_all.get("client_port_mismatches").is_none(), "{doc_all}");
    assert!(run_cmd(&[], &["disconnect", "all"]).status.success());

    // 3. Explicit MAGPIE_RUST_LISTEN env var takes precedence over the active gateway port.
    let connect_env = run_cmd(
        &[("MAGPIE_RUST_LISTEN", &env_override_addr)],
        &["connect", "codex", "--json"],
    );
    assert!(
        connect_env.status.success(),
        "connect codex with MAGPIE_RUST_LISTEN failed: {}",
        String::from_utf8_lossy(&connect_env.stderr)
    );
    let connect_env_json: serde_json::Value = serde_json::from_slice(&connect_env.stdout).unwrap();
    assert_eq!(
        connect_env_json["listen"], env_override_addr,
        "{connect_env_json}"
    );
    let codex_override_raw = fs::read_to_string(home.path().join(".codex/config.toml")).unwrap();
    assert!(
        codex_override_raw.contains(&format!("http://{env_override_addr}/v1")),
        "{codex_override_raw}"
    );
    assert!(run_cmd(&[], &["disconnect", "codex"]).status.success());

    // 4. Explicit --listen flag takes precedence over BOTH MAGPIE_RUST_LISTEN and active gateway.
    let connect_flag = run_cmd(
        &[("MAGPIE_RUST_LISTEN", &env_override_addr)],
        &["connect", "gemini", "--listen", &flag_override_addr],
    );
    assert!(
        connect_flag.status.success(),
        "connect gemini --listen failed: {}",
        String::from_utf8_lossy(&connect_flag.stderr)
    );
    let connect_flag_out = String::from_utf8_lossy(&connect_flag.stdout);
    assert!(
        connect_flag_out.contains(&format!("Magpie-Rust Connect ({flag_override_addr})")),
        "{connect_flag_out}"
    );
    let gemini_flag_raw = fs::read_to_string(home.path().join(".gemini/.env")).unwrap();
    assert!(
        gemini_flag_raw.contains(&format!(
            "GOOGLE_GEMINI_BASE_URL=http://{flag_override_addr}"
        )),
        "{gemini_flag_raw}"
    );
    assert!(run_cmd(&[], &["disconnect", "gemini"]).status.success());

    // 5. Connect claude + opencode to the active custom port, then abruptly kill (Unix) or stop
    //    the gateway. Remove magpie-rust.env so default is 8787. `doctor` must suggest
    //    `magpie-rust up --listen <custom_addr>` and must NOT suggest reverting clients to 8787.
    let _ = fs::remove_file(magpie_dir.join("magpie-rust.env"));
    assert!(run_cmd(&[], &["connect", "claude"]).status.success());
    assert!(run_cmd(&[], &["connect", "opencode"]).status.success());

    #[cfg(unix)]
    {
        let pid: i32 = fs::read_to_string(magpie_dir.join("magpie-rust.pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let rc = unsafe { libc::kill(pid, libc::SIGKILL) };
        assert_eq!(rc, 0, "SIGKILL failed");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while std::time::Instant::now() < deadline {
            if TcpListener::bind(&custom_addr).is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
    }
    #[cfg(not(unix))]
    {
        assert!(run_cmd(&[], &["down"]).status.success());
    }

    let doc_after_kill_json: serde_json::Value =
        serde_json::from_slice(&run_cmd(&[], &["doctor", "--offline", "--json"]).stdout).unwrap();
    assert_eq!(
        doc_after_kill_json["gateway_running"], false,
        "{doc_after_kill_json}"
    );
    let fixes: Vec<&str> = doc_after_kill_json["fixes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    assert!(
        fixes.contains(&format!("magpie-rust up --listen {custom_addr}").as_str()),
        "doctor should suggest starting gateway on the shared custom port {custom_addr}: {fixes:?}"
    );
    assert!(
        !fixes.contains(&"magpie-rust up"),
        "doctor must not suggest bare `magpie-rust up` (8787): {fixes:?}"
    );
    assert!(
        fixes
            .iter()
            .all(|f| !f.contains("127.0.0.1:8787") && !f.contains("re-bind")),
        "doctor must not suggest re-binding clients back to 8787: {fixes:?}"
    );

    let doc_after_kill_human =
        String::from_utf8(run_cmd(&[], &["doctor", "--offline"]).stdout).unwrap();
    assert!(
        doc_after_kill_human.contains(&format!("magpie-rust up --listen {custom_addr}")),
        "{doc_after_kill_human}"
    );
    assert!(
        !doc_after_kill_human.contains("MAGPIE_RUST_LISTEN=127.0.0.1:8787"),
        "{doc_after_kill_human}"
    );
}

#[cfg(unix)]
#[test]
fn readonly_config_dir_doctor_warns_without_up_and_up_error_includes_path() {
    use std::os::unix::fs::PermissionsExt;

    fn chmod_recursive(root: &std::path::Path, dir_mode: u32, file_mode: u32) {
        if !root.exists() {
            return;
        }
        // When making writable, chmod directories top-down first so we can traverse them;
        // when making read-only, chmod children first so we can still enter directories.
        let making_writable = (dir_mode & 0o200) != 0;
        if making_writable && root.is_dir() {
            let _ = fs::set_permissions(root, fs::Permissions::from_mode(dir_mode));
        }
        if let Ok(entries) = fs::read_dir(root) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    chmod_recursive(&p, dir_mode, file_mode);
                } else {
                    let _ = fs::set_permissions(&p, fs::Permissions::from_mode(file_mode));
                }
            }
        }
        if !making_writable && root.is_dir() {
            let _ = fs::set_permissions(root, fs::Permissions::from_mode(dir_mode));
        }
    }

    struct CleanupGuard {
        home: std::path::PathBuf,
        cfg_dir: std::path::PathBuf,
        pid: Option<i32>,
    }
    impl Drop for CleanupGuard {
        fn drop(&mut self) {
            chmod_recursive(&self.cfg_dir.join("magpie-rust"), 0o755, 0o644);
            if let Some(pid) = self.pid {
                unsafe {
                    let _ = libc::kill(pid, libc::SIGKILL);
                }
            }
            let _ = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
                .env("HOME", &self.home)
                .env("USERPROFILE", &self.home)
                .env("XDG_CONFIG_HOME", &self.cfg_dir)
                .arg("down")
                .output();
        }
    }

    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    let cfg_dir = home.path().join("xdg-config");
    let data_dir = home.path().join("xdg-data");
    let magpie_dir = cfg_dir.join("magpie-rust");

    // Start a tiny mock upstream so we can verify forwarding continues while config dir is 0555.
    let upstream_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let upstream_addr = upstream_listener.local_addr().unwrap();
    upstream_listener.set_nonblocking(true).unwrap();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let upstream_thread = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(upstream_listener).unwrap();
            let app = axum::Router::new().fallback(|| async {
                (
                    axum::http::StatusCode::OK,
                    [(axum::http::header::CONTENT_TYPE, "application/json")],
                    r#"{"id":"msg_ro","type":"message","role":"assistant","content":[{"type":"text","text":"ok"}],"usage":{"input_tokens":1,"output_tokens":1}}"#,
                )
            });
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = stop_rx.await;
                })
                .await;
        });
    });

    let alloc_port = || {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().to_string()
    };
    let listen_1 = alloc_port();
    let listen_2 = alloc_port();

    let run_cmd = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_")
                || k == "XDG_CONFIG_HOME"
                || k == "XDG_DATA_HOME"
                || k == "APPDATA"
            {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("XDG_CONFIG_HOME", &cfg_dir)
            .env("XDG_DATA_HOME", &data_dir)
            .env("MOCK_KEY", "sk-test-readonly-diag")
            .args(args)
            .output()
            .unwrap()
    };

    assert!(
        run_cmd(&[
            "provider",
            "add",
            "pa",
            "--protocol",
            "anthropic",
            "--base-url",
            &format!("http://{upstream_addr}"),
            "--api-key-env",
            "MOCK_KEY",
        ])
        .status
        .success()
    );

    let up_out = run_cmd(&["up", "--listen", &listen_1]);
    assert!(
        up_out.status.success(),
        "up failed: stdout={} stderr={}",
        String::from_utf8_lossy(&up_out.stdout),
        String::from_utf8_lossy(&up_out.stderr)
    );
    let pid: i32 = fs::read_to_string(magpie_dir.join("magpie-rust.pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let mut guard = CleanupGuard {
        home: home.path().to_path_buf(),
        cfg_dir: cfg_dir.clone(),
        pid: Some(pid),
    };

    // 1. Make config dir tree 0555 while gateway is running: forwarding must still work cleanly!
    chmod_recursive(&magpie_dir, 0o555, 0o555);
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let fwd_status = rt.block_on(async {
        reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap()
            .post(format!("http://{listen_1}/v1/messages"))
            .header("x-api-key", "sk-client")
            .header("anthropic-version", "2023-06-01")
            .json(&serde_json::json!({
                "model": "pa/claude-test",
                "max_tokens": 16,
                "messages": [{"role": "user", "content": "hi"}]
            }))
            .send()
            .await
            .unwrap()
            .status()
    });
    assert_eq!(
        fwd_status,
        reqwest::StatusCode::OK,
        "live gateway must keep forwarding while config dir is read-only"
    );

    // 1b. While gateway is STILL running under 0555 (not killed), `doctor` must still report
    //     `Gateway running on <listen_1>` (never falling back to 8787) AND keep the ✗ unwritable
    //     config dir warning without suggesting `magpie-rust up`.
    let magpie_dir_str = magpie_dir.display().to_string();
    let doc_live_ro_human_out = run_cmd(&["doctor", "--offline"]);
    assert!(
        !doc_live_ro_human_out.status.success(),
        "doctor must exit non-zero when config dir is not writable (✗ error)"
    );
    let doc_live_ro_human = String::from_utf8_lossy(&doc_live_ro_human_out.stdout);
    assert!(
        doc_live_ro_human.contains(&format!("Magpie-Rust Doctor ({listen_1})")),
        "expected Doctor header with live custom port {listen_1}, got:\n{doc_live_ro_human}"
    );
    assert!(
        doc_live_ro_human.contains(&format!("Gateway running on {listen_1} (PID {pid})")),
        "expected Doctor to report running gateway on {listen_1} under 0555, got:\n{doc_live_ro_human}"
    );
    assert!(
        doc_live_ro_human.contains("✗")
            && doc_live_ro_human.contains(&magpie_dir_str)
            && doc_live_ro_human.contains("not writable"),
        "expected ✗ unwritable config dir item while running under 0555:\n{doc_live_ro_human}"
    );
    assert!(
        !doc_live_ro_human.contains("\n  magpie-rust up"),
        "doctor must not suggest `magpie-rust up` while running under 0555:\n{doc_live_ro_human}"
    );
    let doc_live_ro_json: serde_json::Value =
        serde_json::from_slice(&run_cmd(&["doctor", "--offline", "--json"]).stdout).unwrap();
    assert_eq!(
        doc_live_ro_json["gateway_running"], true,
        "{doc_live_ro_json}"
    );
    assert_eq!(doc_live_ro_json["gateway_pid"], pid, "{doc_live_ro_json}");
    assert_eq!(doc_live_ro_json["listen"], listen_1, "{doc_live_ro_json}");
    assert_eq!(
        doc_live_ro_json["config_dir_writable"], false,
        "{doc_live_ro_json}"
    );

    // 2. SIGKILL the gateway while config dir is still 0555.
    let rc = unsafe { libc::kill(pid, libc::SIGKILL) };
    assert_eq!(rc, 0, "SIGKILL failed");
    guard.pid = None;
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        if TcpListener::bind(&listen_1).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }

    // 3. `doctor` must flag unwritable config dir with ✗, exit non-zero, include the path & chmod hint,
    //    and MUST NOT suggest `magpie-rust up`.
    let doc_human_out = run_cmd(&["doctor", "--offline"]);
    assert!(
        !doc_human_out.status.success(),
        "doctor must exit non-zero when config dir is not writable"
    );
    let doc_human = String::from_utf8_lossy(&doc_human_out.stdout);
    assert!(
        doc_human.contains("✗")
            && doc_human.contains(&magpie_dir_str)
            && doc_human.contains("not writable"),
        "expected ✗ unwritable config dir item with path in doctor output:\n{doc_human}"
    );
    assert!(
        doc_human.contains("chmod") && doc_human.contains("u+w"),
        "expected permission recovery hint in doctor output:\n{doc_human}"
    );
    assert!(
        !doc_human.contains("\n  magpie-rust up"),
        "doctor must not suggest `magpie-rust up` when config dir is read-only:\n{doc_human}"
    );

    let doc_json: serde_json::Value =
        serde_json::from_slice(&run_cmd(&["doctor", "--offline", "--json"]).stdout).unwrap();
    assert_eq!(doc_json["config_dir_writable"], false, "{doc_json}");
    assert!(
        doc_json["config_dir_error"]
            .as_str()
            .is_some_and(|s| s.contains(&magpie_dir_str)),
        "{doc_json}"
    );
    let fixes: Vec<&str> = doc_json["fixes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    assert!(
        fixes
            .iter()
            .any(|f| f.contains(&magpie_dir_str) && f.contains("chmod")),
        "expected chmod fix referencing config dir: {fixes:?}"
    );
    assert!(
        fixes.iter().all(|f| !f.starts_with("magpie-rust up")),
        "doctor must not suggest `magpie-rust up` when read-only: {fixes:?}"
    );

    // 4. `up --listen` must fail with concrete path and operation (not bare Permission denied).
    let up_ro = run_cmd(&["up", "--listen", &listen_2]);
    assert!(
        !up_ro.status.success(),
        "up must fail on read-only config dir"
    );
    let up_ro_err = String::from_utf8_lossy(&up_ro.stderr);
    assert!(up_ro_err.contains("MAGPIE_RUST_HOME"), "{up_ro_err}");
    assert!(
        up_ro_err.contains("cannot write ")
            && up_ro_err.contains(&magpie_dir_str)
            && (up_ro_err.contains("Permission denied") || up_ro_err.contains("os error 13")),
        "expected `cannot write <path>: Permission denied` in up stderr, got:\n{up_ro_err}"
    );

    // A writable parent alone does not make an existing config writable.
    chmod_recursive(&magpie_dir, 0o755, 0o644);
    let config = magpie_dir.join("magpie-rust.env");
    fs::write(&config, "# read-only fixture\n").unwrap();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o444)).unwrap();
    let readonly = run_cmd(&["doctor", "--offline", "--json"]);
    let report: serde_json::Value = serde_json::from_slice(&readonly.stdout).unwrap();
    assert_eq!(report["config_dir_writable"], false, "{report}");
    assert_eq!(report["unwritable_paths"][0], config.display().to_string());
    let save = run_cmd(&["init", "--force", "--upstream", "http://127.0.0.1:9"]);
    let err = String::from_utf8_lossy(&save.stderr);
    assert!(!save.status.success());
    assert!(
        err.contains("MAGPIE_RUST_HOME") && err.contains("magpie-rust.env"),
        "{err}"
    );

    // 5. Sub-case: writable config dir, read-only live-gateways/ -> doctor flags live-gateways/
    //    and omits `magpie-rust up`.
    chmod_recursive(&magpie_dir, 0o755, 0o644);
    let live_dir = magpie_dir.join("live-gateways");
    fs::create_dir_all(&live_dir).unwrap();
    fs::set_permissions(&live_dir, fs::Permissions::from_mode(0o555)).unwrap();
    let doc_live_ro: serde_json::Value =
        serde_json::from_slice(&run_cmd(&["doctor", "--offline", "--json"]).stdout).unwrap();
    assert_eq!(doc_live_ro["config_dir_writable"], false, "{doc_live_ro}");
    assert!(
        doc_live_ro["config_dir_error"]
            .as_str()
            .is_some_and(|s| s.contains(&live_dir.display().to_string())),
        "{doc_live_ro}"
    );
    assert!(
        doc_live_ro["fixes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(serde_json::Value::as_str)
            .all(|f| !f.starts_with("magpie-rust up")),
        "{doc_live_ro}"
    );

    // 6. Sub-case: writable dirs, read-only ledger file `usage.jsonl` -> doctor flags it and omits `up`.
    fs::set_permissions(&live_dir, fs::Permissions::from_mode(0o755)).unwrap();
    let jsonl = magpie_dir.join("usage.jsonl");
    fs::write(&jsonl, "").unwrap();
    fs::set_permissions(&jsonl, fs::Permissions::from_mode(0o444)).unwrap();
    let doc_jsonl_ro: serde_json::Value =
        serde_json::from_slice(&run_cmd(&["doctor", "--offline", "--json"]).stdout).unwrap();
    assert_eq!(doc_jsonl_ro["config_dir_writable"], false, "{doc_jsonl_ro}");
    assert!(
        doc_jsonl_ro["config_dir_error"]
            .as_str()
            .is_some_and(|s| s.contains(&jsonl.display().to_string())),
        "{doc_jsonl_ro}"
    );
    assert!(
        doc_jsonl_ro["fixes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(serde_json::Value::as_str)
            .all(|f| !f.starts_with("magpie-rust up")),
        "{doc_jsonl_ro}"
    );

    // 7. Restore permissions -> doctor recovers (`config_dir_writable=true`) and `up` succeeds.
    fs::set_permissions(&jsonl, fs::Permissions::from_mode(0o644)).unwrap();
    let doc_recovered: serde_json::Value =
        serde_json::from_slice(&run_cmd(&["doctor", "--offline", "--json"]).stdout).unwrap();
    assert_eq!(
        doc_recovered["config_dir_writable"], true,
        "{doc_recovered}"
    );
    let up_recovered = run_cmd(&["up", "--listen", &listen_2]);
    assert!(
        up_recovered.status.success(),
        "up should succeed after restoring permissions: stdout={} stderr={}",
        String::from_utf8_lossy(&up_recovered.stdout),
        String::from_utf8_lossy(&up_recovered.stderr)
    );
    assert!(run_cmd(&["down"]).status.success());

    let _ = stop_tx.send(());
    let _ = upstream_thread.join();
}

#[test]
fn connect_rejects_ambiguous_multiple_foreground_serves_without_writing() {
    use std::io::{BufRead, BufReader};

    struct ChildGuard(Option<std::process::Child>);
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            if let Some(mut c) = self.0.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }

    let _port_lock = PORT_ALLOC_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let home = tempfile::tempdir().unwrap();
    let cfg_dir = home.path().join("xdg-config");
    let data_dir = home.path().join("xdg-data");

    let spawn_fg = || -> (ChildGuard, String) {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_")
                || k == "XDG_CONFIG_HOME"
                || k == "XDG_DATA_HOME"
                || k == "APPDATA"
            {
                cmd.env_remove(k);
            }
        }
        let mut child = cmd
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("XDG_CONFIG_HOME", &cfg_dir)
            .env("XDG_DATA_HOME", &data_dir)
            .args([
                "serve",
                "--upstream",
                "http://127.0.0.1:9",
                "--listen",
                "127.0.0.1:0",
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("spawn foreground serve");
        let stderr = child.stderr.take().unwrap();
        let mut reader = BufReader::new(stderr);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let ready: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(ready["event"], "listening", "{line}");
        let addr = ready["address"].as_str().unwrap().to_owned();
        std::thread::spawn(move || {
            let mut sink = String::new();
            while reader.read_line(&mut sink).is_ok_and(|n| n > 0) {
                sink.clear();
            }
        });
        (ChildGuard(Some(child)), addr)
    };

    let run_cmd = |extra_env: &[(&str, &str)], args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        for (k, _) in std::env::vars() {
            if k.starts_with("MAGPIE_RUST_")
                || k == "XDG_CONFIG_HOME"
                || k == "XDG_DATA_HOME"
                || k == "APPDATA"
                || k == "CLAUDE_CONFIG_DIR"
                || k == "CODEX_HOME"
                || k == "OPENCODE_CONFIG"
                || k == "OPENCODE_CONFIG_DIR"
                || k == "GEMINI_CONFIG_DIR"
            {
                cmd.env_remove(k);
            }
        }
        cmd.env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("XDG_CONFIG_HOME", &cfg_dir)
            .env("XDG_DATA_HOME", &data_dir);
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        cmd.args(args).output().unwrap()
    };

    // Pre-seed Claude settings to verify an ambiguous connect never mutates or creates sidecars.
    let claude_path = home.path().join(".claude/settings.json");
    fs::create_dir_all(claude_path.parent().unwrap()).unwrap();
    let original_claude = "{\n  \"theme\": \"dark\"\n}\n";
    fs::write(&claude_path, original_claude).unwrap();

    let (fg1, addr1) = spawn_fg();
    let (fg2, addr2) = spawn_fg();

    // 1. `connect claude` and `connect all` without explicit port must fail non-zero,
    //    list both running ports, suggest --listen / MAGPIE_RUST_LISTEN, and write nothing.
    for client in ["claude", "all"] {
        let out = run_cmd(&[], &["connect", client]);
        assert!(
            !out.status.success(),
            "connect {client} must fail when two foreground gateways are running: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("multiple running gateways")
                && stderr.contains(&addr1)
                && stderr.contains(&addr2)
                && stderr.contains("--listen")
                && stderr.contains("MAGPIE_RUST_LISTEN"),
            "expected clear ambiguity error listing {addr1} and {addr2}, got:\n{stderr}"
        );
        assert_eq!(
            fs::read_to_string(&claude_path).unwrap(),
            original_claude,
            "claude settings.json must remain untouched on ambiguous connect {client}"
        );
        assert!(
            !home
                .path()
                .join(".claude/settings.json.magpie-rust.bak")
                .exists()
        );
        assert!(
            !home
                .path()
                .join(".claude/settings.json.magpie-rust.json")
                .exists()
        );
        assert!(!home.path().join(".codex/config.toml").exists());
    }

    // 2. Explicit `--listen` disambiguates, writes the chosen port, recognizes the port is
    //    already running (does NOT suggest `magpie-rust up --listen`), and subsequent
    //    `disconnect claude` displays the actual wired address instead of 127.0.0.1:8787.
    let flag_out = run_cmd(&[], &["connect", "claude", "--listen", &addr2]);
    assert!(
        flag_out.status.success(),
        "connect claude --listen failed: {}",
        String::from_utf8_lossy(&flag_out.stderr)
    );
    let flag_stdout = String::from_utf8_lossy(&flag_out.stdout);
    assert!(
        flag_stdout.contains(&format!("Magpie-Rust Connect ({addr2})")),
        "{flag_stdout}"
    );
    assert!(
        flag_stdout.contains(&format!("already running on http://{addr2}")),
        "connect --listen on running port should state gateway is already running:\n{flag_stdout}"
    );
    assert!(
        !flag_stdout.contains(&format!("magpie-rust up --listen {addr2}")),
        "connect --listen on running port must not suggest `magpie-rust up --listen`:\n{flag_stdout}"
    );
    let claude_after_flag: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&claude_path).unwrap()).unwrap();
    assert_eq!(
        claude_after_flag["env"]["ANTHROPIC_BASE_URL"],
        format!("http://{addr2}")
    );
    let disc_flag = run_cmd(&[], &["disconnect", "claude"]);
    assert!(disc_flag.status.success());
    let disc_flag_stdout = String::from_utf8_lossy(&disc_flag.stdout);
    assert!(
        disc_flag_stdout.contains(&format!("Magpie-Rust Disconnect ({addr2})")),
        "disconnect claude should display actual wired address ({addr2}), got:\n{disc_flag_stdout}"
    );
    assert!(
        !disc_flag_stdout.contains("Magpie-Rust Disconnect (127.0.0.1:8787)"),
        "disconnect claude must not fall back to 127.0.0.1:8787:\n{disc_flag_stdout}"
    );

    // 3. Explicit `MAGPIE_RUST_LISTEN` disambiguates, recognizes the port is running, and
    //    subsequent `disconnect claude` shows `addr1`.
    let env_out = run_cmd(&[("MAGPIE_RUST_LISTEN", &addr1)], &["connect", "claude"]);
    assert!(
        env_out.status.success(),
        "MAGPIE_RUST_LISTEN connect claude failed: {}",
        String::from_utf8_lossy(&env_out.stderr)
    );
    let env_stdout = String::from_utf8_lossy(&env_out.stdout);
    assert!(
        env_stdout.contains(&format!("Magpie-Rust Connect ({addr1})")),
        "{env_stdout}"
    );
    assert!(
        env_stdout.contains(&format!("already running on http://{addr1}")),
        "{env_stdout}"
    );
    assert!(
        !env_stdout.contains(&format!("magpie-rust up --listen {addr1}")),
        "{env_stdout}"
    );
    let claude_after_env: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&claude_path).unwrap()).unwrap();
    assert_eq!(
        claude_after_env["env"]["ANTHROPIC_BASE_URL"],
        format!("http://{addr1}")
    );
    let disc_env = run_cmd(&[], &["disconnect", "claude"]);
    assert!(disc_env.status.success());
    let disc_env_stdout = String::from_utf8_lossy(&disc_env.stdout);
    assert!(
        disc_env_stdout.contains(&format!("Magpie-Rust Disconnect ({addr1})")),
        "disconnect claude should display actual wired address ({addr1}), got:\n{disc_env_stdout}"
    );
    assert!(
        !disc_env_stdout.contains("Magpie-Rust Disconnect (127.0.0.1:8787)"),
        "{disc_env_stdout}"
    );

    // 4. Stop the second foreground serve -> single remaining gateway is unambiguous.
    drop(fg2);
    let single_out = run_cmd(&[], &["connect", "claude"]);
    assert!(
        single_out.status.success(),
        "connect claude should succeed once only one foreground gateway remains: {}",
        String::from_utf8_lossy(&single_out.stderr)
    );
    assert!(
        String::from_utf8_lossy(&single_out.stdout)
            .contains(&format!("Magpie-Rust Connect ({addr1})"))
    );
    assert!(run_cmd(&[], &["disconnect", "claude"]).status.success());

    drop(fg1);
}
