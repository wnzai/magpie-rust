//! Drives the real `magpie-rust` binary the way the app does: init, start,
//! status, stop. Set MAGPIE_RUST_BIN to the binary; the test is skipped (and says
//! so) when it is not built.

use std::{
    io::{Read, Write},
    net::TcpListener,
    path::PathBuf,
    thread,
};

use magpie_rust_desktop::{
    config, extensions,
    gateway::{self, Gateway},
};
use serde_json::json;

fn binary() -> Option<PathBuf> {
    let path = std::env::var_os("MAGPIE_RUST_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let name = if cfg!(windows) {
                "magpie-rust.exe"
            } else {
                "magpie-rust"
            };
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/release")
                .join(name)
        });
    path.is_file().then_some(path).or_else(|| {
        eprintln!(
            "skipping: build magpie-rust first (cargo build --release) or set MAGPIE_RUST_BIN"
        );
        None
    })
}

/// A one-endpoint mock upstream that answers every request with 200 JSON.
fn mock_upstream() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            thread::spawn(move || {
                let mut stream = stream;
                let mut buffer = [0; 65536];
                let _ = stream.read(&mut buffer);
                let body = r#"{"ok":true}"#;
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    format!("http://{address}")
}

fn free_port() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().to_string()
}

#[test]
fn desktop_provider_updates_are_redacted_and_detect_conflicts() {
    let Some(binary) = binary() else { return };
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("magpie-rust.env");
    let path = dir.path().join("magpie.json");
    let mut document = json!({
        "providers": {
            "main": {"name":"main", "protocol":"openai", "base_url":"https://main.invalid",
                "api_key":"secret-inline", "models":["alpha"], "extension":"secret-extension",
                "quota_groups":[{"name":"q","url":"https://quota.invalid","headers":{"X-Key":"secret-header"}}]},
            "other": {"name":"other", "protocol":"openai-responses", "base_url":"https://other.invalid",
                "auth":"oauth", "oauth":{"provider":"codex", "refresh_token":"secret-oauth"}}
        },
        "extension": {"extra":true}
    });
    std::fs::write(&path, document.to_string()).unwrap();
    let invoke = |request| gateway::provider_editor(&binary, &config, &request);
    assert_eq!(
        invoke(json!({"action":"list"})).unwrap(),
        json!(["main", "other"])
    );
    let main = invoke(json!({"action":"read","name":"main"})).unwrap();
    let other = invoke(json!({"action":"read","name":"other"})).unwrap();
    assert!(!main.to_string().contains("secret-"));
    assert!(!other.to_string().contains("secret-"));
    let save = |row: &serde_json::Value, patch| {
        invoke(json!({
            "action":"update", "name":row["name"], "revision":row["revision"], "patch":patch
        }))
    };
    save(&other, json!({"weight": 3})).unwrap();
    document["providers"]["other"]["weight"] = json!(3);
    let result = save(&main, json!({"models":["beta"],"api_key":"   "})).unwrap();
    assert_eq!(result, json!({"restart":false}));
    document["providers"]["main"]["models"] = json!(["beta"]);
    let after = std::fs::read(&path).unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&after).unwrap(),
        document
    );
    assert_eq!(
        save(&main, json!({"weight": 4})).unwrap_err(),
        "providerStale"
    );
    let fresh = invoke(json!({"action":"read","name":"main"})).unwrap();
    assert_eq!(
        save(&fresh, json!({"base_url":"https://new.invalid"})).unwrap_err(),
        "providerDestination"
    );
    assert_eq!(
        save(&fresh, json!({"oauth":{"token":"injected"}})).unwrap_err(),
        "providerInvalid"
    );
    assert_eq!(std::fs::read(&path).unwrap(), after);
    let result = save(
        &fresh,
        json!({"base_url":"https://new.invalid","api_key":"secret-new"}),
    )
    .unwrap();
    assert_eq!(result, json!({"restart":true}));
    document["providers"]["main"]["api_key"] = json!("secret-new");
    document["providers"]["main"]["base_url"] = json!("https://new.invalid");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&std::fs::read(&path).unwrap()).unwrap(),
        document
    );
    std::fs::remove_file(&path).unwrap();
    assert_eq!(
        save(&fresh, json!({"weight": 5})).unwrap_err(),
        "providerMissing"
    );
    assert!(!path.exists());
}

#[test]
fn init_start_status_stop_round_trip() {
    let Some(binary) = binary() else { return };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("magpie-rust.env");
    let upstream = mock_upstream();
    let listen = free_port();

    let written = gateway::init(&binary, &path, &upstream, &listen, "mock-model").unwrap();
    assert_eq!(written, path.display().to_string());
    let setup = config::load(&path);
    assert!(setup.configured);
    assert_eq!(setup.listen, listen);
    assert_eq!(setup.model, "mock-model");

    let settings = [("max_task_requests".to_owned(), 5)].into_iter().collect();
    config::save_settings(&path, &settings).unwrap();

    let gateway = Gateway::default();
    let state = gateway.start(&binary, &path);
    assert!(state.running, "{state:?}");
    assert_eq!(state.address.as_deref(), Some(listen.as_str()));

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .proxy(None)
        .http_status_as_error(false)
        .build()
        .into();
    let response = agent
        .post(format!("http://{listen}/v1/chat/completions"))
        .header("x-magpie-task-id", "desktop-test")
        .header("authorization", "Bearer sk-desktop-secret")
        .send("{}")
        .unwrap();
    assert_eq!(response.status(), 200);

    let status = gateway.status().unwrap().unwrap();
    assert_eq!(status["config"]["max_task_requests"], 5);
    assert_eq!(status["tasks"][0]["id"], "desktop-test");
    assert_eq!(status["tasks"][0]["requests"]["remaining"], 4);
    assert_eq!(status["recent_requests"][0]["status"], 200);
    assert!(!status.to_string().contains("sk-desktop-secret"));

    let stopped = gateway.stop();
    assert!(!stopped.running);
    assert!(gateway.status().unwrap().is_none());
}

#[test]
fn start_reports_port_in_use_and_bad_upstream() {
    let Some(binary) = binary() else { return };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("magpie-rust.env");
    let busy = TcpListener::bind("127.0.0.1:0").unwrap();
    let listen = busy.local_addr().unwrap().to_string();
    gateway::init(&binary, &path, "http://127.0.0.1:9", &listen, "m").unwrap();

    let gateway = Gateway::default();
    let state = gateway.start(&binary, &path);
    assert!(!state.running);
    assert!(
        state.error.as_deref().unwrap().contains("already in use"),
        "{state:?}"
    );

    let error = gateway::init(&binary, &path, "http://127.0.0.1:9/v1", &listen, "m").unwrap_err();
    assert!(error.contains("drop the trailing /v1"), "{error}");
}

#[test]
fn client_overrides_round_trip_with_isolated_home() {
    let Some(binary) = binary() else { return };
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let path = home.join(".config/magpie-rust/magpie-rust.env");
    let codex = home.join(".codex/config.toml");
    std::fs::create_dir_all(codex.parent().unwrap()).unwrap();
    let original = "# keep this\nmodel = \"original\"\nmodel_reasoning_effort = \"high\"\n";
    std::fs::write(&codex, original).unwrap();
    gateway::init(&binary, &path, "http://127.0.0.1:9", "127.0.0.1:8811", "m").unwrap();
    for action in ["connect", "connect", "disconnect", "disconnect"] {
        gateway::wiring(&binary, &path, Some(home), action, "all").unwrap();
        let status = gateway::wiring(&binary, &path, Some(home), "clients", "all").unwrap();
        for client in ["claude", "codex", "opencode", "gemini"] {
            assert_eq!(status["clients"][client], action == "connect");
        }
        if action == "connect" {
            let text = std::fs::read_to_string(&codex).unwrap();
            assert!(text.contains("8811/v1") && text.contains("model_reasoning_effort"));
        }
    }
    assert_eq!(std::fs::read_to_string(codex).unwrap(), original);
    assert!(!home.join(".claude/settings.json").exists());
    assert!(!home.join(".config/opencode/opencode.json").exists());
    assert!(!home.join(".gemini/settings.json").exists());
    assert!(!home.join(".gemini/.env").exists());

    // Individual Gemini CLI wiring must also be accepted by Desktop's sidecar bridge.
    gateway::wiring(&binary, &path, Some(home), "connect", "gemini").unwrap();
    let gem_on = gateway::wiring(&binary, &path, Some(home), "clients", "all").unwrap();
    assert_eq!(gem_on["clients"]["gemini"], true);
    gateway::wiring(&binary, &path, Some(home), "disconnect", "gemini").unwrap();
    let gem_off = gateway::wiring(&binary, &path, Some(home), "clients", "all").unwrap();
    assert_eq!(gem_off["clients"]["gemini"], false);
    assert!(!home.join(".gemini/settings.json").exists());
    assert!(!home.join(".gemini/.env").exists());
}

#[test]
fn saving_can_clear_route_overrides() {
    let Some(binary) = binary() else { return };
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("magpie-rust.env");
    let listen = free_port();
    gateway::init(&binary, &config, "http://127.0.0.1:9", &listen, "m").unwrap();
    let mut routes = std::collections::BTreeMap::from([
        ("upstream".into(), mock_upstream()),
        ("fallback".into(), "http://127.0.0.1:9".into()),
    ]);
    gateway::configure(&binary, &config, &routes).unwrap();
    assert!(config::load(&config).routes["fallback"].contains(":9"));
    routes.remove("fallback");
    gateway::configure(&binary, &config, &routes).unwrap();
    assert_eq!(config::load(&config).routes["fallback"], "");
    assert_eq!(config::load(&config).listen, listen);
}

#[test]
fn desktop_recognizes_cli_setup_magpie_json_and_running_managed_gateway() {
    let Some(binary) = binary() else { return };
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let cfg_dir = home.join(".config/magpie-rust");
    let config = cfg_dir.join("magpie-rust.env");
    let upstream = mock_upstream();
    let listen = free_port();

    // Run `magpie-rust setup --yes` (writes magpie.json + MAGPIE_RUST_LISTEN, starts `up`)
    let setup_out = std::process::Command::new(&binary)
        .arg("--home")
        .arg(home)
        .args([
            "setup",
            "--yes",
            "--provider",
            "localmock",
            "--protocol",
            "openai",
            "--base-url",
            &upstream,
            "--api-key",
            "sk-localmock-test-key",
            "--model",
            "gpt-5.5",
            "--agent",
            "none",
            "--listen",
            &listen,
            "--skip-test",
        ])
        .output()
        .unwrap();
    assert!(
        setup_out.status.success(),
        "{}",
        String::from_utf8_lossy(&setup_out.stderr)
    );

    // Desktop must see configured == true from magpie.json fallback.
    let loaded = config::load(&config);
    assert!(loaded.configured, "{loaded:?}");
    assert_eq!(loaded.upstream, upstream);
    assert_eq!(loaded.listen, listen);

    // Desktop must recognize the already-running CLI-managed gateway and read /api/status.
    let gw = Gateway::default();
    let st = gw.state_with_config(&config);
    assert!(st.running, "{st:?}");
    assert_eq!(st.address.as_deref(), Some(listen.as_str()));
    let status = gw.status_with_config(&config).unwrap().unwrap();
    assert_eq!(status["config"]["listen"], listen);

    // Stopping from Desktop cleanly stops the CLI-managed gateway via `magpie-rust down`.
    let stopped = gw.stop_with_config(&binary, &config);
    assert!(!stopped.running, "{stopped:?}");
}

#[test]
fn desktop_update_prefs_and_url_guard() {
    let Some(binary) = binary() else { return };
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("magpie-rust.env");

    let skipped = gateway::set_update_pref(&binary, &config, "skip", Some("0.9.3"), None).unwrap();
    assert_eq!(skipped["skipped_version"], "0.9.3");

    let off = gateway::set_update_pref(&binary, &config, "set_auto", None, Some(false)).unwrap();
    assert_eq!(off["auto_check"], false);

    let cleared = gateway::set_update_pref(&binary, &config, "clear_skip", None, None).unwrap();
    assert!(cleared["skipped_version"].is_null());

    // Refuse untrusted non-official release URLs.
    assert!(gateway::open_release_url("https://evil.example/download").is_err());
    assert!(gateway::open_release_url("file:///etc/passwd").is_err());
}

fn cli_has_probe(binary: &std::path::Path) -> bool {
    std::process::Command::new(binary)
        .args(["mcp", "doctor", "--help"])
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("--probe"))
}

fn cli_has_mcp_client(binary: &std::path::Path) -> bool {
    std::process::Command::new(binary)
        .args(["mcp-client", "--help"])
        .output()
        .is_ok_and(|o| {
            let s = String::from_utf8_lossy(&o.stdout);
            o.status.success() && s.contains("preview") && s.contains("connect")
        })
}

fn cli_has_plugin_host(binary: &std::path::Path) -> bool {
    std::process::Command::new(binary)
        .args(["plugin", "host", "--help"])
        .output()
        .is_ok_and(|o| o.status.success())
}

fn cli_has_mcp_add_plugin(binary: &std::path::Path) -> bool {
    std::process::Command::new(binary)
        .args(["mcp", "add", "--help"])
        .output()
        .is_ok_and(|o| {
            o.status.success() && String::from_utf8_lossy(&o.stdout).contains("--plugin")
        })
}

#[test]
fn extensions_snapshot_and_toggle_with_real_cli_isolated_home() {
    let Some(binary) = binary() else { return };
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let config = home.join(".config/magpie-rust/magpie-rust.env");

    let run_mcp = |args: &[&str]| {
        let out = std::process::Command::new(&binary)
            .env_remove("MAGPIE_RUST_HOME")
            .env("MAGPIE_RUST_CONFIG", &config)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "mcp {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };

    // Register two fake MCP backends in the isolated temp HOME; neither is ever launched.
    run_mcp(&[
        "mcp",
        "add",
        "local",
        "--client",
        "codex",
        "--client",
        "claude",
        "--",
        "/nonexistent/fake-mcp-server",
        "--secret=sk-argv-must-never-leak",
    ]);
    run_mcp(&[
        "mcp",
        "add",
        "remote",
        "--url",
        "http://127.0.0.1:19999/mcp",
        "--bearer-env",
        "FAKE_MCP_BEARER_SECRET",
    ]);

    let expect_probe = cli_has_probe(&binary);
    let expect_mcp_client = cli_has_mcp_client(&binary);
    let expect_plugin_host = cli_has_plugin_host(&binary);
    let expect_mcp_add_plugin = cli_has_mcp_add_plugin(&binary);

    let snap = extensions::handle(&binary, &config, &json!({"action": "snapshot"})).unwrap();
    let snap_text = snap.to_string();
    assert!(!snap_text.contains("sk-argv-must-never-leak"));
    assert!(!snap_text.contains("fake-mcp-server"));
    assert!(!snap_text.contains("FAKE_MCP_BEARER_SECRET"));
    assert!(!snap_text.contains("19999"));

    assert_eq!(snap["mcp"]["supported"], true);
    assert_eq!(snap["mcp"]["offline_ok"], true);
    assert_eq!(snap["mcp"]["probe_supported"], expect_probe);
    assert_eq!(snap["mcp"]["mcp_client_supported"], expect_mcp_client);
    assert_eq!(
        snap["mcp"]["mcp_add_plugin_supported"],
        expect_mcp_add_plugin
    );
    assert_eq!(snap["plugin_host"]["supported"], expect_plugin_host);
    assert_eq!(snap["mcp"]["servers"].as_array().unwrap().len(), 2);
    assert_eq!(snap["mcp"]["servers"][0]["name"], "local");
    assert_eq!(snap["mcp"]["servers"][0]["transport"], "stdio");
    assert_eq!(snap["mcp"]["servers"][0]["enabled"], true);
    assert_eq!(
        snap["mcp"]["servers"][0]["visible_clients"],
        json!(["claude", "codex"])
    );
    assert_eq!(snap["mcp"]["servers"][1]["name"], "remote");
    assert_eq!(snap["mcp"]["servers"][1]["transport"], "http");
    assert_eq!(snap["mcp"]["servers"][1]["all_clients"], true);
    assert_eq!(
        snap["mcp"]["servers"][1]["visible_clients"]
            .as_array()
            .unwrap()
            .len(),
        6
    );

    // Disable and re-enable `local` via the real CLI.
    extensions::handle(
        &binary,
        &config,
        &json!({"action": "mcp_disable", "name": "local"}),
    )
    .unwrap();
    let after_off = extensions::handle(&binary, &config, &json!({"action": "snapshot"})).unwrap();
    assert_eq!(after_off["mcp"]["servers"][0]["enabled"], false);
    assert_eq!(after_off["mcp"]["servers"][0]["visible_clients"], json!([]));

    extensions::handle(
        &binary,
        &config,
        &json!({"action": "mcp_enable", "name": "local"}),
    )
    .unwrap();
    let after_on = extensions::handle(&binary, &config, &json!({"action": "snapshot"})).unwrap();
    assert_eq!(after_on["mcp"]["servers"][0]["enabled"], true);

    // On older/main CLIs without `--probe`, single-server probe degrades cleanly.
    if !expect_probe {
        let probe = extensions::handle(
            &binary,
            &config,
            &json!({"action": "mcp_probe_server", "name": "local"}),
        )
        .unwrap();
        assert_eq!(probe, json!({"supported": false, "results": []}));
    }

    // Tampered mcp.json triggers sanitized integrity error without leaking raw paths.
    let mcp_json = config.with_file_name("mcp.json");
    std::fs::write(&mcp_json, "{\"version\":1,\"servers\":{}}\n").unwrap();
    let tampered = extensions::handle(&binary, &config, &json!({"action": "snapshot"})).unwrap();
    assert_eq!(tampered["mcp"]["offline_ok"], false);
    assert_eq!(tampered["mcp"]["error"], "extMcpIntegrityError");
    assert!(!tampered.to_string().contains(&home.display().to_string()));
}

#[cfg(unix)]
#[test]
fn extensions_real_combined_cli_single_all_probe_and_plugin_host_in_isolated_home() {
    let Some(binary) = binary() else { return };
    if !cli_has_probe(&binary) || !cli_has_plugin_host(&binary) {
        eprintln!(
            "skipping combined CLI test: {} does not include --probe and plugin host",
            binary.display()
        );
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let config = home.join(".config/magpie-rust/magpie-rust.env");

    // Create two harmless Python3 stdio MCP servers (`all` and `other`) that mark launches.
    let server_py = home.join("echo_mcp.py");
    std::fs::write(
        &server_py,
        r#"import json, pathlib, sys
marker = pathlib.Path(sys.argv[1])
marker.write_text("started\n")
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    m = msg.get("method")
    if m == "notifications/initialized":
        continue
    if m == "initialize":
        res = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "t", "version": "1"}}
    elif m == "tools/list":
        res = {"tools": [{"name": "ping", "description": "SECRET_DESC", "inputSchema": {"type": "object"}}]}
    else:
        res = {}
    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": res}) + "\n")
    sys.stdout.flush()
"#,
    )
    .unwrap();
    let all_marker = home.join("all.started");
    let other_marker = home.join("other.started");

    let run_cli = |args: &[&str]| -> std::process::Output {
        let out = std::process::Command::new(&binary)
            .env_remove("MAGPIE_RUST_HOME")
            .env("MAGPIE_RUST_CONFIG", &config)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "cli {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        out
    };

    run_cli(&[
        "mcp",
        "add",
        "all",
        "--client",
        "codex",
        "--",
        "python3",
        server_py.to_str().unwrap(),
        all_marker.to_str().unwrap(),
    ]);
    run_cli(&[
        "mcp",
        "add",
        "other",
        "--client",
        "claude",
        "--",
        "python3",
        server_py.to_str().unwrap(),
        other_marker.to_str().unwrap(),
    ]);

    // Probing single server literally named `all` MUST NOT start unrelated server `other`.
    let one = extensions::handle(
        &binary,
        &config,
        &json!({"action": "mcp_probe_server", "name": "all"}),
    )
    .unwrap();
    assert_eq!(one["supported"], true);
    let one_rows = one["results"].as_array().unwrap();
    assert_eq!(one_rows.len(), 1);
    assert_eq!(one_rows[0]["name"], "all");
    assert_eq!(one_rows[0]["state"], "ok");
    assert_eq!(one_rows[0]["tools"], 1);
    assert!(all_marker.exists(), "server `all` should have been probed");
    assert!(
        !other_marker.exists(),
        "single-row `all` probe must never start unrelated server `other`"
    );
    assert!(!one.to_string().contains("SECRET_DESC"));

    // Explicit `mcp_probe_all` probes both enabled servers.
    let all = extensions::handle(&binary, &config, &json!({"action": "mcp_probe_all"})).unwrap();
    assert_eq!(all["supported"], true);
    assert_eq!(all["results"].as_array().unwrap().len(), 2);
    assert!(other_marker.exists());

    // Local plugin with a path-shaped package.json name must never leak into UI metadata.
    let plugin_dir = home.join("sample-plugin");
    std::fs::create_dir_all(&plugin_dir).unwrap();
    std::fs::write(
        plugin_dir.join("package.json"),
        r#"{"name":"/tmp/FAKE_PRIVATE_PATH","version":"1.0.0","main":"index.mjs"}"#,
    )
    .unwrap();
    std::fs::write(plugin_dir.join("index.mjs"), "export default {};\n").unwrap();

    let inspect_out = run_cli(&[
        "plugin",
        "host",
        "inspect",
        plugin_dir.to_str().unwrap(),
        "--json",
    ]);
    let inspect_doc: serde_json::Value = serde_json::from_slice(&inspect_out.stdout).unwrap();
    let sha = inspect_doc["sha256"].as_str().unwrap();
    run_cli(&[
        "plugin",
        "host",
        "trust",
        "--name",
        "pathpkg",
        plugin_dir.to_str().unwrap(),
        "--sha256",
        sha,
    ]);

    let snap = extensions::handle(&binary, &config, &json!({"action": "snapshot"})).unwrap();
    assert_eq!(snap["plugin_host"]["supported"], true);
    let plugin = &snap["plugin_host"]["plugins"][0];
    assert_eq!(plugin["name"], "pathpkg");
    assert_eq!(plugin["status"], "disabled");
    assert!(
        plugin["package"].is_null(),
        "path-shaped package name must be stripped: {plugin}"
    );
    assert_eq!(plugin["version"], "1.0.0");
    assert_eq!(plugin["entry"], "index.mjs");
    assert!(!snap.to_string().contains("FAKE_PRIVATE_PATH"));

    // Modify plugin after approval; snapshot reports changed and enable returns extPluginChanged.
    std::fs::write(
        plugin_dir.join("index.mjs"),
        "export default { changed: true };\n",
    )
    .unwrap();
    let after_change =
        extensions::handle(&binary, &config, &json!({"action": "snapshot"})).unwrap();
    assert_eq!(
        after_change["plugin_host"]["plugins"][0]["status"],
        "changed"
    );
    assert_eq!(
        extensions::handle(
            &binary,
            &config,
            &json!({"action": "plugin_enable", "name": "pathpkg"})
        )
        .unwrap_err(),
        "extPluginChanged"
    );

    // When the real CLI supports `mcp add --plugin` (ae43d5f+), verify real plugin probe `detail`
    // enums (`plugin_disabled`, `plugin_changed`, `plugin_unregistered`) without forwarding `hint`.
    if cli_has_mcp_add_plugin(&binary) {
        let calc_dir = home.join("calc-plugin");
        std::fs::create_dir_all(&calc_dir).unwrap();
        std::fs::write(
            calc_dir.join("package.json"),
            r#"{"name":"calc-pkg","version":"1.0.0","main":"index.mjs"}"#,
        )
        .unwrap();
        std::fs::write(calc_dir.join("index.mjs"), "export default {};\n").unwrap();

        let insp = run_cli(&[
            "plugin",
            "host",
            "inspect",
            calc_dir.to_str().unwrap(),
            "--json",
        ]);
        let insp_doc: serde_json::Value = serde_json::from_slice(&insp.stdout).unwrap();
        let calc_sha = insp_doc["sha256"].as_str().unwrap();
        run_cli(&[
            "plugin",
            "host",
            "trust",
            "--name",
            "calc",
            calc_dir.to_str().unwrap(),
            "--sha256",
            calc_sha,
        ]);
        run_cli(&["plugin", "host", "enable", "--name", "calc"]);
        run_cli(&[
            "mcp", "add", "math", "--plugin", "calc", "--client", "codex",
        ]);

        // 1) plugin_disabled
        run_cli(&["plugin", "host", "disable", "--name", "calc"]);
        let disabled_probe = extensions::handle(
            &binary,
            &config,
            &json!({"action": "mcp_probe_server", "name": "math"}),
        )
        .unwrap();
        assert_eq!(disabled_probe["results"][0]["state"], "error");
        assert_eq!(disabled_probe["results"][0]["detail"], "plugin_disabled");
        assert!(!disabled_probe.to_string().contains("\"hint\""));
        assert!(
            !disabled_probe
                .to_string()
                .contains(&home.display().to_string())
        );

        // 2) plugin_changed
        run_cli(&["plugin", "host", "enable", "--name", "calc"]);
        std::fs::write(calc_dir.join("index.mjs"), "export default { v: 2 };\n").unwrap();
        let changed_probe = extensions::handle(
            &binary,
            &config,
            &json!({"action": "mcp_probe_server", "name": "math"}),
        )
        .unwrap();
        assert_eq!(changed_probe["results"][0]["state"], "error");
        assert_eq!(changed_probe["results"][0]["detail"], "plugin_changed");
        assert!(!changed_probe.to_string().contains("\"hint\""));

        // 3) plugin_unregistered
        run_cli(&["plugin", "host", "uninstall", "--name", "calc"]);
        let unreg_probe = extensions::handle(
            &binary,
            &config,
            &json!({"action": "mcp_probe_server", "name": "math"}),
        )
        .unwrap();
        assert_eq!(unreg_probe["results"][0]["state"], "error");
        assert_eq!(unreg_probe["results"][0]["detail"], "plugin_unregistered");
        assert!(!unreg_probe.to_string().contains("\"hint\""));
    }
}

#[cfg(unix)]
#[test]
fn extensions_handles_future_plugin_host_probe_and_old_cli_gracefully() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join(".config/magpie-rust/magpie-rust.env");
    let log_file = dir.path().join("invocations.log");

    // 1) Combined CLI fixture matching #91 (plugin host), #94 (mcp-client), and #96 (mcp doctor --probe --json).
    let future_bin = dir.path().join("magpie-rust-future");
    let future_script = format!(
        r#"#!/bin/sh
echo "$@" >> "{log}"
case "$1 $2 $3" in
  "mcp list ")
    printf 'all\tstdio\tenabled\tcodex\nother\thttp\tenabled\tclaude\n'
    exit 0
    ;;
  "mcp doctor --help")
    echo "Usage: magpie-rust mcp doctor [--probe [<PROBE>]] [--json]"
    exit 0
    ;;
  "mcp add --help")
    echo "Usage: magpie-rust mcp add [--plugin <PLUGIN>] [--client <CLIENT>] <NAME>"
    exit 0
    ;;
  "mcp-client --help ")
    echo "Usage: magpie-rust mcp-client <COMMAND> (preview, connect, status, disconnect)"
    exit 0
    ;;
  "mcp doctor ")
    echo "MCP configuration OK, 2 registered servers"
    exit 0
    ;;
  "mcp doctor --probe=all")
    echo '[{{"name":"all","state":"ok","why":null,"detail":"plugin_disabled","hint":"RAW_HINT_OK","protocol":"2025-06-18","list_ms":34,"tools":2,"clients":{{"codex":2}},"drift":true,"description":"SECRET_DESC","argv":["/secret/bin"]}}]'
    exit 0
    ;;
  "mcp doctor --probe")
    echo '[{{"name":"all","state":"error","why":"exited","detail":"bun_unavailable","hint":"RAW_HINT /Users/secret/bun","protocol":null,"list_ms":12,"tools":0,"clients":{{}}}},{{"name":"other","state":"error","why":"exited","detail":"arbitrary_error /etc/passwd","hint":"RAW_HINT_2","protocol":null,"list_ms":9,"tools":0,"clients":{{}}}}]'
    exit 0
    ;;
  "plugin host list")
    echo '{{"plugins":[{{"name":"calc","status":"enabled","approval":{{"path":"/Users/private/calc","entry":"src/index.ts","package":"@acme/calc","version":"1.0.0","sha256":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"}}}},{{"name":"drift","status":"changed","approval":{{"path":"/Users/private/drift","entry":"mod.js","package":"/tmp/FAKE_PRIVATE_PATH","version":"../bad","sha256":"fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210"}}}}]}}'
    exit 0
    ;;
  "plugin host disable")
    echo '{{"name":"calc","action":"disabled"}}'
    exit 0
    ;;
  "plugin host enable")
    echo "plugin changed, inspect and trust the new digest before enabling" >&2
    exit 1
    ;;
  "plugin routes --json")
    echo '{{"routes":[{{"model":"plugin/demo/chat","gateway":"http://127.0.0.1:3425","key_required":true}}]}}'
    exit 0
    ;;
  *)
    echo "error: unrecognized subcommand" >&2
    exit 2
    ;;
esac
"#,
        log = log_file.display()
    );
    std::fs::write(&future_bin, future_script).unwrap();
    std::fs::set_permissions(&future_bin, std::fs::Permissions::from_mode(0o755)).unwrap();

    let snap = extensions::handle(&future_bin, &cfg, &json!({"action": "snapshot"})).unwrap();
    assert_eq!(snap["mcp"]["probe_supported"], true);
    assert_eq!(snap["mcp"]["mcp_client_supported"], true);
    assert_eq!(snap["mcp"]["mcp_add_plugin_supported"], true);
    assert_eq!(snap["plugin_host"]["supported"], true);
    assert_eq!(snap["plugin_host"]["plugins"].as_array().unwrap().len(), 2);
    assert_eq!(snap["plugin_host"]["plugins"][0]["package"], "@acme/calc");
    assert_eq!(
        snap["plugin_host"]["plugins"][0]["digest_prefix"],
        "0123456789ab"
    );
    assert_eq!(snap["plugin_host"]["plugins"][0]["entry"], "index.ts");
    assert_eq!(snap["plugin_host"]["plugins"][1]["status"], "changed");
    assert!(snap["plugin_host"]["plugins"][1]["package"].is_null());
    assert!(snap["plugin_host"]["plugins"][1]["version"].is_null());
    assert_eq!(
        snap["plugin_routes"]["routes"][0]["model"],
        "plugin/demo/chat"
    );
    assert!(!snap.to_string().contains("/Users/private"));
    assert!(!snap.to_string().contains("FAKE_PRIVATE_PATH"));

    // Verify snapshot never probed or ran trust/mcp serve.
    let log_after_snap = std::fs::read_to_string(&log_file).unwrap();
    assert!(!log_after_snap.contains("--probe="));
    assert!(!log_after_snap.contains("trust"));
    assert!(!log_after_snap.contains("plugin host mcp"));

    // Explicit single-server probe for name `"all"` passes `--probe=all` and returns ONLY `all`.
    let probe = extensions::handle(
        &future_bin,
        &cfg,
        &json!({"action": "mcp_probe_server", "name": "all"}),
    )
    .unwrap();
    assert_eq!(probe["supported"], true);
    assert_eq!(probe["results"].as_array().unwrap().len(), 1);
    assert_eq!(probe["results"][0]["name"], "all");
    assert_eq!(probe["results"][0]["state"], "ok");
    assert_eq!(probe["results"][0]["protocol"], "2025-06-18");
    assert_eq!(probe["results"][0]["tools"], 2);
    assert_eq!(probe["results"][0]["drift"], true);
    assert!(!probe.to_string().contains("SECRET_DESC"));
    assert!(!probe.to_string().contains("/secret/bin"));

    // Explicit `mcp_probe_all` passes `--probe --json`, keeps only allowed `detail` enum, and drops `hint`/unknown details.
    let probe_all =
        extensions::handle(&future_bin, &cfg, &json!({"action": "mcp_probe_all"})).unwrap();
    assert_eq!(probe_all["results"].as_array().unwrap().len(), 2);
    assert_eq!(probe_all["results"][0]["detail"], "bun_unavailable");
    assert!(probe_all["results"][1]["detail"].is_null());
    let probe_all_str = probe_all.to_string();
    assert!(!probe_all_str.contains("RAW_HINT"));
    assert!(!probe_all_str.contains("/Users/secret"));
    assert!(!probe_all_str.contains("/etc/passwd"));
    assert!(!probe_all_str.contains("\"hint\""));

    // Plugin disable succeeds; changed plugin enable maps to sanitized error.
    let off = extensions::handle(
        &future_bin,
        &cfg,
        &json!({"action": "plugin_disable", "name": "calc"}),
    )
    .unwrap();
    assert_eq!(off["enabled"], false);
    let err = extensions::handle(
        &future_bin,
        &cfg,
        &json!({"action": "plugin_enable", "name": "drift"}),
    )
    .unwrap_err();
    assert_eq!(err, "extPluginChanged");

    // 2) Main-era CLI fixture (has `mcp`, lacks `--probe`, `mcp-client`, and `plugin host`).
    let main_bin = dir.path().join("magpie-rust-main");
    std::fs::write(
        &main_bin,
        r#"#!/bin/sh
case "$1 $2 $3" in
  "mcp list ")
    printf 'local\tstdio\tenabled\tcodex\n'
    exit 0
    ;;
  "mcp doctor --help")
    echo "Validate local configuration without starting servers"
    exit 0
    ;;
  "mcp doctor ")
    echo "MCP configuration OK, 1 registered servers"
    exit 0
    ;;
  "plugin routes --json")
    echo '{"routes":[]}'
    exit 0
    ;;
  *)
    echo "error: unexpected argument" >&2
    exit 2
    ;;
esac
"#,
    )
    .unwrap();
    std::fs::set_permissions(&main_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let main_snap = extensions::handle(&main_bin, &cfg, &json!({"action": "snapshot"})).unwrap();
    assert_eq!(main_snap["mcp"]["supported"], true);
    assert_eq!(main_snap["mcp"]["probe_supported"], false);
    assert_eq!(main_snap["mcp"]["mcp_client_supported"], false);
    assert_eq!(main_snap["mcp"]["mcp_add_plugin_supported"], false);
    assert_eq!(main_snap["plugin_host"]["supported"], false);
    assert_eq!(
        extensions::handle(
            &main_bin,
            &cfg,
            &json!({"action": "mcp_probe_server", "name": "local"})
        )
        .unwrap(),
        json!({"supported": false, "results": []})
    );

    // 3) Old CLI fixture returning clap exit 2 for all extension subcommands.
    let old_bin = dir.path().join("magpie-rust-old");
    std::fs::write(
        &old_bin,
        "#!/bin/sh\necho \"error: unrecognized subcommand '$1'\" >&2\nexit 2\n",
    )
    .unwrap();
    std::fs::set_permissions(&old_bin, std::fs::Permissions::from_mode(0o755)).unwrap();

    let old_snap = extensions::handle(&old_bin, &cfg, &json!({"action": "snapshot"})).unwrap();
    assert_eq!(old_snap["mcp"]["supported"], false);
    assert_eq!(old_snap["mcp"]["mcp_client_supported"], false);
    assert_eq!(old_snap["mcp"]["mcp_add_plugin_supported"], false);
    assert_eq!(old_snap["plugin_host"]["supported"], false);
    assert_eq!(old_snap["plugin_routes"]["supported"], false);
    assert_eq!(
        extensions::handle(&old_bin, &cfg, &json!({"action": "mcp_probe_all"})).unwrap(),
        json!({"supported": false, "results": []})
    );
    assert_eq!(
        extensions::handle(
            &old_bin,
            &cfg,
            &json!({"action": "mcp_enable", "name": "local"})
        )
        .unwrap_err(),
        "extUnsupported"
    );
}

#[cfg(unix)]
#[test]
fn provider_create_never_passes_api_key_in_argv() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("magpie-rust.env");
    let argv_log = dir.path().join("argv.log");
    let stdin_log = dir.path().join("stdin.log");
    let fake_bin = dir.path().join("magpie-rust-fake");
    let secret = "sk-argv-leak-canary-987654";

    std::fs::write(
        &fake_bin,
        format!(
            r#"#!/bin/sh
printf '%s\n' "$*" >> {argv}
if [ "$1" = "provider" ] && [ "$2" = "editor" ]; then
  body=$(cat)
  printf '%s\n' "$body" >> {stdin}
  case "$body" in
    *'"action":"create"'*)
      echo '{{"ok":true,"name":"ds-canary","created":true,"restart":false}}'
      exit 0
      ;;
  esac
fi
echo "unexpected invocation: $*" >&2
exit 2
"#,
            argv = argv_log.display(),
            stdin = stdin_log.display(),
        ),
    )
    .unwrap();
    std::fs::set_permissions(&fake_bin, std::fs::Permissions::from_mode(0o755)).unwrap();

    let out = gateway::provider_editor(
        &fake_bin,
        &cfg,
        &json!({
            "action": "create",
            "preset": "deepseek",
            "name": "ds-canary",
            "api_key": secret,
        }),
    )
    .unwrap();
    assert_eq!(out["ok"], true);
    assert_eq!(out["name"], "ds-canary");

    let argv_lines: Vec<String> = std::fs::read_to_string(&argv_log)
        .unwrap()
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(
        argv_lines,
        vec!["provider editor".to_owned()],
        "atomic create must invoke exactly one `provider editor` subprocess (never add/update/remove): {argv_lines:?}"
    );
    let argv_contents = argv_lines.join("\n");
    assert!(
        !argv_contents.contains(secret),
        "secret API key leaked into argv: {argv_contents}"
    );
    assert!(
        !argv_contents.contains("--api-key"),
        "inline --api-key flag must not appear in argv: {argv_contents}"
    );

    let stdin_contents = std::fs::read_to_string(&stdin_log).unwrap();
    assert!(
        stdin_contents.contains("\"action\":\"create\"") && stdin_contents.contains(secret),
        "inline API key must be delivered over single atomic stdin JSON create: {stdin_contents}"
    );
}

#[test]
fn provider_create_atomic_fault_regressions_against_real_cli() {
    let Some(binary) = binary() else { return };
    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("magpie-rust.env");
    let secret = "sk-real-cli-inline-key-42";

    // 1) Normal atomic create persists record + key (0600 on Unix) and read never echoes secret.
    let created = gateway::provider_editor(
        &binary,
        &cfg,
        &json!({
            "action": "create",
            "preset": "deepseek",
            "name": "ds-inline",
            "api_key": secret,
            "models": ["deepseek-v4"],
        }),
    )
    .unwrap();
    assert_eq!(created["ok"], true);
    assert_eq!(created["name"], "ds-inline");

    let read = gateway::provider_editor(
        &binary,
        &cfg,
        &json!({
            "action": "read",
            "name": "ds-inline",
        }),
    )
    .unwrap();
    assert_eq!(read["name"], "ds-inline");
    assert_eq!(read["uses_env"], false);
    assert!(!read.to_string().contains(secret));

    let registry_path = dir.path().join("magpie.json");
    let registry_before = std::fs::read_to_string(&registry_path).unwrap();
    assert!(
        registry_before.contains(secret),
        "expected inline API key persisted to magpie.json via atomic stdin create"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&registry_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "magpie.json must be 0600");
    }

    // 2) Duplicate existing provider name MUST fail with providerExists AND preserve original untouched.
    let dup_err = gateway::provider_editor(
        &binary,
        &cfg,
        &json!({
            "action": "create",
            "preset": "openai",
            "name": "ds-inline",
            "api_key": "sk-duplicate-overwrite-attempt",
        }),
    )
    .unwrap_err();
    assert_eq!(dup_err, "providerExists");
    let registry_after_dup = std::fs::read_to_string(&registry_path).unwrap();
    assert_eq!(
        registry_after_dup, registry_before,
        "duplicate create must keep original provider config and key 100% intact"
    );

    // 3) Invalid request before write leaves 0 partial records.
    let bad_err = gateway::provider_editor(
        &binary,
        &cfg,
        &json!({
            "action": "create",
            "name": "half-baked",
            "base_url": "file:///etc/passwd",
            "api_key": "sk-never-written",
        }),
    )
    .unwrap_err();
    assert_eq!(bad_err, "providerInvalid");
    let registry_after_bad = std::fs::read_to_string(&registry_path).unwrap();
    assert!(!registry_after_bad.contains("half-baked"));
    assert_eq!(registry_after_bad, registry_before);

    // 4) Read-only directory write failure leaves 0 partial files.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let ro_dir = dir.path().join("readonly-dir");
        std::fs::create_dir(&ro_dir).unwrap();
        let ro_cfg = ro_dir.join("magpie-rust.env");
        std::fs::set_permissions(&ro_dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let ro_err = gateway::provider_editor(
            &binary,
            &ro_cfg,
            &json!({
                "action": "create",
                "preset": "deepseek",
                "name": "ro-ds",
                "api_key": "sk-ro-fail",
            }),
        )
        .unwrap_err();
        std::fs::set_permissions(&ro_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(ro_err, "providerWriteError");
        assert!(!ro_dir.join("magpie.json").exists());
    }

    // 5) Malformed IPC types and >64 models are rejected with providerInvalid and ZERO disk writes.
    let neg_dir = tempfile::tempdir().unwrap();
    let neg_cfg = neg_dir.path().join("magpie-rust.env");
    let neg_reg = neg_dir.path().join("magpie.json");

    let bad_key_type = gateway::provider_editor(
        &binary,
        &neg_cfg,
        &json!({
            "action": "create",
            "preset": "deepseek",
            "name": "bad-key-num",
            "api_key": 123,
        }),
    )
    .unwrap_err();
    assert_eq!(bad_key_type, "providerInvalid");
    assert!(
        !neg_reg.exists(),
        "api_key: 123 must produce zero disk writes"
    );

    let bad_env_type = gateway::provider_editor(
        &binary,
        &neg_cfg,
        &json!({
            "action": "create",
            "preset": "deepseek",
            "name": "bad-env-bool",
            "api_key_env": true,
        }),
    )
    .unwrap_err();
    assert_eq!(bad_env_type, "providerInvalid");
    assert!(
        !neg_reg.exists(),
        "api_key_env: true must produce zero disk writes"
    );

    let models_65: Vec<String> = (0..65).map(|i| format!("m-{i}")).collect();
    let too_many_models = gateway::provider_editor(
        &binary,
        &neg_cfg,
        &json!({
            "action": "create",
            "preset": "deepseek",
            "name": "too-many-models",
            "api_key": "sk-valid-key",
            "models": models_65,
        }),
    )
    .unwrap_err();
    assert_eq!(too_many_models, "providerInvalid");
    assert!(
        !neg_reg.exists(),
        "65 models must be rejected with zero disk writes"
    );

    let bad_model_elem = gateway::provider_editor(
        &binary,
        &neg_cfg,
        &json!({
            "action": "create",
            "preset": "deepseek",
            "name": "bad-model-elem",
            "api_key": "sk-valid-key",
            "models": ["deepseek-v4", 42],
        }),
    )
    .unwrap_err();
    assert_eq!(bad_model_elem, "providerInvalid");
    assert!(
        !neg_reg.exists(),
        "non-string model element must produce zero disk writes"
    );

    let bad_models_type = gateway::provider_editor(
        &binary,
        &neg_cfg,
        &json!({
            "action": "create",
            "preset": "deepseek",
            "name": "bad-models-str",
            "api_key": "sk-valid-key",
            "models": "deepseek-v4",
        }),
    )
    .unwrap_err();
    assert_eq!(bad_models_type, "providerInvalid");
    assert!(
        !neg_reg.exists(),
        "non-array models must produce zero disk writes"
    );

    // 6) 1 MiB valid JSON `create` returns providerInvalid (never BrokenPipe/providerUnavailable) with zero disk writes.
    let huge_key = format!("sk-{}", "a".repeat(1024 * 1024));
    let huge_create = gateway::provider_editor(
        &binary,
        &neg_cfg,
        &json!({
            "action": "create",
            "preset": "deepseek",
            "name": "huge-payload",
            "api_key": huge_key,
        }),
    )
    .unwrap_err();
    assert_eq!(huge_create, "providerInvalid");
    assert!(
        !neg_reg.exists(),
        "1 MiB create payload must be rejected with zero disk writes"
    );

    // 7) `import_magpie` and `list` reject unknown extra fields with providerInvalid and zero disk writes.
    let bad_import = gateway::provider_editor(
        &binary,
        &neg_cfg,
        &json!({
            "action": "import_magpie",
            "dry_run": true,
            "extra": 1,
        }),
    )
    .unwrap_err();
    assert_eq!(bad_import, "providerInvalid");
    assert!(
        !neg_reg.exists(),
        "import_magpie with extra field must produce zero disk writes"
    );

    let bad_list = gateway::provider_editor(
        &binary,
        &neg_cfg,
        &json!({
            "action": "list",
            "extra": 1,
        }),
    )
    .unwrap_err();
    assert_eq!(bad_list, "providerInvalid");
    assert!(
        !neg_reg.exists(),
        "list with extra field must produce zero disk writes"
    );
}

#[test]
fn bind_nested_models_and_plugin_slots() {
    assert!(gateway::validate_bind_agent("gemini", "plugin/wb/workbuddy/auto").is_err());
    assert!(gateway::validate_bind_agent("gemini", "openrouter/org/model").is_ok());
    for target in [
        "openrouter/anthropic/claude-sonnet-4-6",
        "provider/org/model:variant",
        "plugin/wb/workbuddy/auto",
        "plugin/wb/workbuddy/auto@workbuddy#2",
        "plugin/wb/workbuddy/auto@team",
    ] {
        assert!(
            gateway::validate_bind_agent("claude", target).is_ok(),
            "{target}"
        );
    }
    for target in [
        "--help",
        "provider/../evil",
        "p//x",
        "p/./x",
        "p/-x",
        "p/a b",
        "p/a\n",
        "p/a\0",
        "p/a$",
        "p/a@b",
        "plugin/__proto__/p/m",
        "plugin/constructor/p/m",
        "plugin/prototype/p/m",
        "plugin/wb/workbuddy",
        "plugin/wb/p/m@",
        "plugin/wb/p/m@p#",
        "plugin/wb/p/m@q#2",
        "plugin/wb/p/m@p#x#y",
        "plugin/wb/p/m@constructor",
        "plugin/wb/p/m@p#prototype",
        "plugin/wb/p/m@__proto__",
        &"a".repeat(161),
    ] {
        assert!(
            gateway::validate_bind_agent("codex", target).is_err(),
            "{target}"
        );
    }
}

#[test]
fn desktop_provider_test_ipc_covers_success_failure_no_secret_leak_and_no_argv_leak() {
    let Some(binary) = binary() else { return };
    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("magpie-rust.env");
    let secret = "sk-desktop-probe-secret-never-leak-777";

    // Mock OpenAI chat completions upstream that reads the full HTTP request + Content-Length
    // body before replying (preventing Windows Winsock TCP RST), verifies Authorization,
    // and intentionally reflects the plaintext key in 401/500 error bodies to test redaction.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mock_addr = listener.local_addr().unwrap();
    let mock_url_with_v1 = format!("http://{mock_addr}/v1");
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            thread::spawn(move || {
                let mut stream = stream;
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                let mut header_end = None;
                let mut content_len: usize = 0;
                loop {
                    let n = match stream.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    buf.extend_from_slice(&chunk[..n]);
                    if header_end.is_none()
                        && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                    {
                        let end = pos + 4;
                        header_end = Some(end);
                        let headers = String::from_utf8_lossy(&buf[..end]);
                        for line in headers.lines() {
                            if let Some((k, v)) = line.split_once(':')
                                && k.eq_ignore_ascii_case("content-length")
                            {
                                content_len = v.trim().parse::<usize>().unwrap_or(0);
                            }
                        }
                    }
                    if let Some(end) = header_end
                        && buf.len() >= end + content_len
                    {
                        break;
                    }
                }
                let req = String::from_utf8_lossy(&buf);
                let authorized = req.contains(&format!("Bearer {secret}"));
                let force_500 = req.contains("sk-force-500-reflect-777");
                let (status_line, body) = if authorized {
                    (
                        "HTTP/1.1 200 OK",
                        r#"{"id":"cmpl_1","object":"chat.completion","model":"deepseek-chat","choices":[{"index":0,"message":{"role":"assistant","content":"OK"},"finish_reason":"stop"}],"usage":{"prompt_tokens":5,"completion_tokens":2}}"#.to_owned(),
                    )
                } else if force_500 {
                    (
                        "HTTP/1.1 500 Internal Server Error",
                        r#"{"error":{"message":"Upstream failure for sk-force-500-reflect-777"}}"#
                            .to_owned(),
                    )
                } else {
                    (
                        "HTTP/1.1 401 Unauthorized",
                        format!(
                            r#"{{"error":{{"message":"invalid key sk-wrong-key-999 {secret}"}}}}"#
                        ),
                    )
                };
                let _ = write!(
                    stream,
                    "{status_line}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.flush();
                let _ = stream.shutdown(std::net::Shutdown::Write);
            });
        }
    });

    // Create provider with trailing /v1 -> must be auto-stripped cleanly.
    let created = gateway::provider_editor(
        &binary,
        &cfg,
        &json!({
            "action": "create",
            "preset": "deepseek",
            "name": "ds-live",
            "base_url": mock_url_with_v1,
            "api_key": secret,
        }),
    )
    .unwrap();
    assert_eq!(created["ok"], true);
    let read_back = gateway::provider_editor(
        &binary,
        &cfg,
        &json!({ "action": "read", "name": "ds-live" }),
    )
    .unwrap();
    assert_eq!(read_back["base_url"], format!("http://{mock_addr}"));
    assert_eq!(read_back["models"], json!(["deepseek-chat"]));

    // 1) Success path: returns ok=true, status=200, latency_ms, model, zero secret leak.
    let ok_res =
        gateway::provider_test(&binary, &cfg, &json!({ "name": "ds-live" }), false).unwrap();
    assert_eq!(ok_res["ok"], true, "unexpected ok_res: {ok_res}");
    assert_eq!(ok_res["status"], 200);
    assert_eq!(ok_res["provider"], "ds-live");
    assert_eq!(ok_res["model"], "deepseek-chat");
    assert!(ok_res["latency_ms"].is_u64());
    assert!(ok_res["error"].is_null());
    assert!(!ok_res.to_string().contains(secret));

    // 2) Auth failure path (401): returns ok=false, status=401, redacted error code, zero secret leak.
    gateway::provider_editor(
        &binary,
        &cfg,
        &json!({
            "action": "create",
            "preset": "deepseek",
            "name": "ds-bad",
            "base_url": format!("http://{mock_addr}/v1/"),
            "api_key": "sk-wrong-key-999",
        }),
    )
    .unwrap();
    let fail_res =
        gateway::provider_test(&binary, &cfg, &json!({ "name": "ds-bad" }), false).unwrap();
    assert_eq!(fail_res["ok"], false);
    assert_eq!(fail_res["status"], 401);
    assert_eq!(fail_res["error"], "providerTestAuthError");
    assert!(!fail_res.to_string().contains(secret));
    assert!(!fail_res.to_string().contains("sk-wrong-key-999"));

    // 2b) Upstream HTTP 500 reflecting plaintext key + unset api_key_env both redact cleanly.
    gateway::provider_editor(
        &binary,
        &cfg,
        &json!({
            "action": "create",
            "preset": "deepseek",
            "name": "ds-500",
            "base_url": format!("http://{mock_addr}"),
            "api_key": "sk-force-500-reflect-777",
        }),
    )
    .unwrap();
    let err_500 =
        gateway::provider_test(&binary, &cfg, &json!({ "name": "ds-500" }), false).unwrap();
    assert_eq!(err_500["ok"], false);
    assert_eq!(err_500["status"], 500);
    assert_eq!(err_500["error"], "providerTestHttpError");
    assert!(!err_500.to_string().contains("sk-force-500-reflect-777"));

    gateway::provider_editor(
        &binary,
        &cfg,
        &json!({
            "action": "create",
            "preset": "deepseek",
            "name": "ds-unset-env",
            "base_url": format!("http://{mock_addr}"),
            "api_key_env": "UNSET_DESKTOP_TEST_ENV_VAR",
        }),
    )
    .unwrap();
    let err_env =
        gateway::provider_test(&binary, &cfg, &json!({ "name": "ds-unset-env" }), false).unwrap();
    assert_eq!(err_env["ok"], false);
    assert_eq!(err_env["error"], "providerTestMissingKey");

    // 2c) Online mode (running gateway, Unix-only): unset api_key_env maps identically to providerTestMissingKey.
    #[cfg(unix)]
    {
        let listen = free_port();
        gateway::init(
            &binary,
            &cfg,
            &format!("http://{mock_addr}"),
            &listen,
            "deepseek-chat",
        )
        .unwrap();
        let gw = Gateway::default();
        let st = gw.start(&binary, &cfg);
        assert!(st.running, "gateway failed to start: {st:?}");
        let err_env_online =
            gateway::provider_test(&binary, &cfg, &json!({ "name": "ds-unset-env" }), true)
                .unwrap();
        let _ = gw.stop();
        assert_eq!(err_env_online["ok"], false);
        assert_eq!(
            err_env_online["error"], "providerTestMissingKey",
            "expected online missing env to map to providerTestMissingKey, got: {err_env_online}"
        );
    }

    // 3) Reject secrets or extra fields in provider_test request (zero argv leak).
    let reject_key = gateway::provider_test(
        &binary,
        &cfg,
        &json!({ "name": "ds-live", "api_key": secret }),
        false,
    )
    .unwrap_err();
    assert_eq!(reject_key, "providerInvalid");

    let reject_flag =
        gateway::provider_test(&binary, &cfg, &json!({ "name": "--evil" }), false).unwrap_err();
    assert_eq!(reject_flag, "providerInvalid");

    // 4) Verify argv built by helper never includes any key and matches safe allowlist.
    let (pname, pmodel, argv) = gateway::build_provider_test_args(
        &json!({ "name": "ds-live", "model": "deepseek-chat" }),
        true,
    )
    .unwrap();
    assert_eq!(pname, "ds-live");
    assert_eq!(pmodel.as_deref(), Some("deepseek-chat"));
    assert_eq!(
        argv,
        vec![
            "provider",
            "test",
            "ds-live",
            "--json",
            "--model",
            "deepseek-chat",
            "--online",
        ]
    );
    assert!(!argv.join(" ").contains(secret));

    // 5) Verify fixed Gemini/GLM URLs and 4 domestic presets normalize properly without stripping /v4 or /v1beta/openai.
    assert_eq!(
        gateway::normalize_base_url("https://relay.example.com/v1"),
        "https://relay.example.com"
    );
    assert_eq!(
        gateway::normalize_base_url("https://relay.example.com/openai/v1/"),
        "https://relay.example.com/openai"
    );
    assert_eq!(
        gateway::normalize_base_url("https://generativelanguage.googleapis.com/v1beta/openai"),
        "https://generativelanguage.googleapis.com/v1beta/openai"
    );
    assert_eq!(
        gateway::normalize_base_url("https://open.bigmodel.cn/api/paas/v4"),
        "https://open.bigmodel.cn/api/paas/v4"
    );
    assert_eq!(
        gateway::normalize_base_url("https://ark.cn-beijing.volces.com/api/v3"),
        "https://ark.cn-beijing.volces.com/api/v3"
    );
    for (preset_id, expected_url) in [
        (
            "gemini",
            "https://generativelanguage.googleapis.com/v1beta/openai",
        ),
        ("glm", "https://open.bigmodel.cn/api/paas/v4"),
        ("minimax", "https://api.minimaxi.com"),
        ("qwen", "https://dashscope.aliyuncs.com/compatible-mode"),
        ("siliconflow", "https://api.siliconflow.cn"),
        ("volcengine", "https://ark.cn-beijing.volces.com/api/v3"),
    ] {
        let req = gateway::build_create_provider_request(&json!({
            "action": "create",
            "preset": preset_id,
            "name": preset_id,
            "api_key": "sk-preset-check",
        }))
        .unwrap();
        assert_eq!(req["base_url"], expected_url, "preset={preset_id}");
    }
}

#[cfg(unix)]
#[test]
fn desktop_provider_options_private_login_and_import() {
    use std::os::unix::fs::PermissionsExt;
    let Some(binary) = binary() else {
        return;
    };
    if std::env::var_os("MAGPIE_TEST_BUN").is_none() {
        eprintln!("skipping: set MAGPIE_TEST_BUN and put bun on PATH");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join(".config/magpie-rust/magpie-rust.env");
    std::fs::create_dir_all(config.parent().unwrap()).unwrap();
    let source = dir.path().join("zen");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(
        source.join("package.json"),
        r#"{"name":"zen-free","version":"1.0.0","main":"index.mjs"}"#,
    )
    .unwrap();
    std::fs::write(
        source.join("index.mjs"),
        r#"
    export default ({magpie}) => {
      const good=magpie.option("zen","freeOnly")===true && magpie.option("zen","limit")===5;
      return {auth:{provider:"zen",methods:[{type:"api",label:good?"Zen 免费访问":"missing",
        prompts:[{type:"password",key:"key",message:"API key"}],
        authorize({key}){ if (!good || key!=="public") throw Error(); return {type:"success",key} }
      },...["auto","code","invalid"].map(kind=>({type:"oauth",label:kind,authorize(){
        return {method:kind==="code"?"code":"auto",url:kind==="invalid"?"http://bad.example/":"https://login.example/authorize?state=hidden",
          callback(code){if(kind==="code"&&code!=="one-time")throw Error();return {type:"success",access:"fake-access"}}}
      }}))],import([text]){if(text!=="cookie-private")throw Error();return {type:"success",key:text}}}}
    }"#,
    )
    .unwrap();
    let call = |request| extensions::handle(&binary, &config, &request).unwrap();
    let report = std::process::Command::new(&binary)
        .env_remove("MAGPIE_RUST_HOME")
        .env("MAGPIE_RUST_CONFIG", &config)
        .args(["plugin", "host", "inspect", "--json"])
        .arg(&source)
        .output()
        .unwrap();
    let doc: serde_json::Value = serde_json::from_slice(&report.stdout).unwrap();
    call(json!({"action":"plugin_trust","name":"zen-free","sha256":doc["sha256"],"path":source}));
    call(json!({"action":"plugin_enable","name":"zen-free"}));
    let configure = |options, unset| {
        call(
            json!({"action":"plugin_configure","name":"zen-free","provider":"zen","options":options,"unset":unset}),
        )
    };
    configure(json!({"freeOnly":true,"limit":5}), json!([]));
    let registry = config.with_file_name("plugin-host.json");
    let before = std::fs::read(&registry).unwrap();
    for (provider, options, unset) in [
        ("zen", json!({"color":"\u{1b}[31m"}), json!([])),
        ("zen", json!({"nested":[{"value":["\n"]}]}), json!([])),
        ("zen", json!({"nested":{"bad\u{7f}":true}}), json!([])),
        ("--flag", json!({"limit":5}), json!([])),
        ("zen", json!({"--flag":true}), json!([])),
        ("zen", json!({}), json!(["-flag"])),
    ] {
        let request = json!({"action":"plugin_configure","name":"zen-free","provider":provider,"options":options,"unset":unset});
        assert_eq!(
            extensions::handle(&binary, &config, &request).unwrap_err(),
            "extInvalidRequest"
        );
        assert_eq!(std::fs::read(&registry).unwrap(), before);
    }
    let entry = || {
        let state: serde_json::Value = serde_json::from_slice(
            &std::fs::read(config.with_file_name("plugin-host.json")).unwrap(),
        )
        .unwrap();
        state["zen-free"].clone()
    };
    assert_eq!(
        entry()["provider_options"]["zen"],
        json!({"freeOnly":true,"limit":5})
    );
    assert!(entry()["tool_options"].is_null());
    let methods = call(json!({"action":"plugin_auth_methods","name":"zen-free"}));
    assert_eq!(
        methods["providers"][0]["methods"][0]["label"],
        "Zen 免费访问"
    );
    let shim = dir.path().join("capture");
    std::fs::write(
        &shim,
        format!(
            r#"#!/bin/sh
set -eu
for arg in "$@"; do
  case "$arg" in *public*|*cookie-private*|*wrong-secret*) exit 3;; esac
  file=$arg
done
test "$(ls -ld "$file" | cut -c 1-10)" = "-rw-------"
printf '%s' "$file" > "$0.path"
exec '{}' "$@"
"#,
            binary.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o700)).unwrap();
    for (payload, ok) in [
        (json!({"inputs":{"key":"public"}}), true),
        (json!({"import":"cookie-private"}), true),
        (json!({"inputs":{"key":"wrong-secret"}}), false),
    ] {
        let mut req =
            json!({"action":"plugin_login","name":"zen-free","provider":"zen","method":0});
        req.as_object_mut()
            .unwrap()
            .extend(payload.as_object().unwrap().clone());
        let result = extensions::handle(&shim, &config, &req);
        let file = std::fs::read_to_string(shim.with_extension("path")).unwrap();
        assert!(!std::path::Path::new(&file).exists());
        std::fs::remove_file(shim.with_extension("path")).unwrap();
        if ok {
            assert_eq!(result.unwrap()["logged_in"], true);
            assert_eq!(
                call(json!({"action":"plugin_status","name":"zen-free","provider":"zen"}))["logged_in"],
                true
            );
        } else {
            assert!(result.is_err());
        }
    }
    for method in 1..=3 {
        let request = json!({"action":"plugin_login","name":"zen-free","provider":"zen","method":method,"inputs":{}});
        let mut opened = false;
        let result = extensions::handle_with_auth(&binary, &config, &request, |url, needs_code| {
            opened = true;
            assert_eq!(url.unwrap().host_str(), Some("login.example"));
            assert_eq!(needs_code, method == 2);
            Ok(needs_code.then(|| "one-time".to_owned()))
        });
        assert_eq!(opened, method != 3);
        if method == 3 {
            assert!(result.is_err());
        } else {
            let summary = result.unwrap();
            assert_eq!(summary["logged_in"], true);
            assert!(!summary.to_string().contains("hidden"));
        }
    }
    configure(json!({}), json!(["limit"]));
    assert_eq!(entry()["provider_options"]["zen"], json!({"freeOnly":true}));
    call(json!({"action":"plugin_configure","name":"zen-free","options":{"tool":1}}));
    configure(json!({}), json!(["freeOnly"]));
    assert!(entry()["provider_options"].is_null());
    assert_eq!(entry()["tool_options"], json!({"tool":1}));
    call(json!({"action":"plugin_configure","name":"zen-free","options":{}}));
    assert!(entry()["tool_options"].is_null());
}

#[cfg(unix)]
#[test]
fn desktop_remote_review_and_install_share_cli_and_pin_digest() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let cfg = dir.path().join("magpie-rust.env");
    let shim = dir.path().join("cli");
    let digest = "a".repeat(64);
    std::fs::write(&shim,format!(r#"#!/bin/sh
echo "$*" >> "$0.log"
case "$*" in
 "plugin add --dry-run --json -- "*|"plugin add --json -- "*) echo '{{"source":{{"package":"demo","sha256":"{digest}"}},"compatibility":{{"status":"bun_entry"}}}}' ;;
 "plugin host trust "*) echo '{{}}' ;;
 *) exit 1 ;;
esac"#)).unwrap();
    std::fs::set_permissions(&shim, std::fs::Permissions::from_mode(0o700)).unwrap();
    let url = "https://github.com/owner/repo";
    for (source, expected) in [
        ("zen-free", "zen-free"),
        ("workbuddy", "workbuddy"),
        ("trae", "trae"),
        ("doubao-work", "doubao-work"),
        (
            "github:owner/repo#ref",
            "https://github.com/owner/repo/tree/ref",
        ),
        (
            "github:owner/repo.git#feature/v1",
            "https://github.com/owner/repo/tree/feature/v1",
        ),
        (url, url),
        ("https://github.com/owner/repo/", url),
        ("https://github.com/owner/repo.git", url),
        ("github:owner/repo.git", url),
    ] {
        std::fs::write(shim.with_extension("log"), "").unwrap();
        let preview = extensions::plugin_check(&shim, &cfg, source).unwrap();
        assert_eq!(preview["sha256"], digest);
        extensions::plugin_trust(&shim, &cfg, "demo", &digest, Some(source)).unwrap();
        let log = std::fs::read_to_string(shim.with_extension("log")).unwrap();
        assert!(log.contains(&format!("plugin add --dry-run --json -- {expected}\nplugin add --json -- {expected}\nplugin host trust --json --name=demo --sha256={digest}")));
    }
    assert_eq!(
        extensions::plugin_trust(&shim, &cfg, "demo", &"b".repeat(64), Some("zen-free"))
            .unwrap_err(),
        "extInvalidDigest"
    );
}
