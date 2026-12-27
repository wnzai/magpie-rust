use serde_json::{Value, json};
use std::process::{Command, Stdio};
use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Child,
};

fn cli(home: &TempDir, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    cmd.env_clear()
        .arg("--home")
        .arg(home.path())
        .arg("mcp")
        .args(args);
    // Windows expands %SystemRoot% in registered DLL paths when opening sockets.
    #[cfg(windows)]
    cmd.env(
        "SystemRoot",
        std::env::var_os("SystemRoot").expect("Windows requires SystemRoot for networking"),
    );
    cmd
}

#[test]
fn plugin_shortcut_checks_approval_and_keeps_existing_policy() {
    let home = TempDir::new().unwrap();
    let source = home.path().join("tool.mjs");
    let marker = home.path().join("executed");
    let code = format!(
        "import {{writeFileSync}} from 'node:fs'; writeFileSync({}, 'ran')",
        json!(marker)
    );
    std::fs::write(&source, &code).unwrap();
    let host = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
            .env_clear()
            .arg("--home")
            .arg(home.path())
            .args(["plugin", "host", "--json"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success());
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let add = [
        "add", "math", "--plugin", "calc", "--client", "openwork", "--client", "codex", "--client",
        "openwork",
    ];
    let rejected = |args: &[&str]| assert!(!cli(&home, args).output().unwrap().status.success());
    rejected(&add);
    let path = source.to_str().unwrap();
    let info = host(&["inspect", path]);
    host(&[
        "trust",
        "--name",
        "calc",
        path,
        "--sha256",
        info["sha256"].as_str().unwrap(),
    ]);
    rejected(&add);
    host(&["enable", "--name", "calc"]);
    std::fs::write(&source, "throw Error('drift')").unwrap();
    rejected(&add);
    std::fs::write(&source, &code).unwrap();
    rejected(&["add", "math", "--plugin", "calc"]);
    rejected(&["add", "math", "--plugin", "calc", "--client", "unknown"]);
    rejected(&[
        "add",
        "math",
        "--plugin",
        "calc",
        "--client",
        "openwork",
        "--url",
        "http://127.0.0.1/mcp",
    ]);
    rejected(&[
        "add", "math", "--plugin", "calc", "--client", "openwork", "--", "other",
    ]);
    let dir = home.path().join(".config/magpie-rust");
    let registry = dir.join("mcp.json");
    assert!(!registry.exists());
    let before = std::fs::read(dir.join("plugin-host.json")).unwrap();
    #[cfg(not(unix))]
    let mut register = cli(&home, &add);
    #[cfg(unix)]
    let (mut register, entry) = {
        let link = home.path().join("magpie-rust");
        std::os::unix::fs::symlink(env!("CARGO_BIN_EXE_magpie-rust"), &link).unwrap();
        let mut register = Command::new(&link);
        register
            .env_clear()
            .arg("--home")
            .arg(home.path())
            .arg("mcp")
            .args(add);
        (
            register,
            home.path().canonicalize().unwrap().join("magpie-rust"),
        )
    };
    let out = register.output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let hints = String::from_utf8(out.stdout).unwrap();
    assert!(hints.contains("mcp doctor --probe math --json"));
    assert!(hints.contains("Replace DIR with the original --home directory."));
    assert!(!hints.contains(home.path().to_str().unwrap()));
    let mut previews = hints
        .lines()
        .filter(|line| line.contains("mcp-client preview"));
    for client in ["openwork", "codex"] {
        assert!(
            previews
                .next()
                .unwrap()
                .contains(&format!("mcp-client preview {client} --project ."))
        );
    }
    assert!(previews.next().is_none());
    let config: Value = serde_json::from_slice(&std::fs::read(&registry).unwrap()).unwrap();
    let server = &config["servers"]["math"];
    assert_eq!(server["clients"], json!(["openwork", "codex"]));
    assert_eq!(server["target"]["transport"], "stdio");
    let argv = server["target"]["argv"].as_array().unwrap();
    assert!(std::path::Path::new(argv[0].as_str().unwrap()).is_absolute());
    #[cfg(unix)]
    assert_eq!(argv[0], json!(entry));
    assert_eq!(
        argv[1..],
        json!(["plugin", "host", "mcp", "--name", "calc"])
            .as_array()
            .unwrap()[..]
    );
    assert!(
        cli(
            &home,
            &[
                "policy",
                "math",
                "--client",
                "openwork",
                "--allow",
                "calc_eval",
                "--limit",
                "1"
            ]
        )
        .status()
        .unwrap()
        .success()
    );
    let original = std::fs::read(&registry).unwrap();
    rejected(&add);
    assert_eq!(original, std::fs::read(&registry).unwrap());
    assert_eq!(before, std::fs::read(dir.join("plugin-host.json")).unwrap());
    assert!(!marker.exists());

    let probe = |expected: &str| {
        for strict in [false, true] {
            let mut command = cli(&home, &["doctor", "--probe", "math", "--json"]);
            if strict {
                command.arg("--strict");
            }
            let output = command.output().unwrap();
            assert_eq!(output.status.success(), !strict);
            let row: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(row[0]["state"], "error");
            assert_eq!(row[0]["why"], "exited");
            assert_eq!(row[0]["detail"], expected);
            assert!(row[0]["hint"].as_str().is_some_and(|s| !s.is_empty()));
            assert_eq!(row[0]["tools"], 0);
            for stream in [&output.stdout, &output.stderr] {
                let text = String::from_utf8_lossy(stream);
                assert!(!text.contains(path) && !text.contains("writeFileSync"));
            }
        }
    };
    probe("bun_unavailable");
    std::fs::write(&source, "throw Error('drift')").unwrap();
    probe("plugin_changed");
    std::fs::write(&source, &code).unwrap();
    host(&["disable", "--name", "calc"]);
    probe("plugin_disabled");
    host(&["uninstall", "--name", "calc"]);
    probe("plugin_unregistered");
    assert!(!marker.exists());
}

#[cfg(unix)]
#[test]
fn plugin_diagnostics_require_the_current_executable_and_standard_arguments() {
    use std::os::unix::fs::PermissionsExt;
    let home = TempDir::new().unwrap();
    let fake = home.path().join("magpie-rust");
    std::fs::write(
        &fake,
        "#!/bin/sh\necho 'local plugin disabled, private stderr' >&2\nexit 1\n",
    )
    .unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o700)).unwrap();
    let binary = env!("CARGO_BIN_EXE_magpie-rust");
    for (name, exe) in [("foreign", fake.to_str().unwrap()), ("local", binary)] {
        assert!(
            cli(
                &home,
                &[
                    "add",
                    name,
                    "--",
                    exe,
                    "plugin",
                    "host",
                    "mcp",
                    "--name=calc",
                    "--timeout",
                    "1"
                ]
            )
            .status()
            .unwrap()
            .success()
        );
    }
    assert!(
        cli(
            &home,
            &[
                "add",
                "invalid",
                "--",
                binary,
                "plugin",
                "host",
                "mcp",
                "--name",
                "calc",
                "--invalid"
            ]
        )
        .status()
        .unwrap()
        .success()
    );
    let output = cli(&home, &["doctor", "--probe", "--json", "--strict"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    let rows: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 3);
    for row in &rows.as_array().unwrap()[..2] {
        assert_eq!(row["why"], "exited");
        assert!(row["detail"].is_null() && row["hint"].is_null());
    }
    assert_eq!(rows[2]["detail"], "plugin_unregistered");
    for stream in [&output.stdout, &output.stderr] {
        assert!(!String::from_utf8_lossy(stream).contains("private stderr"));
    }
}

#[cfg(unix)]
fn run_fixture(script: &str) {
    let home = TempDir::new().unwrap();
    let status = Command::new("python3")
        .env_clear()
        .env("HOME", home.path())
        .env("PATH", std::env::var_os("PATH").unwrap())
        .arg("-B")
        .arg(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests")
                .join(script),
        )
        .arg(env!("CARGO_BIN_EXE_magpie-rust"))
        .status()
        .unwrap();
    assert!(status.success());
}

#[cfg(unix)]
#[test]
fn probe_and_pin_with_mutable_loopback_fixture() {
    run_fixture("mcp_pin.py");
}

#[cfg(unix)]
#[test]
fn authenticated_hub_sharing_and_lifecycle() {
    run_fixture("mcp_hub.py");
}

#[cfg(unix)]
#[test]
fn on_demand_discovery_and_native_calls() {
    run_fixture("mcp_demand.py");
}

#[cfg(windows)]
#[test]
fn isolated_commands_preserve_only_windows_socket_environment() {
    let home = TempDir::new().unwrap();
    let root = std::env::var_os("SystemRoot").unwrap();
    for args in [&["doctor"][..], &["serve", "--client", "codex"]] {
        let command = cli(&home, args);
        let mut env = command.get_envs();
        assert_eq!(
            env.next(),
            Some((std::ffi::OsStr::new("SystemRoot"), Some(root.as_os_str())))
        );
        assert!(env.next().is_none());
    }
}

#[test]
fn registration_is_isolated_and_serialized() {
    let home = TempDir::new().unwrap();
    let dir = home.path().join(".config/magpie-rust");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("magpie-rust.env"), "invalid model configuration").unwrap();
    let mut children = Vec::new();
    for name in ["a", "b", "c", "d"] {
        children.push(
            cli(
                &home,
                &[
                    "add",
                    name,
                    "--",
                    "fixture",
                    "--home",
                    "backend-home",
                    "--arg",
                    "synthetic-body",
                ],
            )
            .spawn()
            .unwrap(),
        );
    }
    for mut child in children {
        assert!(child.wait().unwrap().success());
    }
    let path = dir.join("mcp.json");
    let imported = TempDir::new().unwrap();
    let foreign = imported.path().join(".config/magpie-rust");
    std::fs::create_dir_all(&foreign).unwrap();
    std::fs::copy(&path, foreign.join("mcp.json")).unwrap();
    assert!(
        !cli(&imported, &["doctor"])
            .output()
            .unwrap()
            .status
            .success()
    );
    let config: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(config["servers"].as_object().unwrap().len(), 4);
    assert_eq!(
        config["servers"]["a"]["target"]["argv"],
        json!([
            "fixture",
            "--home",
            "backend-home",
            "--arg",
            "synthetic-body"
        ])
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
    for args in [
        &["list"][..],
        &["doctor"],
        &["disable", "b"],
        &["enable", "b"],
        &["remove", "b"],
    ] {
        let result = cli(&home, args).output().unwrap();
        assert!(result.status.success());
        assert!(!String::from_utf8_lossy(&result.stdout).contains("synthetic-body"));
    }
    for url in [
        "http://example.org/mcp",
        "https://user:pw@example.org/mcp",
        "https://example.org/?secret",
    ] {
        let result = cli(&home, &["add", "bad", "--url", url]).output().unwrap();
        assert!(!result.status.success());
        assert!(!String::from_utf8_lossy(&result.stderr).contains(url));
    }
    std::fs::write(&path, "invalid fixture").unwrap();
    assert!(
        !cli(&home, &["remove", "a"])
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(std::fs::read_to_string(path).unwrap(), "invalid fixture");
}

fn serve(home: &TempDir) -> Child {
    let mut cmd = tokio::process::Command::from(cli(home, &["serve", "--client", "codex"]));
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap()
}

async fn send(child: &mut Child, message: Value) {
    let mut bytes = serde_json::to_vec(&message).unwrap();
    bytes.push(b'\n');
    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(&bytes)
        .await
        .unwrap();
}

async fn read(child: &mut Child) -> Value {
    let mut line = String::new();
    let mut reader = BufReader::new(child.stdout.as_mut().unwrap());
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        reader.read_line(&mut line),
    )
    .await
    .unwrap()
    .unwrap();
    serde_json::from_str(&line).unwrap()
}

async fn request(child: &mut Child, id: Value, method: &str, params: Value) -> Value {
    send(
        child,
        json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}),
    )
    .await;
    let reply = read(child).await;
    assert_eq!(reply["id"], id);
    reply
}

async fn initialize(child: &mut Child) {
    let init=request(child,json!("init"),"initialize",json!({"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"fixture","version":"1"}})).await;
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
    send(
        child,
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
    )
    .await;
}

#[tokio::test]
async fn routed_local_plugin_uses_the_same_binary_and_home() {
    let Some(bun) = std::env::var_os("MAGPIE_TEST_BUN") else {
        return;
    };
    for mode in [
        "explicit", "default", "xdg", "config", "legacy", "claude", "openwork",
    ] {
        check_routed_plugin(mode, &bun).await;
    }
}

async fn check_routed_plugin(mode: &str, bun: &std::ffi::OsStr) {
    let home = TempDir::new().unwrap();
    let isolated = |args: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        cmd.env_clear().env("HOME", home.path());
        #[cfg(windows)]
        cmd.env("SystemRoot", std::env::var_os("SystemRoot").unwrap());
        match mode {
            "explicit" | "legacy" | "claude" | "openwork" => cmd.arg("--home").arg(home.path()),
            "default" => &mut cmd,
            "xdg" => cmd.env("XDG_CONFIG_HOME", home.path().join("test xdg")),
            "config" => cmd.env(
                "MAGPIE_RUST_CONFIG",
                home.path().join("alt/magpie-rust/test.env"),
            ),
            _ => unreachable!(),
        };
        cmd.args(args);
        cmd
    };
    let source = home.path().join("tool.mjs");
    std::fs::write(
        &source,
        r#"
        export default () => ({tool: {echo: {
            args: {type:"object", properties:{text:{type:"string"}}, required:["text"]},
            execute: ({text}) => text
        }}})
    "#,
    )
    .unwrap();
    let binary = env!("CARGO_BIN_EXE_magpie-rust");
    let plugin = |args: &[&str]| {
        let out = isolated(&["plugin", "host", "--json"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let path = source.to_str().unwrap();
    let inspected = plugin(&["inspect", path]);
    plugin(&[
        "trust",
        "--name",
        "sample",
        path,
        "--sha256",
        inspected["sha256"].as_str().unwrap(),
    ]);
    plugin(&["enable", "--name", "sample"]);
    let project_client = matches!(mode, "claude" | "openwork");
    let client = if project_client { mode } else { "codex" };
    let mut add = if mode == "legacy" {
        isolated(&[
            "mcp", "add", "local", "--client", "codex", "--", binary, "plugin", "host", "mcp",
            "--name", "sample",
        ])
    } else {
        isolated(&[
            "mcp", "add", "local", "--plugin", "sample", "--client", client,
        ])
    };
    assert!(add.status().unwrap().success());
    // Follow the project file as a client would. Building a fresh serve
    // command here would hide a mismatch in the client name or --home.
    let project = home.path().join("demo project");
    let (file, key) = if mode == "openwork" {
        ("opencode.jsonc", "mcp")
    } else {
        (".mcp.json", "mcpServers")
    };
    let config = project.join(file);
    let original =
        format!("{{\r\n  \"{key}\": {{\"existing\": {{\"command\":\"fixture\"}}}}\r\n}}\r\n");
    let bind = |action| {
        let out = isolated(&["mcp-client", action, client, "--project"])
            .arg(&project)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    let mut cmd = if project_client {
        std::fs::create_dir(&project).unwrap();
        std::fs::write(&config, &original).unwrap();
        bind("preview");
        assert_eq!(std::fs::read_to_string(&config).unwrap(), original);
        bind("connect");
        let data: Value = serde_json::from_slice(&std::fs::read(&config).unwrap()).unwrap();
        let entry = &data[key]["magpie-rust"];
        let argv = if mode == "openwork" {
            serde_json::from_value::<Vec<String>>(entry["command"].clone()).unwrap()
        } else {
            let mut args = vec![entry["command"].as_str().unwrap().to_owned()];
            args.extend(serde_json::from_value::<Vec<String>>(entry["args"].clone()).unwrap());
            args
        };
        assert_eq!(
            std::fs::canonicalize(&argv[0]).unwrap(),
            std::fs::canonicalize(binary).unwrap()
        );
        let mut cmd = tokio::process::Command::new(&argv[0]);
        cmd.env_clear().current_dir(&project).args(&argv[1..]);
        #[cfg(windows)]
        cmd.env("SystemRoot", std::env::var_os("SystemRoot").unwrap());
        cmd
    } else {
        tokio::process::Command::from(isolated(&["mcp", "serve", "--client", client]))
    };
    let mut child = cmd
        .env("PATH", std::path::Path::new(bun).parent().unwrap())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    initialize(&mut child).await;
    let list = request(&mut child, json!(1), "tools/list", json!({})).await;
    assert_eq!(list["result"]["tools"][0]["name"], "local__sample_echo");
    let call = json!({"name":"local__sample_echo","arguments":{"text":"hello"}});
    let result = request(&mut child, json!(2), "tools/call", call.clone()).await;
    assert_eq!(result["result"]["content"][0]["text"], "hello");
    plugin(&["disable", "--name", "sample"]);
    let denied = request(&mut child, json!(3), "tools/call", call.clone()).await;
    assert_eq!(denied["result"]["isError"], true);
    plugin(&["enable", "--name", "sample"]);
    let stale = request(&mut child, json!(4), "tools/call", call).await;
    assert_eq!(stale["result"]["isError"], true);
    assert!(
        stale["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("restart the host")
    );
    assert!(child.wait().await.unwrap().success());
    if project_client {
        bind("disconnect");
        assert_eq!(std::fs::read_to_string(&config).unwrap(), original);
    }
}

#[tokio::test]
async fn empty_server_needs_no_model() {
    let home = TempDir::new().unwrap();
    let mut child = serve(&home);
    assert_eq!(
        request(&mut child, json!(1), "tools/list", json!({})).await["error"]["code"],
        -32002
    );
    initialize(&mut child).await;
    assert_eq!(
        request(&mut child, json!(2), "tools/list", json!({})).await["result"],
        json!({"tools":[]})
    );
    assert_eq!(
        request(&mut child, json!(3), "ping", json!({})).await["result"],
        json!({})
    );
    assert!(child.wait().await.unwrap().success());
}

#[tokio::test]
async fn http_session_pagination_and_recovery() {
    use axum::{
        Router,
        body::{Body, to_bytes},
        extract::Request,
        http::{StatusCode, header},
        response::IntoResponse,
        routing::any,
    };
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let home = TempDir::new().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let sessions = Arc::new(AtomicUsize::new(0));
    let seen = sessions.clone();
    let app=Router::new().route("/mcp",any(move |request:Request|{
        let seen=seen.clone();
        async move {
            let (parts,body)=request.into_parts();
            let current=seen.load(Ordering::SeqCst);
            let headers=parts.headers;
            if parts.method=="DELETE" {
                assert_eq!(headers["mcp-session-id"],current.to_string());
                seen.fetch_add(1,Ordering::SeqCst);
                return StatusCode::OK.into_response();
            }
            let msg:Value=serde_json::from_slice(&to_bytes(body,65536).await.unwrap()).unwrap();
            let id=&msg["id"];
            if msg["method"]=="initialize" {
                let n=seen.fetch_add(1,Ordering::SeqCst)+1;
                let body=json!({"jsonrpc":"2.0","id":id,"result":{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"test","version":"1"}}});
                return ([("mcp-session-id",n.to_string()),("content-type","application/json".into())],body.to_string()).into_response();
            }
            assert_eq!(headers["mcp-session-id"],current.to_string());
            assert_eq!(headers["mcp-protocol-version"],"2025-06-18");
            if msg["method"]=="notifications/initialized" {return StatusCode::ACCEPTED.into_response();}
            if msg["method"]=="tools/call" {
                if current==1{return StatusCode::NOT_FOUND.into_response();}
                let reply=json!({"jsonrpc":"2.0","id":id,"result":{"content":[],"structuredContent":{"ok":true}}});
                return axum::Json(reply).into_response();
            }
            let cursor=msg["params"]["cursor"].as_str();
            let range=if cursor.is_none(){0..60}else{assert_eq!(cursor,Some("second"));60..101};
            let tools:Vec<_>=range.map(|i|json!({"name":format!("item{i}"),"inputSchema":{"type":"object"}})).collect();
            let mut result=json!({"tools":tools});
            if cursor.is_none(){result["nextCursor"]=json!("second");}
            let reply=json!({"jsonrpc":"2.0","id":id,"result":result});
            let stream=format!(": keepalive\r\n\r\nevent: message\r\ndata: {reply}\r\n\r\n");
            ([(header::CONTENT_TYPE,"text/event-stream")],Body::from(stream)).into_response()
        }
    }));
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let url = format!("http://{address}/mcp");
    assert!(
        cli(&home, &["add", "one", "--url", &url, "--client", "codex"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        cli(
            &home,
            &["add", "hidden", "--url", &url, "--client", "claude"]
        )
        .status()
        .unwrap()
        .success()
    );
    let mut child = serve(&home);
    initialize(&mut child).await;
    assert_eq!(sessions.load(Ordering::SeqCst), 0);
    let first = request(&mut child, json!(1), "tools/list", json!({})).await;
    assert_eq!(first["result"]["tools"].as_array().unwrap().len(), 100);
    let cursor = &first["result"]["nextCursor"];
    let second = request(&mut child, json!(2), "tools/list", json!({"cursor":cursor})).await;
    assert_eq!(second["result"]["tools"][0]["name"], "one__item100");
    assert_eq!(sessions.load(Ordering::SeqCst), 1);
    let call = json!({"name":"one__item0","arguments":{}});
    assert!(
        request(&mut child, json!(3), "tools/call", call.clone())
            .await
            .get("error")
            .is_some()
    );
    assert_eq!(sessions.load(Ordering::SeqCst), 1);
    assert_eq!(
        request(&mut child, json!(4), "tools/call", call.clone()).await["result"]["structuredContent"]
            ["ok"],
        true
    );
    assert!(
        request(
            &mut child,
            json!(5),
            "tools/call",
            json!({"name":"hidden__item0"})
        )
        .await
        .get("error")
        .is_some()
    );
    assert!(cli(&home, &["disable", "one"]).status().unwrap().success());
    assert!(
        request(&mut child, json!(6), "tools/call", call)
            .await
            .get("error")
            .is_some()
    );
    assert!(child.wait().await.unwrap().success());
    assert_eq!(sessions.load(Ordering::SeqCst), 3);
    task.abort();
}

#[cfg(unix)]
#[tokio::test]
async fn stdio_cancel_timeout_and_restart() {
    use std::time::Duration;
    async fn wait_for(path: &std::path::Path) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while !path.exists() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }
    let home = TempDir::new().unwrap();
    let marker = home.path().join("running");
    let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/mcp_stdio.py");
    assert!(
        cli(
            &home,
            &[
                "add",
                "local",
                "--timeout",
                "1",
                "--",
                "python3",
                fixture,
                "--home",
                marker.to_str().unwrap()
            ]
        )
        .status()
        .unwrap()
        .success()
    );
    assert!(
        cli(
            &home,
            &[
                "policy", "local", "--client", "codex", "--allow", "hang", "--allow", "status",
                "--allow", "exit"
            ]
        )
        .status()
        .unwrap()
        .success()
    );
    let probe = cli(&home, &["doctor", "--probe", "local", "--json"])
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("MCP_TEST_SECRET", "synthetic")
        .output()
        .unwrap();
    assert!(probe.status.success() && probe.stderr.is_empty());
    let row: Value = serde_json::from_slice(&probe.stdout).unwrap();
    assert_eq!(row[0]["protocol"], "2024-11-05");
    assert_eq!(row[0]["clients"]["codex"], 3);
    assert_eq!(row[0]["tools"], 4);
    let mut command = cli(&home, &["serve", "--client", "codex"]);
    command
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("MCP_TEST_SECRET", "synthetic");
    let mut child = tokio::process::Command::from(command)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    initialize(&mut child).await;
    let tools = request(&mut child, json!(1), "tools/list", json!({})).await;
    assert_eq!(tools["result"]["tools"].as_array().unwrap().len(), 3);
    assert!(
        request(
            &mut child,
            json!(2),
            "tools/call",
            json!({"name":"local__hidden"})
        )
        .await
        .get("error")
        .is_some()
    );
    let hang = json!({"name":"local__hang"});
    send(
        &mut child,
        json!({"jsonrpc":"2.0","id":"cancel-me","method":"tools/call","params":hang}),
    )
    .await;
    wait_for(&marker).await;
    assert_eq!(
        request(&mut child, json!(3), "ping", json!({})).await["result"],
        json!({})
    );
    send(&mut child,json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":"cancel-me"}})).await;
    wait_for(&marker.with_extension("cancelled")).await;
    let timeout = request(&mut child, json!(4), "tools/call", hang).await;
    assert_eq!(timeout["error"]["message"], "MCP request timed out");
    let status = json!({"name":"local__status"});
    let reply = request(&mut child, json!(5), "tools/call", status.clone()).await;
    let data = &reply["result"]["structuredContent"];
    assert_eq!(data["cancelled"].as_array().unwrap().len(), 2);
    assert_eq!(data["argv"], json!(["--home", marker]));
    let pid = data["pid"].as_u64().unwrap();
    assert!(
        request(
            &mut child,
            json!(6),
            "tools/call",
            json!({"name":"local__exit"})
        )
        .await
        .get("error")
        .is_some()
    );
    let next = request(&mut child, json!(7), "tools/call", status).await;
    assert_ne!(
        next["result"]["structuredContent"]["pid"].as_u64().unwrap(),
        pid
    );
    let output = child.wait_with_output().await.unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
}

#[tokio::test]
async fn http_rejects_redirects_and_keeps_tokens_out_of_diagnostics() {
    use axum::{Router, extract::Request, response::Redirect, routing::post};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let home = TempDir::new().unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let seen = Arc::new(AtomicUsize::new(0));
    let hits = seen.clone();
    let app = Router::new()
        .route(
            "/mcp",
            post(move |request: Request| {
                let hits = hits.clone();
                async move {
                    assert_eq!(request.headers()["authorization"], "Bearer test-token");
                    hits.fetch_add(1, Ordering::SeqCst);
                    Redirect::temporary("/other")
                }
            }),
        )
        .route(
            "/other",
            post({
                let seen = seen.clone();
                move || async move {
                    seen.fetch_add(100, Ordering::SeqCst);
                }
            }),
        );
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let url = format!("http://{address}/mcp");
    assert!(
        cli(
            &home,
            &["add", "one", "--url", &url, "--bearer-env", "MCP_TOKEN"]
        )
        .status()
        .unwrap()
        .success()
    );
    let mut command = cli(&home, &["serve", "--client", "codex"]);
    command.env("MCP_TOKEN", "test-token");
    let mut child = tokio::process::Command::from(command)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    initialize(&mut child).await;
    assert_eq!(
        request(&mut child, json!(1), "tools/list", json!({})).await["result"]["tools"],
        json!([])
    );
    let output = child.wait_with_output().await.unwrap();
    assert!(output.status.success());
    assert_eq!(seen.load(Ordering::SeqCst), 1);
    let diagnostics = String::from_utf8(output.stderr).unwrap();
    assert!(!diagnostics.contains("test-token") && !diagnostics.contains(&url));
    task.abort();
}
