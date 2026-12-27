//! Comprehensive integration tests for `magpie-rust mcp-client` integrated with `magpie-rust mcp`.

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    time::Duration,
};

use serde_json::{Value, json};

fn magpie_bin() -> &'static str {
    env!("CARGO_BIN_EXE_magpie-rust")
}

fn is_executable_busy(err: &std::io::Error) -> bool {
    err.kind() == std::io::ErrorKind::ExecutableFileBusy || err.raw_os_error() == Some(26)
}

/// Copies an executable into `dst` atomically via a closed sibling temp file so concurrent
/// `fork()`/`execve()` calls in sibling test threads do not hold a writable fd on `dst`.
fn copy_executable_atomic(src: impl AsRef<Path>, dst: impl AsRef<Path>) {
    let src = src.as_ref();
    let dst = dst.as_ref();
    let parent = dst.parent().expect("destination must have a parent dir");
    let mut tmp = tempfile::NamedTempFile::new_in(parent).expect("create sibling temp executable");
    let mut reader = fs::File::open(src).expect("open source executable");
    std::io::copy(&mut reader, tmp.as_file_mut()).expect("copy executable bytes");
    let perms = fs::metadata(src)
        .expect("stat source executable")
        .permissions();
    tmp.as_file()
        .set_permissions(perms)
        .expect("set executable permissions");
    tmp.as_file().sync_all().expect("sync copied executable");
    tmp.persist(dst).expect("persist copied executable");
}

fn output_retry_etxtbsy(cmd: &mut Command) -> Output {
    let mut attempt = 0usize;
    loop {
        match cmd.output() {
            Ok(out) => return out,
            Err(err) if is_executable_busy(&err) && attempt < 25 => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(err) => panic!("failed to execute command {:?}: {err}", cmd),
        }
    }
}

fn spawn_retry_etxtbsy(cmd: &mut Command) -> Child {
    let mut attempt = 0usize;
    loop {
        match cmd.spawn() {
            Ok(child) => return child,
            Err(err) if is_executable_busy(&err) && attempt < 25 => {
                attempt += 1;
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(err) => panic!("failed to spawn command {:?}: {err}", cmd),
        }
    }
}

fn canon_no_verbatim(path: &Path) -> PathBuf {
    let p = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    #[cfg(windows)]
    {
        if let Some(s) = p.to_str() {
            if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
                return PathBuf::from(format!(r"\\{unc}"));
            }
            if let Some(rest) = s.strip_prefix(r"\\?\") {
                return PathBuf::from(rest);
            }
        }
    }
    p
}

fn run_cli_in(cwd: Option<&Path>, args: &[&str], env_overrides: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(magpie_bin());
    for (k, _) in std::env::vars() {
        if k.starts_with("MAGPIE_RUST_") {
            cmd.env_remove(k);
        }
    }
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    for (k, v) in env_overrides {
        cmd.env(k, v);
    }
    cmd.args(args)
        .output()
        .expect("failed to execute magpie-rust")
}

fn run_cli(args: &[&str], env_overrides: &[(&str, &str)]) -> Output {
    run_cli_in(None, args, env_overrides)
}

fn run_json_in(cwd: Option<&Path>, args: &[&str], env_overrides: &[(&str, &str)]) -> Value {
    let out = run_cli_in(cwd, args, env_overrides);
    assert!(
        out.status.success(),
        "command {:?} failed:\nstdout: {}\nstderr: {}",
        args,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "invalid JSON stdout for {:?}: {e}\nstdout: {}",
            args,
            String::from_utf8_lossy(&out.stdout)
        )
    })
}

fn run_json(args: &[&str], env_overrides: &[(&str, &str)]) -> Value {
    run_json_in(None, args, env_overrides)
}

/// Parses the actual written client configuration file (TOML for Codex, JSON/JSONC for all other
/// clients) and returns the decoded `(command, args)` registered under `magpie-rust`.
fn parse_written_entry(client: &str, raw: &str) -> (String, Vec<String>) {
    let body = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    match client {
        "codex" => {
            let doc: toml_edit::DocumentMut = body.parse().expect("valid Codex TOML");
            let entry = doc["mcp_servers"]["magpie-rust"]
                .as_table()
                .expect("expected [mcp_servers.magpie-rust] table");
            let cmd = entry["command"]
                .as_str()
                .expect("expected string command")
                .to_owned();
            let args = entry["args"]
                .as_array()
                .expect("expected array args")
                .iter()
                .map(|v| v.as_str().expect("expected string arg").to_owned())
                .collect();
            (cmd, args)
        }
        "openwork" => {
            let val: Value = serde_json::from_str(body).expect("valid OpenWork JSON");
            let entry = &val["mcp"]["magpie-rust"];
            assert_eq!(entry["type"], "local");
            let parts: Vec<String> = entry["command"]
                .as_array()
                .expect("expected command array")
                .iter()
                .map(|v| v.as_str().expect("expected string command part").to_owned())
                .collect();
            (parts[0].clone(), parts[1..].to_vec())
        }
        "opencode" => {
            let val: Value = serde_json::from_str(body).expect("valid OpenCode JSON");
            let entry = &val["mcp"]["servers"]["magpie-rust"];
            assert_eq!(entry["type"], "local");
            let parts: Vec<String> = entry["command"]
                .as_array()
                .expect("expected command array")
                .iter()
                .map(|v| v.as_str().expect("expected string command part").to_owned())
                .collect();
            (parts[0].clone(), parts[1..].to_vec())
        }
        "claude" | "gemini" | "cursor" => {
            let val: Value = serde_json::from_str(body).expect("valid standard MCP JSON");
            let entry = &val["mcpServers"]["magpie-rust"];
            let cmd = entry["command"]
                .as_str()
                .expect("expected string command")
                .to_owned();
            let args = entry["args"]
                .as_array()
                .expect("expected array args")
                .iter()
                .map(|v| v.as_str().expect("expected string arg").to_owned())
                .collect();
            (cmd, args)
        }
        other => panic!("unexpected client: {other}"),
    }
}

/// Writes a harmless local stdio MCP backend (exposing `echo` and `hidden` tools) for real
/// end-to-end `magpie-rust mcp add` + `magpie-rust mcp serve` routing tests.
#[cfg(unix)]
fn create_echo_mcp_backend(dir: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir_all(dir).unwrap();
    let script_path = dir.join("echo_backend.py");
    let script = r#"#!/usr/bin/env python3
import json
import sys

prefix = sys.argv[1] if len(sys.argv) > 1 else "backend"

for raw in sys.stdin:
    line = raw.strip()
    if not line:
        continue
    msg = json.loads(line)
    req_id = msg.get("id")
    method = msg.get("method", "")
    if req_id is None:
        continue
    if method == "initialize":
        resp = {
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "protocolVersion": msg.get("params", {}).get("protocolVersion", "2025-11-25"),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": f"echo-{prefix}", "version": "1.0.0"},
            },
        }
    elif method == "tools/list":
        resp = {
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "tools": [
                    {
                        "name": "echo",
                        "description": f"Echo from {prefix}",
                        "inputSchema": {
                            "type": "object",
                            "properties": {"text": {"type": "string"}},
                        },
                    },
                    {
                        "name": "hidden",
                        "description": f"Hidden tool from {prefix}",
                        "inputSchema": {"type": "object", "properties": {}},
                    },
                ]
            },
        }
    elif method == "tools/call":
        name = msg.get("params", {}).get("name", "")
        text = msg.get("params", {}).get("arguments", {}).get("text", "")
        resp = {
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "content": [{"type": "text", "text": f"{prefix}:{name}:{text}"}],
            },
        }
    else:
        resp = {
            "jsonrpc": "2.0",
            "id": req_id,
            "error": {"code": -32601, "message": f"method not found: {method}"},
        }
    sys.stdout.write(json.dumps(resp) + "\n")
    sys.stdout.flush()
"#;
    fs::write(&script_path, script).unwrap();
    fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755)).unwrap();
    script_path
}

#[test]
fn refuses_real_global_write_by_default_and_validates_explicit_binary() {
    let fake_home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let fake_home_str = fake_home.path().to_str().unwrap();
    let project_str = project.path().to_str().unwrap();

    // 1. Default connect without --project / --home / --global MUST refuse.
    let out = run_cli(
        &["mcp-client", "connect", "claude"],
        &[("HOME", fake_home_str)],
    );
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("refusing to modify real global"),
        "stderr was: {stderr}"
    );
    assert!(!fake_home.path().join(".claude.json").exists());

    // 2. Default disconnect without scope MUST refuse.
    let out = run_cli(
        &["mcp-client", "disconnect", "claude"],
        &[("HOME", fake_home_str)],
    );
    assert!(!out.status.success());

    // 3. Mutually exclusive scopes MUST refuse.
    let out = run_cli(
        &[
            "mcp-client",
            "connect",
            "claude",
            "--project",
            project_str,
            "--global",
        ],
        &[("HOME", fake_home_str)],
    );
    assert!(!out.status.success());

    // 4. Non-existent explicit --binary MUST refuse without writing.
    let missing_bin = project.path().join("does-not-exist-binary");
    let out = run_cli(
        &[
            "mcp-client",
            "connect",
            "claude",
            "--project",
            project_str,
            "--binary",
            missing_bin.to_str().unwrap(),
        ],
        &[("HOME", fake_home_str)],
    );
    assert!(!out.status.success());
    assert!(!project.path().join(".mcp.json").exists());

    // 5. Preview succeeds and writes nothing.
    let preview = run_json(
        &[
            "mcp-client",
            "preview",
            "claude",
            "--project",
            project_str,
            "--json",
        ],
        &[("HOME", fake_home_str)],
    );
    assert_eq!(preview["clients"][0]["status"], "added");
    assert!(!project.path().join(".mcp.json").exists());
}

#[cfg(unix)]
#[test]
fn relative_home_and_binary_saved_as_absolute_and_work_across_directories() {
    let base = tempfile::tempdir().unwrap();
    let launch_dir = base.path().join("launch dir");
    let rel_home = launch_dir.join("rel home").join("registry");
    let rel_project = launch_dir.join("rel project");
    let rel_bin_dir = launch_dir.join("rel bin");
    fs::create_dir_all(&rel_home).unwrap();
    fs::create_dir_all(&rel_project).unwrap();
    fs::create_dir_all(&rel_bin_dir).unwrap();

    // Copy the single integrated magpie-rust binary into a relative path with spaces.
    let bin_copy = rel_bin_dir.join("magpie binary");
    copy_executable_atomic(magpie_bin(), &bin_copy);

    // Register a real local MCP backend using the relative --home from launch_dir.
    let backend = create_echo_mcp_backend(&base.path().join("tools"));
    let add_out = run_cli_in(
        Some(&launch_dir),
        &[
            "--home",
            "rel home/registry",
            "mcp",
            "add",
            "alpha",
            "--",
            backend.to_str().unwrap(),
            "alpha",
        ],
        &[],
    );
    assert!(
        add_out.status.success(),
        "mcp add failed: {}",
        String::from_utf8_lossy(&add_out.stderr)
    );

    // Connect using relative --home, relative --project, AND relative --binary.
    let res = run_json_in(
        Some(&launch_dir),
        &[
            "--home",
            "rel home/registry",
            "mcp-client",
            "connect",
            "claude",
            "--project",
            "rel project",
            "--binary",
            "rel bin/magpie binary",
            "--json",
        ],
        &[],
    );
    assert_eq!(res["clients"][0]["status"], "added");

    let mcp_json_path = rel_project.join(".mcp.json");
    let raw = fs::read_to_string(&mcp_json_path).unwrap();
    let (saved_cmd, saved_args) = parse_written_entry("claude", &raw);

    let expected_abs_bin = canon_no_verbatim(&bin_copy).to_str().unwrap().to_owned();
    let expected_abs_home = canon_no_verbatim(&rel_home).to_str().unwrap().to_owned();
    assert!(
        Path::new(&saved_cmd).is_absolute(),
        "saved_cmd: {saved_cmd}"
    );
    assert_eq!(saved_cmd, expected_abs_bin);
    assert_eq!(
        saved_args,
        vec![
            "--home",
            expected_abs_home.as_str(),
            "mcp",
            "serve",
            "--client",
            "claude"
        ]
    );

    // Execute the exact saved (command, args) from a COMPLETELY DIFFERENT working directory
    // (`rel_project`) and verify real MCP routing discovers and invokes `alpha__echo`!
    let mut child_cmd = Command::new(&saved_cmd);
    child_cmd
        .args(&saved_args)
        .current_dir(&rel_project)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = spawn_retry_etxtbsy(&mut child_cmd);

    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    let send_req = |stdin: &mut std::process::ChildStdin,
                    stdout: &mut BufReader<std::process::ChildStdout>,
                    req: Value|
     -> Value {
        writeln!(stdin, "{req}").unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        stdout.read_line(&mut line).unwrap();
        serde_json::from_str(line.trim())
            .unwrap_or_else(|e| panic!("invalid JSON-RPC response: {e}; raw line: {line:?}"))
    };

    let init = send_req(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": "test", "version": "1.0"}}
        }),
    );
    assert!(init.get("result").is_some(), "init: {init}");
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}})
    )
    .unwrap();
    stdin.flush().unwrap();

    let tools = send_req(
        &mut stdin,
        &mut stdout,
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
    );
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"alpha__echo"), "tools: {names:?}");

    let call = send_req(
        &mut stdin,
        &mut stdout,
        json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {"name": "alpha__echo", "arguments": {"text": "跨目录测试"}}
        }),
    );
    assert_eq!(
        call["result"]["content"][0]["text"],
        "alpha:echo:跨目录测试"
    );

    drop(stdin);
    assert!(child.wait().unwrap().success());
}

#[cfg(unix)]
#[test]
fn isolated_home_and_project_reject_escaping_symlinks_on_read_and_write() {
    use std::os::unix::fs::symlink;

    let root = tempfile::tempdir().unwrap();
    let iso_home = root.path().join("iso_home");
    let iso_proj = root.path().join("iso_proj");
    let outside = root.path().join("outside");
    fs::create_dir_all(&iso_home).unwrap();
    fs::create_dir_all(&iso_proj).unwrap();
    fs::create_dir_all(&outside).unwrap();

    // 1. Directory symlink inside --home escaping to `outside`: home/.cursor -> ../outside
    symlink(&outside, iso_home.join(".cursor")).unwrap();
    for action in ["preview", "status", "connect", "disconnect"] {
        let out = run_cli(
            &[
                "--home",
                iso_home.to_str().unwrap(),
                "mcp-client",
                action,
                "cursor",
            ],
            &[],
        );
        assert!(
            !out.status.success(),
            "home/.cursor escape should fail for {action}"
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("outside the isolated home boundary"),
            "{action} stderr: {stderr}"
        );
    }
    assert!(
        !outside.join("mcp.json").exists(),
        "outside/mcp.json must never be created"
    );

    // 2. File symlink inside --home escaping to `outside/claude.json`.
    let outside_claude = outside.join("claude.json");
    let orig_outside = "{\n  \"mcpServers\": {}\n}\n";
    fs::write(&outside_claude, orig_outside).unwrap();
    symlink(&outside_claude, iso_home.join(".claude.json")).unwrap();
    for action in ["preview", "status", "connect", "disconnect"] {
        let out = run_cli(
            &[
                "--home",
                iso_home.to_str().unwrap(),
                "mcp-client",
                action,
                "claude",
            ],
            &[],
        );
        assert!(
            !out.status.success(),
            "home/.claude.json file symlink escape should fail for {action}"
        );
    }
    assert_eq!(fs::read_to_string(&outside_claude).unwrap(), orig_outside);

    // 3. Directory symlink inside --project escaping to `outside`: project/.opencode -> ../outside
    let outside_oc = outside.join("opencode.json");
    fs::write(
        &outside_oc,
        "{\n  \"$schema\": \"https://opencode.ai/config.json\"\n}\n",
    )
    .unwrap();
    symlink(&outside, iso_proj.join(".opencode")).unwrap();
    for action in ["preview", "status", "connect", "disconnect"] {
        let out = run_cli(
            &[
                "mcp-client",
                action,
                "openwork",
                "--project",
                iso_proj.to_str().unwrap(),
            ],
            &[],
        );
        assert!(
            !out.status.success(),
            "project/.opencode escape should fail for {action}"
        );
    }
    assert!(
        !fs::read_to_string(&outside_oc)
            .unwrap()
            .contains("magpie-rust")
    );

    // 4. File symlink inside --project escaping to `outside/proj_mcp.json`.
    let outside_proj_mcp = outside.join("proj_mcp.json");
    fs::write(&outside_proj_mcp, orig_outside).unwrap();
    symlink(&outside_proj_mcp, iso_proj.join(".mcp.json")).unwrap();
    let out = run_cli(
        &[
            "mcp-client",
            "connect",
            "claude",
            "--project",
            iso_proj.to_str().unwrap(),
        ],
        &[],
    );
    assert!(!out.status.success());
    assert_eq!(fs::read_to_string(&outside_proj_mcp).unwrap(), orig_outside);
}

#[test]
fn openwork_rejects_bom_and_nested_servers_and_resolves_workspace_candidates() {
    // 1. UTF-8 BOM in OpenWork workspace config MUST be rejected in connect/disconnect/preview
    //    and NEVER reported as connected in status.
    let bom_ws = tempfile::tempdir().unwrap();
    let bom_ws_str = bom_ws.path().to_str().unwrap();
    let bom_file = bom_ws.path().join("opencode.jsonc");
    fs::write(&bom_file, "\u{feff}{\n}\n").unwrap();

    let out = run_cli(
        &["mcp-client", "connect", "openwork", "--project", bom_ws_str],
        &[],
    );
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("UTF-8 BOM") && stderr.contains("removeprefix"),
        "expected lossless BOM fix guidance, got: {stderr}"
    );

    // Even if a genuinely Magpie-Rust-connected OpenWork file later gets re-saved with a UTF-8 BOM,
    // status MUST NOT false-report connected because upstream OpenWork v0.18.83 rejects BOM as invalid!
    let connected_bom_ws = tempfile::tempdir().unwrap();
    let connected_bom_str = connected_bom_ws.path().to_str().unwrap();
    let connected_bom_file = connected_bom_ws.path().join("opencode.jsonc");
    let conn_ok = run_json(
        &[
            "mcp-client",
            "connect",
            "openwork",
            "--project",
            connected_bom_str,
            "--json",
        ],
        &[],
    );
    assert_eq!(conn_ok["clients"][0]["status"], "added");
    let original_connected = fs::read_to_string(&connected_bom_file).unwrap();
    fs::write(&connected_bom_file, format!("\u{feff}{original_connected}")).unwrap();

    let st = run_json(
        &[
            "mcp-client",
            "status",
            "openwork",
            "--project",
            connected_bom_str,
            "--json",
        ],
        &[],
    );
    assert_eq!(st["clients"][0]["connected"], false);
    assert_eq!(st["clients"][0]["status"], "invalid_config");

    let prev = run_json(
        &[
            "mcp-client",
            "preview",
            "openwork",
            "--project",
            connected_bom_str,
            "--json",
        ],
        &[],
    );
    assert_eq!(prev["clients"][0]["status"], "invalid_config");

    // Strip the 3-byte BOM losslessly -> now status reports connected and disconnect succeeds!
    let stripped = fs::read(&connected_bom_file)
        .unwrap()
        .strip_prefix(b"\xef\xbb\xbf")
        .unwrap()
        .to_vec();
    fs::write(&connected_bom_file, stripped).unwrap();
    let st_ok = run_json(
        &[
            "mcp-client",
            "status",
            "openwork",
            "--project",
            connected_bom_str,
            "--json",
        ],
        &[],
    );
    assert_eq!(st_ok["clients"][0]["connected"], true);
    assert_eq!(st_ok["clients"][0]["status"], "connected");
    let disc_ok = run_json(
        &[
            "mcp-client",
            "disconnect",
            "openwork",
            "--project",
            connected_bom_str,
            "--json",
        ],
        &[],
    );
    assert_eq!(disc_ok["clients"][0]["status"], "removed");

    // 2. OpenWork workspace file containing nested `mcp.servers.existing` (even without magpie-rust)
    //    must be rejected so OpenWork's getMcpConfig does not expose `"servers"` as a server entry.
    let nested_ws = tempfile::tempdir().unwrap();
    fs::write(
        nested_ws.path().join("opencode.jsonc"),
        "{\n  \"mcp\": {\n    \"servers\": {\n      \"existing\": {\n        \"type\": \"local\",\n        \"command\": [\"my-tool\"]\n      }\n    }\n  }\n}\n",
    )
    .unwrap();
    let out = run_cli(
        &[
            "mcp-client",
            "connect",
            "openwork",
            "--project",
            nested_ws.path().to_str().unwrap(),
        ],
        &[],
    );
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("mcp.servers"), "stderr: {stderr}");

    // 3. When .opencode/opencode.json exists (and root files do not), OpenWork edits it
    //    and never modifies .opencode/openwork.json.
    let ws = tempfile::tempdir().unwrap();
    let ws_str = ws.path().to_str().unwrap();
    fs::create_dir_all(ws.path().join(".opencode")).unwrap();
    let nested_oc = ws.path().join(".opencode").join("opencode.json");
    let metadata_ow = ws.path().join(".opencode").join("openwork.json");
    fs::write(
        &nested_oc,
        "{\n  \"$schema\": \"https://opencode.ai/config.json\"\n}\n",
    )
    .unwrap();
    fs::write(&metadata_ow, "{\"version\": 1, \"authorizedRoots\": []}\n").unwrap();

    let res = run_json(
        &[
            "mcp-client",
            "connect",
            "openwork",
            "--project",
            ws_str,
            "--json",
        ],
        &[],
    );
    assert_eq!(
        canon_no_verbatim(Path::new(res["clients"][0]["path"].as_str().unwrap())),
        canon_no_verbatim(&nested_oc)
    );
    assert_eq!(
        fs::read_to_string(&metadata_ow).unwrap(),
        "{\"version\": 1, \"authorizedRoots\": []}\n"
    );

    // 4. OpenWork without --project (only --home) returns a clear limitation error.
    let home = tempfile::tempdir().unwrap();
    let out = run_cli(
        &[
            "--home",
            home.path().to_str().unwrap(),
            "mcp-client",
            "connect",
            "openwork",
        ],
        &[],
    );
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("--project"));

    // 5. `connect all --project <dir>` refuses shared opencode.jsonc collision with zero writes.
    let fresh_proj = tempfile::tempdir().unwrap();
    let out = run_cli(
        &[
            "mcp-client",
            "connect",
            "all",
            "--project",
            fresh_proj.path().to_str().unwrap(),
        ],
        &[],
    );
    assert!(!out.status.success());
    assert!(fs::read_dir(fresh_proj.path()).unwrap().next().is_none());
}

#[test]
fn preserves_trailing_commas_comments_crlf_mode_and_distinguishes_created_files() {
    let project = tempfile::tempdir().unwrap();
    let project_str = project.path().to_str().unwrap();

    // 1. Pre-existing OpenWork opencode.jsonc with CRLF, trailing commas, comments, unknown keys,
    //    and 0o640 permissions (no BOM, valid for upstream OpenWork v0.18.83).
    let ow_path = project.path().join("opencode.jsonc");
    let original_ow = "{\r\n  // workspace header comment\r\n  \"$schema\": \"https://opencode.ai/config.json\",\r\n  \"unknownCustom\": { \"keep\": true },\r\n  \"mcp\": {\r\n    /* user's own MCP server */\r\n    \"own-local\": {\r\n      \"type\": \"local\",\r\n      \"command\": [\"my-mcp\", \"serve\"],\r\n    }, // inline note\r\n  },\r\n}\r\n";
    fs::write(&ow_path, original_ow).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&ow_path, fs::Permissions::from_mode(0o640)).unwrap();
    }

    let res = run_json(
        &[
            "mcp-client",
            "connect",
            "openwork",
            "--project",
            project_str,
            "--json",
        ],
        &[],
    );
    assert_eq!(res["clients"][0]["status"], "added");

    // Immediate disconnect (zero subsequent edits) must restore EXACT original bytes & mode!
    let disc_exact = run_json(
        &[
            "mcp-client",
            "disconnect",
            "openwork",
            "--project",
            project_str,
            "--json",
        ],
        &[],
    );
    assert_eq!(disc_exact["clients"][0]["status"], "removed");
    assert_eq!(disc_exact["clients"][0]["file_removed"], false);
    assert_eq!(fs::read_to_string(&ow_path).unwrap(), original_ow);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&ow_path).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }

    // Re-connect, then simulate subsequent user edits (new key + outer comment + inner comment).
    let home_1 = tempfile::tempdir().unwrap();
    let home_2 = tempfile::tempdir().unwrap();
    let _ = run_json(
        &[
            "--home",
            home_1.path().to_str().unwrap(),
            "mcp-client",
            "connect",
            "openwork",
            "--project",
            project_str,
            "--json",
        ],
        &[],
    );
    let after_connect = fs::read_to_string(&ow_path).unwrap();
    assert!(after_connect.contains("\r\n"));
    assert!(!after_connect.replace("\r\n", "").contains('\n'));
    let with_later_edit = after_connect
        .replace(
            "\"unknownCustom\": { \"keep\": true },",
            "\"unknownCustom\": { \"keep\": true },\r\n  // added after connect\r\n  \"laterUserKey\": \"must-survive\",",
        )
        .replace(
            "\"magpie-rust\": {",
            "\"magpie-rust\": {\r\n      // comment inside managed object",
        );
    fs::write(&ow_path, &with_later_edit).unwrap();

    // Updating --home MUST preserve the inner comment added inside "magpie-rust"!
    let upd = run_json(
        &[
            "--home",
            home_2.path().to_str().unwrap(),
            "mcp-client",
            "connect",
            "openwork",
            "--project",
            project_str,
            "--json",
        ],
        &[],
    );
    assert_eq!(upd["clients"][0]["status"], "updated");
    let after_update = fs::read_to_string(&ow_path).unwrap();
    assert!(
        after_update.contains("// comment inside managed object"),
        "inner JSONC comment lost on --home update:\n{after_update}"
    );

    let disc = run_json(
        &[
            "--home",
            home_2.path().to_str().unwrap(),
            "mcp-client",
            "disconnect",
            "openwork",
            "--project",
            project_str,
            "--json",
        ],
        &[],
    );
    assert_eq!(disc["clients"][0]["status"], "removed");
    assert_eq!(disc["clients"][0]["file_removed"], false);

    let after_disc = fs::read_to_string(&ow_path).unwrap();
    assert!(after_disc.contains("\r\n"));
    assert!(!after_disc.replace("\r\n", "").contains('\n'));
    assert!(after_disc.contains("// workspace header comment"));
    assert!(after_disc.contains("/* user's own MCP server */"));
    assert!(after_disc.contains("// inline note"));
    assert!(after_disc.contains("// added after connect"));
    assert!(after_disc.contains("// comment inside managed object"));
    assert!(after_disc.contains("\"laterUserKey\": \"must-survive\""));
    assert!(after_disc.contains("\"own-local\""));
    assert!(!after_disc.contains("magpie-rust"));

    // 2. Newly created file with NO subsequent user edit -> disconnect removes the file cleanly.
    let claude_path = project.path().join(".mcp.json");
    assert!(!claude_path.exists());
    let c_add = run_json(
        &[
            "mcp-client",
            "connect",
            "claude",
            "--project",
            project_str,
            "--json",
        ],
        &[],
    );
    assert_eq!(c_add["clients"][0]["status"], "added");
    assert!(claude_path.exists());

    let c_disc = run_json(
        &[
            "mcp-client",
            "disconnect",
            "claude",
            "--project",
            project_str,
            "--json",
        ],
        &[],
    );
    assert_eq!(c_disc["clients"][0]["status"], "removed");
    assert_eq!(c_disc["clients"][0]["file_removed"], true);
    assert!(
        !claude_path.exists(),
        "untouched newly created .mcp.json should be removed on disconnect"
    );

    // 3. Newly created file WITH subsequent user edit -> disconnect keeps the file, preserves
    //    user's new field, and keeps empty `mcpServers: {}` valid for Claude Code!
    let _ = run_json(
        &[
            "mcp-client",
            "connect",
            "claude",
            "--project",
            project_str,
            "--json",
        ],
        &[],
    );
    let mut doc: Value = serde_json::from_str(&fs::read_to_string(&claude_path).unwrap()).unwrap();
    doc["teamNote"] = json!("keep-after-disconnect");
    fs::write(&claude_path, serde_json::to_string_pretty(&doc).unwrap()).unwrap();

    let c_disc2 = run_json(
        &[
            "mcp-client",
            "disconnect",
            "claude",
            "--project",
            project_str,
            "--json",
        ],
        &[],
    );
    assert_eq!(c_disc2["clients"][0]["status"], "removed");
    assert_eq!(c_disc2["clients"][0]["file_removed"], false);
    let remaining: Value =
        serde_json::from_str(&fs::read_to_string(&claude_path).unwrap()).unwrap();
    assert_eq!(remaining["teamNote"], "keep-after-disconnect");
    assert_eq!(remaining["mcpServers"], json!({}));
}

#[cfg(unix)]
#[test]
fn batch_all_stages_before_commit_leaving_zero_partial_writes_and_retries_cleanly() {
    use std::os::unix::fs::PermissionsExt;

    let batch = tempfile::tempdir().unwrap();
    let batch_str = batch.path().to_str().unwrap();
    let cursor_dir = batch.path().join(".cursor");
    fs::create_dir_all(&cursor_dir).unwrap();

    // 1. Make `.cursor` read-only -> `connect all` MUST fail in Phase 1 staging with ZERO
    //    files committed to claude/codex/gemini/opencode, structured JSON + recovery commands!
    fs::set_permissions(&cursor_dir, fs::Permissions::from_mode(0o555)).unwrap();
    let fail_connect = run_cli(
        &[
            "--home",
            batch_str,
            "mcp-client",
            "connect",
            "all",
            "--json",
        ],
        &[],
    );
    assert!(!fail_connect.status.success());
    let fail_json: Value = serde_json::from_slice(&fail_connect.stdout).unwrap_or_else(|e| {
        panic!(
            "expected structured JSON failure report on stdout: {e}\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&fail_connect.stdout),
            String::from_utf8_lossy(&fail_connect.stderr),
        )
    });
    assert_eq!(fail_json["phase"], "stage");
    assert_eq!(fail_json["failed_client"], "cursor");
    assert!(
        !fail_json["recovery_commands"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    // Verify ZERO files AND ZERO newly created empty directories were left behind!
    assert!(!batch.path().join(".claude.json").exists());
    assert!(!batch.path().join(".codex").exists());
    assert!(!batch.path().join(".gemini").exists());
    assert!(!batch.path().join(".config").join("opencode").exists());

    // 2. Restore `.cursor` permissions -> retry `connect all` succeeds across all 5 user clients.
    fs::set_permissions(&cursor_dir, fs::Permissions::from_mode(0o755)).unwrap();
    let ok_connect = run_json(
        &[
            "--home",
            batch_str,
            "mcp-client",
            "connect",
            "all",
            "--json",
        ],
        &[],
    );
    for item in ok_connect["clients"].as_array().unwrap() {
        if item["client"] == "openwork" {
            assert_eq!(item["status"], "unsupported_in_scope");
        } else {
            assert_eq!(item["status"], "added", "{item}");
        }
    }

    // 3. Make `.cursor` read-only again -> `disconnect all` MUST fail in Phase 1 staging
    //    leaving ALL 5 clients still connected (zero partial disconnects!).
    fs::set_permissions(&cursor_dir, fs::Permissions::from_mode(0o555)).unwrap();
    let fail_disc = run_cli(
        &[
            "--home",
            batch_str,
            "mcp-client",
            "disconnect",
            "all",
            "--json",
        ],
        &[],
    );
    assert!(!fail_disc.status.success());
    let fail_disc_json: Value = serde_json::from_slice(&fail_disc.stdout).unwrap();
    assert_eq!(fail_disc_json["phase"], "stage");
    assert_eq!(fail_disc_json["failed_client"], "cursor");

    let st_still_connected = run_json(
        &["--home", batch_str, "mcp-client", "status", "all", "--json"],
        &[],
    );
    for item in st_still_connected["clients"].as_array().unwrap() {
        if item["client"] != "openwork" {
            assert_eq!(
                item["connected"], true,
                "should not be partially disconnected: {item}"
            );
        }
    }

    // 4. Restore `.cursor` permissions -> retry `disconnect all` succeeds cleanly across all 5.
    fs::set_permissions(&cursor_dir, fs::Permissions::from_mode(0o755)).unwrap();
    let ok_disc = run_json(
        &[
            "--home",
            batch_str,
            "mcp-client",
            "disconnect",
            "all",
            "--json",
        ],
        &[],
    );
    for item in ok_disc["clients"].as_array().unwrap() {
        if item["client"] == "openwork" {
            assert_eq!(item["status"], "unsupported_in_scope");
        } else {
            assert_eq!(item["status"], "removed", "{item}");
            assert_eq!(item["file_removed"], true, "{item}");
        }
    }
}

#[test]
fn same_name_conflict_different_binary_and_idempotent_repeated_runs() {
    let project = tempfile::tempdir().unwrap();
    let project_str = project.path().to_str().unwrap();

    // 1. Seed a user-owned "magpie-rust" entry in Claude .mcp.json.
    let claude_path = project.path().join(".mcp.json");
    let custom_claude = "{\n  \"mcpServers\": {\n    \"magpie-rust\": {\n      \"command\": \"my-custom-wrapper\",\n      \"args\": [\"serve\"]\n    }\n  }\n}\n";
    fs::write(&claude_path, custom_claude).unwrap();

    assert!(
        !run_cli(
            &["mcp-client", "connect", "claude", "--project", project_str],
            &[],
        )
        .status
        .success()
    );
    assert_eq!(fs::read_to_string(&claude_path).unwrap(), custom_claude);
    assert!(
        !run_cli(
            &[
                "mcp-client",
                "disconnect",
                "claude",
                "--project",
                project_str
            ],
            &[],
        )
        .status
        .success()
    );
    assert_eq!(fs::read_to_string(&claude_path).unwrap(), custom_claude);

    // 2. Seed a DIFFERENT binary path that happens to share the `magpie-rust` basename and
    //    exact `mcp serve --client claude` args -> MUST report `conflict` (NOT connected_outdated),
    //    and neither connect nor disconnect may touch it!
    let spoof_claude = "{\n  \"mcpServers\": {\n    \"magpie-rust\": {\n      \"command\": \"/different/magpie-rust\",\n      \"args\": [\"mcp\", \"serve\", \"--client\", \"claude\"]\n    }\n  }\n}\n";
    fs::write(&claude_path, spoof_claude).unwrap();
    let st = run_json(
        &[
            "mcp-client",
            "status",
            "claude",
            "--project",
            project_str,
            "--json",
        ],
        &[],
    );
    assert_eq!(st["clients"][0]["status"], "conflict");
    assert_eq!(st["clients"][0]["connected"], false);
    assert!(
        !run_cli(
            &[
                "mcp-client",
                "disconnect",
                "claude",
                "--project",
                project_str
            ],
            &[],
        )
        .status
        .success()
    );
    assert_eq!(fs::read_to_string(&claude_path).unwrap(), spoof_claude);

    // 3. Codex, Gemini, Cursor, OpenCode: connect twice (idempotent), update --home A -> B
    //    with decoded item-by-item equality checks, verify no auto-approve, and disconnect.
    let home_a = tempfile::tempdir().unwrap();
    let home_b = tempfile::tempdir().unwrap();
    let home_a_abs = canon_no_verbatim(home_a.path());
    let home_b_abs = canon_no_verbatim(home_b.path());
    let home_a_str = home_a_abs.to_str().unwrap();
    let home_b_str = home_b_abs.to_str().unwrap();

    for client in ["codex", "gemini", "cursor", "opencode"] {
        let first = run_json(
            &[
                "--home",
                home_a.path().to_str().unwrap(),
                "mcp-client",
                "connect",
                client,
                "--project",
                project_str,
                "--json",
            ],
            &[],
        );
        assert_eq!(first["clients"][0]["status"], "added", "{client}");
        let expected_bin = first["clients"][0]["command"].as_str().unwrap().to_owned();
        let written_path = PathBuf::from(first["clients"][0]["path"].as_str().unwrap());
        let first_bytes = fs::read(&written_path).unwrap();
        let (first_cmd, first_args) =
            parse_written_entry(client, &String::from_utf8(first_bytes.clone()).unwrap());
        assert_eq!(first_cmd, expected_bin, "{client}");
        assert_eq!(
            first_args,
            vec!["--home", home_a_str, "mcp", "serve", "--client", client],
            "{client}"
        );

        let second = run_json(
            &[
                "--home",
                home_a.path().to_str().unwrap(),
                "mcp-client",
                "connect",
                client,
                "--project",
                project_str,
                "--json",
            ],
            &[],
        );
        assert_eq!(
            second["clients"][0]["status"], "already_connected",
            "{client}"
        );
        assert_eq!(fs::read(&written_path).unwrap(), first_bytes, "{client}");

        let updated = run_json(
            &[
                "--home",
                home_b.path().to_str().unwrap(),
                "mcp-client",
                "connect",
                client,
                "--project",
                project_str,
                "--json",
            ],
            &[],
        );
        assert_eq!(updated["clients"][0]["status"], "updated", "{client}");
        assert_eq!(updated["clients"][0]["command"], expected_bin, "{client}");
        assert_eq!(
            updated["clients"][0]["args"],
            json!(["--home", home_b_str, "mcp", "serve", "--client", client]),
            "{client}"
        );
        let text = fs::read_to_string(&written_path).unwrap();
        let (updated_cmd, updated_args) = parse_written_entry(client, &text);
        assert_eq!(updated_cmd, expected_bin, "{client}");
        assert_eq!(
            updated_args,
            vec!["--home", home_b_str, "mcp", "serve", "--client", client],
            "{client}"
        );
        assert_eq!(updated_args[1], home_b_str, "{client}");
        assert!(!text.contains("\"trust\""), "{client}");
        assert!(!text.contains("approval_policy"), "{client}");
        assert!(!text.contains("enableAllProjectMcpServers"), "{client}");

        let repeat_b = run_json(
            &[
                "--home",
                home_b.path().to_str().unwrap(),
                "mcp-client",
                "connect",
                client,
                "--project",
                project_str,
                "--json",
            ],
            &[],
        );
        assert_eq!(
            repeat_b["clients"][0]["status"], "already_connected",
            "{client}"
        );

        let disc = run_json(
            &[
                "--home",
                home_b.path().to_str().unwrap(),
                "mcp-client",
                "disconnect",
                client,
                "--project",
                project_str,
                "--json",
            ],
            &[],
        );
        assert_eq!(disc["clients"][0]["status"], "removed", "{client}");
        assert_eq!(disc["clients"][0]["file_removed"], true, "{client}");
        assert!(!written_path.exists(), "{client}");
    }
}

#[test]
fn backslash_and_space_paths_parse_exact_command_args_and_home_across_all_clients() {
    let root = tempfile::tempdir().unwrap();
    let home_a = root.path().join(if cfg!(windows) {
        "home a with spaces"
    } else {
        r"home\a with spaces"
    });
    let home_b = root.path().join(if cfg!(windows) {
        "home b with spaces"
    } else {
        r"home\b with spaces"
    });
    let proj_main = root.path().join("project main");
    let proj_opencode = root.path().join("project opencode");
    let bin_dir = root.path().join(if cfg!(windows) {
        "bin with spaces"
    } else {
        r"bin\with spaces"
    });
    fs::create_dir_all(&home_a).unwrap();
    fs::create_dir_all(&home_b).unwrap();
    fs::create_dir_all(&proj_main).unwrap();
    fs::create_dir_all(&proj_opencode).unwrap();
    fs::create_dir_all(&bin_dir).unwrap();

    // Copy the real integrated magpie-rust binary into the backslash+space path.
    let bin_path = bin_dir.join(if cfg!(windows) {
        "magpie-rust.exe"
    } else {
        "magpie-rust"
    });
    copy_executable_atomic(magpie_bin(), &bin_path);

    let bin_abs = canon_no_verbatim(&bin_path);
    let home_a_abs = canon_no_verbatim(&home_a);
    let home_b_abs = canon_no_verbatim(&home_b);
    let bin_str = bin_abs.to_str().unwrap();
    let home_a_str = home_a_abs.to_str().unwrap();
    let home_b_str = home_b_abs.to_str().unwrap();

    for client in [
        "openwork", "opencode", "claude", "codex", "gemini", "cursor",
    ] {
        let proj = if client == "opencode" {
            proj_opencode.to_str().unwrap()
        } else {
            proj_main.to_str().unwrap()
        };

        let added = run_json(
            &[
                "--home",
                home_a_str,
                "mcp-client",
                "connect",
                client,
                "--project",
                proj,
                "--binary",
                bin_str,
                "--json",
            ],
            &[],
        );
        assert_eq!(added["clients"][0]["status"], "added", "{client}");
        let written_path = PathBuf::from(added["clients"][0]["path"].as_str().unwrap());
        let raw_a = fs::read_to_string(&written_path).unwrap();
        let (cmd_a, args_a) = parse_written_entry(client, &raw_a);
        assert_eq!(cmd_a, bin_str, "{client}");
        assert_eq!(
            args_a,
            vec!["--home", home_a_str, "mcp", "serve", "--client", client],
            "{client}"
        );

        let repeat_a = run_json(
            &[
                "--home",
                home_a_str,
                "mcp-client",
                "connect",
                client,
                "--project",
                proj,
                "--binary",
                bin_str,
                "--json",
            ],
            &[],
        );
        assert_eq!(
            repeat_a["clients"][0]["status"], "already_connected",
            "{client}"
        );

        let updated = run_json(
            &[
                "--home",
                home_b_str,
                "mcp-client",
                "connect",
                client,
                "--project",
                proj,
                "--binary",
                bin_str,
                "--json",
            ],
            &[],
        );
        assert_eq!(updated["clients"][0]["status"], "updated", "{client}");
        let raw_b = fs::read_to_string(&written_path).unwrap();
        let (cmd_b, args_b) = parse_written_entry(client, &raw_b);
        assert_eq!(cmd_b, bin_str, "{client}");
        assert_eq!(
            args_b,
            vec!["--home", home_b_str, "mcp", "serve", "--client", client],
            "{client}"
        );
        assert_eq!(args_b[1], home_b_str, "{client}");

        let st = run_json(
            &[
                "--home",
                home_b_str,
                "mcp-client",
                "status",
                client,
                "--project",
                proj,
                "--binary",
                bin_str,
                "--json",
            ],
            &[],
        );
        assert_eq!(st["clients"][0]["status"], "connected", "{client}");

        let disc = run_json(
            &[
                "--home",
                home_b_str,
                "mcp-client",
                "disconnect",
                client,
                "--project",
                proj,
                "--binary",
                bin_str,
                "--json",
            ],
            &[],
        );
        assert_eq!(disc["clients"][0]["status"], "removed", "{client}");
    }
}

#[test]
fn coexists_with_and_protects_existing_proxy_connections() {
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let home_str = home.path().to_str().unwrap();
    let project_str = project.path().to_str().unwrap();

    // 1. Wire all HTTP proxy clients via existing `magpie-rust connect all --home <H>`.
    let out = run_cli(
        &["--home", home_str, "connect", "all", "--json"],
        &[("MAGPIE_RUST_LISTEN", "127.0.0.1:18787")],
    );
    assert!(
        out.status.success(),
        "proxy connect failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // 2. Claude MCP (<H>/.claude.json) is separate from Claude proxy (<H>/.claude/settings.json).
    let claude_mcp = run_json(
        &[
            "--home",
            home_str,
            "mcp-client",
            "connect",
            "claude",
            "--json",
        ],
        &[],
    );
    assert_eq!(claude_mcp["clients"][0]["status"], "added");
    assert!(home.path().join(".claude.json").exists());
    assert!(home.path().join(".claude").join("settings.json").exists());

    // 3. Codex, Gemini, OpenCode in --home share the exact file guarded by clients.rs's
    //    .magpie-rust.json marker -> mcp-client MUST refuse in-place edit.
    for client in ["codex", "gemini", "opencode"] {
        let out = run_cli(&["--home", home_str, "mcp-client", "connect", client], &[]);
        assert!(
            !out.status.success(),
            "{client} should refuse proxy-managed file"
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("HTTP proxy wiring") && stderr.contains("--project"),
            "{client} stderr: {stderr}"
        );
        let st = run_json(
            &["--home", home_str, "mcp-client", "status", client, "--json"],
            &[],
        );
        assert_eq!(st["clients"][0]["proxy_managed"], true, "{client}");
    }

    // 4. Project-scoped MCP connects cleanly alongside active --home proxies for ALL clients!
    for client in ["claude", "codex", "gemini", "cursor", "openwork"] {
        let res = run_json(
            &[
                "--home",
                home_str,
                "mcp-client",
                "connect",
                client,
                "--project",
                project_str,
                "--json",
            ],
            &[],
        );
        assert_eq!(res["clients"][0]["status"], "added", "{client}");
    }

    // 5. Verify existing v0.13.4 proxy doctor & disconnect remain 100% intact!
    let doctor = run_json(
        &["--home", home_str, "doctor", "--clients-only", "--json"],
        &[("MAGPIE_RUST_LISTEN", "127.0.0.1:18787")],
    );
    assert_eq!(doctor["clients"]["claude"], true);
    assert_eq!(doctor["clients"]["codex"], true);
    assert_eq!(doctor["clients"]["opencode"], true);
    assert_eq!(doctor["clients"]["gemini"], true);

    assert!(
        run_cli(
            &["--home", home_str, "disconnect", "all", "--json"],
            &[("MAGPIE_RUST_LISTEN", "127.0.0.1:18787")],
        )
        .status
        .success()
    );

    // 6. Manual/unmanaged proxy config (without .magpie-rust.json) is preserved losslessly.
    let codex_file = home.path().join(".codex").join("config.toml");
    fs::create_dir_all(codex_file.parent().unwrap()).unwrap();
    let manual_proxy_toml = "# manual proxy\r\nmodel_provider = \"magpie-rust\"\r\n\r\n[model_providers.magpie-rust]\r\nbase_url = \"http://127.0.0.1:8787/v1\"\r\n";
    fs::write(&codex_file, manual_proxy_toml).unwrap();

    let codex_res = run_json(
        &[
            "--home",
            home_str,
            "mcp-client",
            "connect",
            "codex",
            "--json",
        ],
        &[],
    );
    assert_eq!(codex_res["clients"][0]["status"], "added");
    let content = fs::read_to_string(&codex_file).unwrap();
    assert!(content.contains("base_url = \"http://127.0.0.1:8787/v1\""));
    assert!(content.contains("[mcp_servers.magpie-rust]"));
    assert!(content.contains("\r\n"));
}

#[cfg(unix)]
#[test]
fn fails_cleanly_on_permission_denied_without_stray_temp_files() {
    use std::os::unix::fs::PermissionsExt;

    let project = tempfile::tempdir().unwrap();
    let project_str = project.path().to_str().unwrap();
    let mcp_path = project.path().join(".mcp.json");
    fs::write(&mcp_path, "{\n  \"mcpServers\": {}\n}\n").unwrap();
    fs::set_permissions(&mcp_path, fs::Permissions::from_mode(0o444)).unwrap();

    let out = run_cli(
        &["mcp-client", "connect", "claude", "--project", project_str],
        &[],
    );
    let _ = fs::set_permissions(&mcp_path, fs::Permissions::from_mode(0o644));

    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("read-only")
            || stderr.contains("not writable")
            || stderr.contains("Permission denied"),
        "stderr: {stderr}"
    );
    assert!(
        !stderr.contains("at path \""),
        "must not leak tempfile PathError wrapper: {stderr}"
    );
    let entries: Vec<_> = fs::read_dir(project.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec![".mcp.json"]);

    let ro_dir = tempfile::tempdir().unwrap();
    let ro_sub = ro_dir.path().join("readonly-project");
    fs::create_dir_all(&ro_sub).unwrap();
    fs::set_permissions(&ro_sub, fs::Permissions::from_mode(0o555)).unwrap();
    let out2 = run_cli(
        &[
            "mcp-client",
            "connect",
            "cursor",
            "--project",
            ro_sub.to_str().unwrap(),
        ],
        &[],
    );
    let _ = fs::set_permissions(&ro_sub, fs::Permissions::from_mode(0o755));
    assert!(!out2.status.success());
    assert!(fs::read_dir(&ro_sub).unwrap().next().is_none());
}

#[test]
fn isolated_home_ignores_host_client_env_overrides() {
    let iso_home = tempfile::tempdir().unwrap();
    let decoy = tempfile::tempdir().unwrap();
    let iso_str = iso_home.path().to_str().unwrap();
    let decoy_str = decoy.path().to_str().unwrap();
    let decoy_opencode = decoy.path().join("decoy-opencode.json");

    let env_overrides = [
        ("CODEX_HOME", decoy_str),
        ("GEMINI_CONFIG_DIR", decoy_str),
        ("OPENCODE_CONFIG", decoy_opencode.to_str().unwrap()),
        ("OPENCODE_CONFIG_DIR", decoy_str),
        ("XDG_CONFIG_HOME", decoy_str),
    ];

    let res = run_json(
        &["--home", iso_str, "mcp-client", "connect", "all", "--json"],
        &env_overrides,
    );
    let iso_abs = canon_no_verbatim(iso_home.path());
    let clients = res["clients"].as_array().unwrap();
    assert_eq!(clients.len(), 6);
    for item in clients {
        if item["client"] == "openwork" {
            assert_eq!(item["status"], "unsupported_in_scope");
        } else {
            assert_eq!(item["status"], "added", "item: {item}");
            let path = PathBuf::from(item["path"].as_str().unwrap());
            assert!(
                path.starts_with(&iso_abs),
                "escaped --home boundary: {} not in {}",
                path.display(),
                iso_abs.display()
            );
        }
    }
    assert!(!decoy_opencode.exists());
    assert!(!decoy.path().join("config.toml").exists());
    assert!(!decoy.path().join("settings.json").exists());
}

#[cfg(unix)]
#[test]
fn single_binary_real_mcp_routing_end_to_end_across_all_six_clients() {
    let base = tempfile::tempdir().unwrap();
    let home_dir = base.path().join("home dir 中文");
    let proj_main = base.path().join("project dir with spaces");
    let proj_opencode = base.path().join("opencode project with spaces");
    let tools_dir = base.path().join("tools");
    fs::create_dir_all(&home_dir).unwrap();
    fs::create_dir_all(&proj_main).unwrap();
    fs::create_dir_all(&proj_opencode).unwrap();

    let backend = create_echo_mcp_backend(&tools_dir);
    let home_str = home_dir.to_str().unwrap();
    let backend_str = backend.to_str().unwrap();

    // Register two backends with colliding tool names (`echo`, `hidden`) via the single binary.
    for name in ["alpha", "beta"] {
        let out = run_cli(
            &[
                "--home",
                home_str,
                "mcp",
                "add",
                name,
                "--",
                backend_str,
                name,
            ],
            &[],
        );
        assert!(
            out.status.success(),
            "mcp add {name} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    for client in [
        "openwork", "opencode", "claude", "codex", "gemini", "cursor",
    ] {
        // Restrict `alpha` on this client to only `echo` (hiding `alpha__hidden`).
        let pol = run_cli(
            &[
                "--home", home_str, "mcp", "policy", "alpha", "--client", client, "--allow", "echo",
            ],
            &[],
        );
        assert!(
            pol.status.success(),
            "mcp policy failed: {}",
            String::from_utf8_lossy(&pol.stderr)
        );

        let target_proj = if client == "opencode" {
            &proj_opencode
        } else {
            &proj_main
        };
        let res = run_json(
            &[
                "--home",
                home_str,
                "mcp-client",
                "connect",
                client,
                "--project",
                target_proj.to_str().unwrap(),
                "--json",
            ],
            &[],
        );
        assert_eq!(res["clients"][0]["status"], "added", "{client}");

        let path = PathBuf::from(res["clients"][0]["path"].as_str().unwrap());
        let raw = fs::read_to_string(&path).unwrap();
        let (exec_cmd, exec_args) = parse_written_entry(client, &raw);

        // Launch the exact parsed command from the project directory (cross-cwd).
        let mut child = Command::new(&exec_cmd)
            .args(&exec_args)
            .current_dir(target_proj)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();

        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());

        let send_req = |stdin: &mut std::process::ChildStdin,
                        stdout: &mut BufReader<std::process::ChildStdout>,
                        req: Value|
         -> Value {
            writeln!(stdin, "{req}").unwrap();
            stdin.flush().unwrap();
            let mut line = String::new();
            stdout.read_line(&mut line).unwrap();
            serde_json::from_str(line.trim())
                .unwrap_or_else(|e| panic!("{client}: invalid JSON-RPC line: {e}; raw={line:?}"))
        };

        let init = send_req(
            &mut stdin,
            &mut stdout,
            json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {"protocolVersion": "2025-11-25", "capabilities": {}, "clientInfo": {"name": client, "version": "1.0"}}
            }),
        );
        assert!(init.get("result").is_some(), "{client}: {init}");
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc": "2.0", "method": "notifications/initialized", "params": {}})
        )
        .unwrap();
        stdin.flush().unwrap();

        // Discover tools: alpha__echo, beta__echo, beta__hidden present; alpha__hidden filtered.
        let tools = send_req(
            &mut stdin,
            &mut stdout,
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
        );
        let names: Vec<&str> = tools["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"alpha__echo"), "{client}: {names:?}");
        assert!(names.contains(&"beta__echo"), "{client}: {names:?}");
        assert!(!names.contains(&"alpha__hidden"), "{client}: {names:?}");

        // Invoke both colliding namespaced tools with Unicode input.
        let call_a = send_req(
            &mut stdin,
            &mut stdout,
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {"name": "alpha__echo", "arguments": {"text": "你好"}}
            }),
        );
        assert_eq!(call_a["result"]["content"][0]["text"], "alpha:echo:你好");

        let call_b = send_req(
            &mut stdin,
            &mut stdout,
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "tools/call",
                "params": {"name": "beta__echo", "arguments": {"text": "世界"}}
            }),
        );
        assert_eq!(call_b["result"]["content"][0]["text"], "beta:echo:世界");

        // Direct call to policy-denied `alpha__hidden` MUST be rejected.
        let denied = send_req(
            &mut stdin,
            &mut stdout,
            json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": {"name": "alpha__hidden", "arguments": {}}
            }),
        );
        assert!(
            denied.get("error").is_some(),
            "{client}: expected denial, got {denied}"
        );

        // Live disable/enable reload on the SAME running serve process (tested on claude).
        if client == "claude" {
            assert!(
                run_cli(&["--home", home_str, "mcp", "disable", "alpha"], &[])
                    .status
                    .success()
            );
            let tools_disabled = send_req(
                &mut stdin,
                &mut stdout,
                json!({"jsonrpc": "2.0", "id": 6, "method": "tools/list", "params": {}}),
            );
            let d_names: Vec<&str> = tools_disabled["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t["name"].as_str().unwrap())
                .collect();
            assert!(!d_names.contains(&"alpha__echo"), "{d_names:?}");

            assert!(
                run_cli(&["--home", home_str, "mcp", "enable", "alpha"], &[])
                    .status
                    .success()
            );
            let tools_enabled = send_req(
                &mut stdin,
                &mut stdout,
                json!({"jsonrpc": "2.0", "id": 7, "method": "tools/list", "params": {}}),
            );
            let e_names: Vec<&str> = tools_enabled["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t["name"].as_str().unwrap())
                .collect();
            assert!(e_names.contains(&"alpha__echo"), "{e_names:?}");
        }

        drop(stdin);
        assert!(
            child.wait().unwrap().success(),
            "{client} serve exited non-zero"
        );

        let disc = run_json(
            &[
                "--home",
                home_str,
                "mcp-client",
                "disconnect",
                client,
                "--project",
                target_proj.to_str().unwrap(),
                "--json",
            ],
            &[],
        );
        assert_eq!(disc["clients"][0]["status"], "removed", "{client}");
        assert_eq!(disc["clients"][0]["file_removed"], true, "{client}");
        assert!(!path.exists(), "{client}");
    }
}

#[cfg(unix)]
#[test]
fn isolated_metadata_lock_and_state_symlinks_never_touch_external_files() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let root = tempfile::tempdir().unwrap();
    let outside = root.path().join("outside");
    fs::create_dir_all(&outside).unwrap();

    // Attack 1: Replace generated lock file with a symlink to an outside 0644 sentinel.
    let home1 = root.path().join("home1");
    fs::create_dir_all(&home1).unwrap();
    let home1_str = home1.to_str().unwrap();
    let ok = run_json(
        &[
            "--home",
            home1_str,
            "mcp-client",
            "connect",
            "cursor",
            "--json",
        ],
        &[],
    );
    assert_eq!(ok["clients"][0]["status"], "added");

    let locks_dir1 = home1.join(".config").join("magpie-rust").join("locks");
    let lock_file = fs::read_dir(&locks_dir1)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.starts_with("mcp-client-") && n.ends_with(".lock"))
        })
        .expect("lock file created");
    let sentinel_lock = outside.join("sentinel_lock");
    fs::write(&sentinel_lock, b"KEEP_LOCK").unwrap();
    fs::set_permissions(&sentinel_lock, fs::Permissions::from_mode(0o644)).unwrap();
    fs::remove_file(&lock_file).unwrap();
    symlink(&sentinel_lock, &lock_file).unwrap();

    let out = run_cli(
        &["--home", home1_str, "mcp-client", "connect", "cursor"],
        &[],
    );
    assert!(
        !out.status.success(),
        "symlinked lock file must be rejected"
    );
    assert_eq!(fs::read(&sentinel_lock).unwrap(), b"KEEP_LOCK");
    assert_eq!(
        fs::metadata(&sentinel_lock).unwrap().permissions().mode() & 0o777,
        0o644,
        "external lock sentinel permissions must not be changed to 0600"
    );

    // Attack 2: Replace generated binding-state file with a symlink to an outside sentinel.
    let home2 = root.path().join("home2");
    fs::create_dir_all(&home2).unwrap();
    let home2_str = home2.to_str().unwrap();
    let ok2 = run_json(
        &[
            "--home",
            home2_str,
            "mcp-client",
            "connect",
            "cursor",
            "--json",
        ],
        &[],
    );
    assert_eq!(ok2["clients"][0]["status"], "added");

    let locks_dir2 = home2.join(".config").join("magpie-rust").join("locks");
    let state_file = fs::read_dir(&locks_dir2)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.starts_with("mcp-created-") && n.ends_with(".json"))
        })
        .expect("state file created");
    let sentinel_state = outside.join("sentinel_state");
    fs::write(&sentinel_state, b"KEEP_STATE").unwrap();
    fs::set_permissions(&sentinel_state, fs::Permissions::from_mode(0o644)).unwrap();
    fs::remove_file(&state_file).unwrap();
    symlink(&sentinel_state, &state_file).unwrap();

    // Remove .cursor/mcp.json and try connect/status/preview/disconnect: ALL must fail and
    // NEVER overwrite `outside/sentinel_state`!
    fs::remove_file(home2.join(".cursor").join("mcp.json")).unwrap();
    for action in ["connect", "status", "preview", "disconnect"] {
        let out = run_cli(&["--home", home2_str, "mcp-client", action, "cursor"], &[]);
        assert!(
            !out.status.success(),
            "symlinked state file must be rejected on {action}"
        );
    }
    assert_eq!(fs::read(&sentinel_state).unwrap(), b"KEEP_STATE");
    assert_eq!(
        fs::metadata(&sentinel_state).unwrap().permissions().mode() & 0o777,
        0o644
    );
}

#[cfg(unix)]
#[test]
fn homebrew_cellar_symlink_upgrade_and_verified_cellar_migration() {
    use std::os::unix::fs::symlink;

    let root = tempfile::tempdir().unwrap();
    let cellar_old = root
        .path()
        .join("Cellar")
        .join("magpie-rust")
        .join("0.13.4")
        .join("bin");
    let cellar_new = root
        .path()
        .join("Cellar")
        .join("magpie-rust")
        .join("0.13.5")
        .join("bin");
    let brew_bin = root.path().join("bin");
    fs::create_dir_all(&cellar_old).unwrap();
    fs::create_dir_all(&cellar_new).unwrap();
    fs::create_dir_all(&brew_bin).unwrap();

    let bin_old = cellar_old.join("magpie-rust");
    let bin_new = cellar_new.join("magpie-rust");
    copy_executable_atomic(magpie_bin(), &bin_old);
    copy_executable_atomic(magpie_bin(), &bin_new);

    let stable_link = brew_bin.join("magpie-rust");
    symlink("../Cellar/magpie-rust/0.13.4/bin/magpie-rust", &stable_link).unwrap();
    let expected_stable = canon_no_verbatim(&brew_bin)
        .join("magpie-rust")
        .to_str()
        .unwrap()
        .to_owned();

    // Part A: Invoking the stable Homebrew symlink directly preserves `.../bin/magpie-rust`
    // in all 6 client configs, so upgrading Cellar 0.13.4 -> 0.13.5 and removing 0.13.4 keeps
    // every client connected without breakage!
    let mut projects = Vec::new();
    for client in [
        "openwork", "opencode", "claude", "codex", "gemini", "cursor",
    ] {
        let proj = root.path().join(format!("proj-{client}"));
        fs::create_dir_all(&proj).unwrap();
        let mut cmd = Command::new(&stable_link);
        cmd.args([
            "mcp-client",
            "connect",
            client,
            "--project",
            proj.to_str().unwrap(),
            "--json",
        ]);
        let out = output_retry_etxtbsy(&mut cmd);
        assert!(
            out.status.success(),
            "{client} connect via symlink failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let res: Value = serde_json::from_slice(&out.stdout).unwrap();
        let written_path = PathBuf::from(res["clients"][0]["path"].as_str().unwrap());
        let (cmd_str, _) = parse_written_entry(client, &fs::read_to_string(&written_path).unwrap());
        assert_eq!(
            cmd_str, expected_stable,
            "{client} must record stable symlink path, not versioned Cellar path"
        );
        projects.push((client, proj));
    }

    // Simulate Homebrew upgrade: retarget symlink to 0.13.5 and delete 0.13.4 completely!
    fs::remove_file(&stable_link).unwrap();
    symlink("../Cellar/magpie-rust/0.13.5/bin/magpie-rust", &stable_link).unwrap();
    fs::remove_dir_all(
        root.path()
            .join("Cellar")
            .join("magpie-rust")
            .join("0.13.4"),
    )
    .unwrap();

    for (client, proj) in &projects {
        let mut st_cmd = Command::new(&stable_link);
        st_cmd.args([
            "mcp-client",
            "status",
            client,
            "--project",
            proj.to_str().unwrap(),
            "--json",
        ]);
        let st_out = output_retry_etxtbsy(&mut st_cmd);
        assert!(
            st_out.status.success(),
            "{client} status after upgrade failed"
        );
        let st: Value = serde_json::from_slice(&st_out.stdout).unwrap();
        assert_eq!(st["clients"][0]["status"], "connected", "{client}: {st}");

        let mut disc_cmd = Command::new(&stable_link);
        disc_cmd.args([
            "mcp-client",
            "disconnect",
            client,
            "--project",
            proj.to_str().unwrap(),
            "--json",
        ]);
        let disc_out = output_retry_etxtbsy(&mut disc_cmd);
        assert!(
            disc_out.status.success(),
            "{client} disconnect after upgrade failed"
        );
    }

    // Part B: Direct versioned Cellar invocation -> delete old Cellar -> new versioned binary
    // verifies ownership via BindingState and cleanly migrates (while unverified /different/magpie-rust
    // remains a conflict!).
    let cellar_v1 = root
        .path()
        .join("Cellar")
        .join("magpie-rust")
        .join("0.13.4b")
        .join("bin");
    fs::create_dir_all(&cellar_v1).unwrap();
    let bin_v1 = cellar_v1.join("magpie-rust");
    copy_executable_atomic(magpie_bin(), &bin_v1);
    let direct_proj = root.path().join("proj-direct-cellar");
    fs::create_dir_all(&direct_proj).unwrap();

    let mut v1_cmd = Command::new(&bin_v1);
    v1_cmd.args([
        "mcp-client",
        "connect",
        "claude",
        "--project",
        direct_proj.to_str().unwrap(),
        "--json",
    ]);
    let out = output_retry_etxtbsy(&mut v1_cmd);
    assert!(out.status.success());

    // Delete 0.13.4b completely and invoke 0.13.5!
    fs::remove_dir_all(
        root.path()
            .join("Cellar")
            .join("magpie-rust")
            .join("0.13.4b"),
    )
    .unwrap();
    let mut st_cmd = Command::new(&bin_new);
    st_cmd.args([
        "mcp-client",
        "status",
        "claude",
        "--project",
        direct_proj.to_str().unwrap(),
        "--json",
    ]);
    let st_out = output_retry_etxtbsy(&mut st_cmd);
    let st: Value = serde_json::from_slice(&st_out.stdout).unwrap();
    assert_eq!(st["clients"][0]["status"], "connected_outdated", "{st}");

    let mut mig_cmd = Command::new(&bin_new);
    mig_cmd.args([
        "mcp-client",
        "connect",
        "claude",
        "--project",
        direct_proj.to_str().unwrap(),
        "--json",
    ]);
    let mig_out = output_retry_etxtbsy(&mut mig_cmd);
    assert!(
        mig_out.status.success(),
        "verified Cellar migration failed: {}",
        String::from_utf8_lossy(&mig_out.stderr)
    );
    let mig: Value = serde_json::from_slice(&mig_out.stdout).unwrap();
    assert_eq!(mig["clients"][0]["status"], "updated", "{mig}");
    let (migrated_cmd, _) = parse_written_entry(
        "claude",
        &fs::read_to_string(direct_proj.join(".mcp.json")).unwrap(),
    );
    assert_eq!(migrated_cmd, canon_no_verbatim(&bin_new).to_str().unwrap());
}

#[test]
fn codex_preserves_args_array_comments_across_update_and_disconnect() {
    let project = tempfile::tempdir().unwrap();
    let home_1 = tempfile::tempdir().unwrap();
    let home_2 = tempfile::tempdir().unwrap();
    let project_str = project.path().to_str().unwrap();
    let home_1_str = home_1.path().to_str().unwrap();
    let home_2_abs = canon_no_verbatim(home_2.path());
    let home_2_str = home_2_abs.to_str().unwrap();

    let codex_path = project.path().join(".codex").join("config.toml");
    fs::create_dir_all(codex_path.parent().unwrap()).unwrap();
    fs::write(&codex_path, "# user header\nmodel = \"o3\"\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&codex_path, fs::Permissions::from_mode(0o640)).unwrap();
    }

    let first = run_json(
        &[
            "--home",
            home_1_str,
            "mcp-client",
            "connect",
            "codex",
            "--project",
            project_str,
            "--json",
        ],
        &[],
    );
    assert_eq!(first["clients"][0]["status"], "added");
    let expected_bin = first["clients"][0]["command"].as_str().unwrap().to_owned();

    // User adds comments both at table level AND inside `args = [...]`.
    let after_first = fs::read_to_string(&codex_path).unwrap();
    let with_array_comments = after_first
        .replace(
            "[mcp_servers.magpie-rust]\n",
            "[mcp_servers.magpie-rust]\n# table-level-note\n",
        )
        .replace("args = [", "args = [\n  # inner-array-note\n  ")
        .replace(
            "\"codex\"]",
            "\"codex\", # inline-codex-note\n  # trailing-array-note\n]",
        );
    fs::write(&codex_path, &with_array_comments).unwrap();

    // Update --home to home_2 -> ALL comments inside `args` and mode MUST survive!
    let updated = run_json(
        &[
            "--home",
            home_2_str,
            "mcp-client",
            "connect",
            "codex",
            "--project",
            project_str,
            "--json",
        ],
        &[],
    );
    assert_eq!(updated["clients"][0]["status"], "updated");
    let after_update = fs::read_to_string(&codex_path).unwrap();
    assert!(
        after_update.contains("# table-level-note"),
        "{after_update}"
    );
    assert!(
        after_update.contains("# inner-array-note"),
        "{after_update}"
    );
    assert!(
        after_update.contains("# inline-codex-note"),
        "{after_update}"
    );
    assert!(
        after_update.contains("# trailing-array-note"),
        "{after_update}"
    );
    let (upd_cmd, upd_args) = parse_written_entry("codex", &after_update);
    assert_eq!(upd_cmd, expected_bin);
    assert_eq!(
        upd_args,
        vec!["--home", home_2_str, "mcp", "serve", "--client", "codex"]
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&codex_path).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }

    // Disconnect -> `[mcp_servers.magpie-rust]` removed, ALL comments & mode survive!
    let disc = run_json(
        &[
            "--home",
            home_2_str,
            "mcp-client",
            "disconnect",
            "codex",
            "--project",
            project_str,
            "--json",
        ],
        &[],
    );
    assert_eq!(disc["clients"][0]["status"], "removed");
    assert_eq!(disc["clients"][0]["file_removed"], false);
    let after_disc = fs::read_to_string(&codex_path).unwrap();
    assert!(
        !after_disc.contains("mcp_servers.magpie-rust"),
        "{after_disc}"
    );
    assert!(after_disc.contains("# user header"), "{after_disc}");
    assert!(after_disc.contains("model = \"o3\""), "{after_disc}");
    assert!(after_disc.contains("# table-level-note"), "{after_disc}");
    assert!(after_disc.contains("# inner-array-note"), "{after_disc}");
    assert!(after_disc.contains("# inline-codex-note"), "{after_disc}");
    assert!(after_disc.contains("# trailing-array-note"), "{after_disc}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&codex_path).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }
}

#[test]
fn handwritten_exact_match_entry_without_binding_record_is_never_claimed_or_removed() {
    let abs_bin = canon_no_verbatim(Path::new(magpie_bin()));
    let bin_str = abs_bin.to_str().unwrap();

    for client in [
        "openwork", "opencode", "claude", "codex", "gemini", "cursor",
    ] {
        let project = tempfile::tempdir().unwrap();
        let project_str = project.path().to_str().unwrap();

        let (rel_path, handwritten) = match client {
            "openwork" => (
                PathBuf::from("opencode.jsonc"),
                format!(
                    "{{\n  // hand-written openwork entry\n  \"mcp\": {{\n    \"magpie-rust\": {{\n      \"type\": \"local\",\n      \"command\": [{}, \"mcp\", \"serve\", \"--client\", \"openwork\"]\n    }}\n  }}\n}}\n",
                    serde_json::to_string(bin_str).unwrap()
                ),
            ),
            "opencode" => (
                PathBuf::from("opencode.jsonc"),
                format!(
                    "{{\n  // hand-written opencode entry\n  \"mcp\": {{\n    \"servers\": {{\n      \"magpie-rust\": {{\n        \"type\": \"local\",\n        \"command\": [{}, \"mcp\", \"serve\", \"--client\", \"opencode\"]\n      }}\n    }}\n  }}\n}}\n",
                    serde_json::to_string(bin_str).unwrap()
                ),
            ),
            "claude" => (
                PathBuf::from(".mcp.json"),
                format!(
                    "{{\n  \"mcpServers\": {{\n    \"magpie-rust\": {{\n      \"command\": {},\n      \"args\": [\"mcp\", \"serve\", \"--client\", \"claude\"]\n    }}\n  }}\n}}\n",
                    serde_json::to_string(bin_str).unwrap()
                ),
            ),
            "codex" => (
                PathBuf::from(".codex").join("config.toml"),
                format!(
                    "# hand-written codex entry\n[mcp_servers.magpie-rust]\ncommand = {}\nargs = [\"mcp\", \"serve\", \"--client\", \"codex\"]\n",
                    serde_json::to_string(bin_str).unwrap()
                ),
            ),
            "gemini" => (
                PathBuf::from(".gemini").join("settings.json"),
                format!(
                    "{{\n  \"mcpServers\": {{\n    \"magpie-rust\": {{\n      \"command\": {},\n      \"args\": [\"mcp\", \"serve\", \"--client\", \"gemini\"]\n    }}\n  }}\n}}\n",
                    serde_json::to_string(bin_str).unwrap()
                ),
            ),
            "cursor" => (
                PathBuf::from(".cursor").join("mcp.json"),
                format!(
                    "{{\n  \"mcpServers\": {{\n    \"magpie-rust\": {{\n      \"command\": {},\n      \"args\": [\"mcp\", \"serve\", \"--client\", \"cursor\"]\n    }}\n  }}\n}}\n",
                    serde_json::to_string(bin_str).unwrap()
                ),
            ),
            _ => unreachable!(),
        };

        let target = project.path().join(&rel_path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&target, &handwritten).unwrap();
        let orig_bytes = fs::read(&target).unwrap();

        // 1. status MUST report conflict (NEVER auto-claim as connected).
        let st = run_json(
            &[
                "mcp-client",
                "status",
                client,
                "--project",
                project_str,
                "--json",
            ],
            &[],
        );
        assert_eq!(st["clients"][0]["connected"], false, "{client}: {st}");
        assert_eq!(st["clients"][0]["status"], "conflict", "{client}: {st}");

        // 2. preview MUST report conflict (NEVER already_connected) and batch_executable == false.
        let prev = run_json(
            &[
                "mcp-client",
                "preview",
                client,
                "--project",
                project_str,
                "--json",
            ],
            &[],
        );
        assert_eq!(prev["batch_executable"], false, "{client}: {prev}");
        assert_eq!(prev["clients"][0]["status"], "conflict", "{client}: {prev}");
        assert_eq!(prev["clients"][0]["would_write"], false, "{client}: {prev}");

        // 3. connect MUST refuse and leave bytes untouched.
        let conn = run_cli(
            &["mcp-client", "connect", client, "--project", project_str],
            &[],
        );
        assert!(
            !conn.status.success(),
            "{client}: connect must not auto-claim hand-written entry"
        );
        assert_eq!(fs::read(&target).unwrap(), orig_bytes, "{client}");

        // 4. disconnect MUST refuse and leave bytes untouched.
        let disc = run_cli(
            &["mcp-client", "disconnect", client, "--project", project_str],
            &[],
        );
        assert!(
            !disc.status.success(),
            "{client}: disconnect must not delete hand-written entry"
        );
        assert_eq!(fs::read(&target).unwrap(), orig_bytes, "{client}");
    }
}

#[test]
fn preview_all_detects_shared_file_and_shadowing_conflicts_and_allows_separate_dirs_and_individual_wiring()
 {
    // 1. Empty project directory: OpenWork and OpenCode share `<dir>/opencode.jsonc` with
    //    incompatible layouts. `preview all` MUST NOT claim 6 added/would_write or executable batch,
    //    MUST surface structured conflicts + resolutions, MUST write zero files, and `connect all`
    //    MUST still refuse strictly.
    let empty_proj = tempfile::tempdir().unwrap();
    let empty_str = empty_proj.path().to_str().unwrap();

    let prev = run_json(
        &[
            "mcp-client",
            "preview",
            "all",
            "--project",
            empty_str,
            "--json",
        ],
        &[],
    );
    assert_eq!(prev["batch_executable"], false, "{prev}");
    let conflicts = prev["batch_conflicts"].as_array().unwrap();
    assert_eq!(conflicts.len(), 1, "{prev}");
    assert_eq!(conflicts[0]["clients"], json!(["openwork", "opencode"]));
    assert!(
        conflicts[0]["path"]
            .as_str()
            .unwrap()
            .ends_with("opencode.jsonc"),
        "{conflicts:?}"
    );
    assert!(
        conflicts[0]["reason"]
            .as_str()
            .unwrap()
            .contains("same file"),
        "{conflicts:?}"
    );
    let resolutions = conflicts[0]["resolutions"].as_array().unwrap();
    assert!(
        resolutions
            .iter()
            .any(|r| r.as_str().unwrap_or_default().contains("connect openwork"))
            && resolutions
                .iter()
                .any(|r| r.as_str().unwrap_or_default().contains("connect opencode")),
        "{resolutions:?}"
    );

    let clients = prev["clients"].as_array().unwrap();
    assert_eq!(clients.len(), 6);
    for item in clients {
        let name = item["client"].as_str().unwrap();
        assert_eq!(
            item["would_write"], false,
            "{name} must not report would_write=true when batch_executable=false: {item}"
        );
        if name == "openwork" || name == "opencode" {
            assert_eq!(item["status"], "conflict", "{name}: {item}");
            assert!(item.get("preview_content").is_none(), "{name}: {item}");
            assert!(
                item["error"].as_str().unwrap().contains("same file"),
                "{name}: {item}"
            );
            assert!(
                item["resolution"]
                    .as_str()
                    .unwrap()
                    .contains(&format!("connect {name}")),
                "{name}: {item}"
            );
        } else {
            assert_eq!(item["status"], "added", "{name}: {item}");
            assert_eq!(item["would_write_individually"], true, "{name}: {item}");
            assert_eq!(item["blocked_by_batch_conflict"], true, "{name}: {item}");
        }
    }

    // Human-readable preview also warns clearly and writes zero files.
    let prev_human = run_cli(
        &["mcp-client", "preview", "all", "--project", empty_str],
        &[],
    );
    assert!(prev_human.status.success());
    let human_stdout = String::from_utf8_lossy(&prev_human.stdout);
    assert!(
        human_stdout.contains("Batch connect CANNOT execute")
            && human_stdout.contains("Batch conflict [openwork, opencode]")
            && human_stdout.contains("Resolution:"),
        "{human_stdout}"
    );
    assert!(
        fs::read_dir(empty_proj.path()).unwrap().next().is_none(),
        "preview must never write files"
    );

    // `connect all` MUST still refuse strictly with zero writes.
    let conn_all = run_cli(
        &["mcp-client", "connect", "all", "--project", empty_str],
        &[],
    );
    assert!(!conn_all.status.success());
    assert!(fs::read_dir(empty_proj.path()).unwrap().next().is_none());

    // Individual per-client preview + connect in that exact same directory still works!
    let prev_ow = run_json(
        &[
            "mcp-client",
            "preview",
            "openwork",
            "--project",
            empty_str,
            "--json",
        ],
        &[],
    );
    assert_eq!(prev_ow["batch_executable"], true, "{prev_ow}");
    assert_eq!(prev_ow["batch_conflicts"], json!([]));
    assert_eq!(prev_ow["clients"][0]["status"], "added");
    assert_eq!(prev_ow["clients"][0]["would_write"], true);
    assert!(fs::read_dir(empty_proj.path()).unwrap().next().is_none());

    let conn_ow = run_json(
        &[
            "mcp-client",
            "connect",
            "openwork",
            "--project",
            empty_str,
            "--json",
        ],
        &[],
    );
    assert_eq!(conn_ow["clients"][0]["status"], "added");
    let conn_claude = run_json(
        &[
            "mcp-client",
            "connect",
            "claude",
            "--project",
            empty_str,
            "--json",
        ],
        &[],
    );
    assert_eq!(conn_claude["clients"][0]["status"], "added");

    // 2. Existing root `opencode.json`: same-file collision on `opencode.json` detected in both
    //    preview and connect without modifying the file.
    let json_proj = tempfile::tempdir().unwrap();
    let json_str = json_proj.path().to_str().unwrap();
    let root_json = json_proj.path().join("opencode.json");
    let orig_root_json = "{\n  \"$schema\": \"https://opencode.ai/config.json\"\n}\n";
    fs::write(&root_json, orig_root_json).unwrap();

    let prev_json = run_json(
        &[
            "mcp-client",
            "preview",
            "all",
            "--project",
            json_str,
            "--json",
        ],
        &[],
    );
    assert_eq!(prev_json["batch_executable"], false, "{prev_json}");
    assert!(
        prev_json["batch_conflicts"][0]["path"]
            .as_str()
            .unwrap()
            .ends_with("opencode.json"),
        "{prev_json}"
    );
    assert_eq!(fs::read_to_string(&root_json).unwrap(), orig_root_json);
    assert!(
        !run_cli(
            &["mcp-client", "connect", "all", "--project", json_str],
            &[],
        )
        .status
        .success()
    );
    assert_eq!(fs::read_to_string(&root_json).unwrap(), orig_root_json);

    // 3. Existing `.opencode/opencode.json` (no root file): `preview all` & `connect all` reject
    //    OpenCode creating root `opencode.jsonc` because upstream OpenWork prioritizes root
    //    `opencode.jsonc` over `.opencode/opencode.json` (shadowing), while individual `openwork`
    //    wiring succeeds cleanly!
    let dot_proj = tempfile::tempdir().unwrap();
    let dot_str = dot_proj.path().to_str().unwrap();
    fs::create_dir_all(dot_proj.path().join(".opencode")).unwrap();
    let dot_file = dot_proj.path().join(".opencode").join("opencode.json");
    fs::write(&dot_file, orig_root_json).unwrap();

    let prev_dot = run_json(
        &[
            "mcp-client",
            "preview",
            "all",
            "--project",
            dot_str,
            "--json",
        ],
        &[],
    );
    assert_eq!(prev_dot["batch_executable"], false, "{prev_dot}");
    assert!(
        prev_dot["batch_conflicts"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("shadow"),
        "{prev_dot}"
    );
    assert!(!dot_proj.path().join("opencode.jsonc").exists());
    assert!(
        !run_cli(&["mcp-client", "connect", "all", "--project", dot_str], &[])
            .status
            .success()
    );
    assert!(!dot_proj.path().join("opencode.jsonc").exists());
    assert_eq!(fs::read_to_string(&dot_file).unwrap(), orig_root_json);

    let prev_dot_ow = run_json(
        &[
            "mcp-client",
            "preview",
            "openwork",
            "--project",
            dot_str,
            "--json",
        ],
        &[],
    );
    assert_eq!(prev_dot_ow["batch_executable"], true, "{prev_dot_ow}");
    assert_eq!(prev_dot_ow["clients"][0]["would_write"], true);
    let conn_dot_ow = run_json(
        &[
            "mcp-client",
            "connect",
            "openwork",
            "--project",
            dot_str,
            "--json",
        ],
        &[],
    );
    assert_eq!(conn_dot_ow["clients"][0]["status"], "added");
    assert_eq!(
        canon_no_verbatim(Path::new(
            conn_dot_ow["clients"][0]["path"].as_str().unwrap()
        )),
        canon_no_verbatim(&dot_file)
    );

    // 4. Separate directories & `--home` batch: NO conflict!
    let dir_ow = tempfile::tempdir().unwrap();
    let dir_oc = tempfile::tempdir().unwrap();
    let iso_home = tempfile::tempdir().unwrap();

    let prev_sep_ow = run_json(
        &[
            "mcp-client",
            "preview",
            "openwork",
            "--project",
            dir_ow.path().to_str().unwrap(),
            "--json",
        ],
        &[],
    );
    let prev_sep_oc = run_json(
        &[
            "mcp-client",
            "preview",
            "opencode",
            "--project",
            dir_oc.path().to_str().unwrap(),
            "--json",
        ],
        &[],
    );
    assert_eq!(prev_sep_ow["batch_executable"], true);
    assert_eq!(prev_sep_ow["clients"][0]["would_write"], true);
    assert_eq!(prev_sep_oc["batch_executable"], true);
    assert_eq!(prev_sep_oc["clients"][0]["would_write"], true);
    assert!(
        run_json(
            &[
                "mcp-client",
                "connect",
                "openwork",
                "--project",
                dir_ow.path().to_str().unwrap(),
                "--json",
            ],
            &[],
        )["clients"][0]["status"]
            == "added"
    );
    assert!(
        run_json(
            &[
                "mcp-client",
                "connect",
                "opencode",
                "--project",
                dir_oc.path().to_str().unwrap(),
                "--json",
            ],
            &[],
        )["clients"][0]["status"]
            == "added"
    );

    // `--home <ISO_HOME>`: openwork is unsupported_in_scope, other 5 clients have distinct paths,
    // so `preview all --home` reports `batch_executable: true` and `connect all --home` succeeds.
    let iso_str = iso_home.path().to_str().unwrap();
    let prev_home = run_json(
        &["--home", iso_str, "mcp-client", "preview", "all", "--json"],
        &[],
    );
    assert_eq!(prev_home["batch_executable"], true, "{prev_home}");
    assert_eq!(prev_home["batch_conflicts"], json!([]));
    for item in prev_home["clients"].as_array().unwrap() {
        if item["client"] == "openwork" {
            assert_eq!(item["status"], "unsupported_in_scope");
            assert_eq!(item["would_write"], false);
        } else {
            assert_eq!(item["status"], "added", "{item}");
            assert_eq!(item["would_write"], true, "{item}");
        }
    }
    assert!(fs::read_dir(iso_home.path()).unwrap().next().is_none());
    let conn_home = run_json(
        &["--home", iso_str, "mcp-client", "connect", "all", "--json"],
        &[],
    );
    for item in conn_home["clients"].as_array().unwrap() {
        if item["client"] != "openwork" {
            assert_eq!(item["status"], "added", "{item}");
        }
    }

    // 5. A single client conflict inside `--home` batch ALSO marks `batch_executable: false`
    //    and suppresses `would_write` across sibling clients in `preview all`.
    let blocked_home = tempfile::tempdir().unwrap();
    let blocked_str = blocked_home.path().to_str().unwrap();
    fs::write(
        blocked_home.path().join(".claude.json"),
        "{\"mcpServers\":{\"magpie-rust\":{\"command\":\"custom-user\",\"args\":[\"serve\"]}}}\n",
    )
    .unwrap();
    let prev_blocked = run_json(
        &[
            "--home",
            blocked_str,
            "mcp-client",
            "preview",
            "all",
            "--json",
        ],
        &[],
    );
    assert_eq!(prev_blocked["batch_executable"], false, "{prev_blocked}");
    for item in prev_blocked["clients"].as_array().unwrap() {
        assert_eq!(item["would_write"], false, "{item}");
        let name = item["client"].as_str().unwrap();
        if name == "claude" {
            assert_eq!(item["status"], "conflict", "{item}");
        } else if name != "openwork" {
            assert_eq!(item["blocked_by_batch_conflict"], true, "{item}");
            assert_eq!(item["would_write_individually"], true, "{item}");
        }
    }
}

#[test]
fn inline_non_empty_jsonc_objects_roundtrip_byte_exact_and_preserve_user_edits_across_clients() {
    let cases: &[(&str, &str, &[u8])] = &[
        // Exact project-inline.py OpenWork regression (CRLF + comment + single-line non-empty mcp)
        (
            "openwork",
            "opencode.jsonc",
            b"{\r\n  // workspace header\r\n  \"mcp\": {\"pinned\": {\"type\":\"local\",\"command\":[\"test\"]}},\r\n  \"custom\": {\"keep\":true}\r\n}\r\n",
        ),
        // OpenWork with LF, trailing comma, and block comment inside single-line mcp
        (
            "openwork",
            "opencode.jsonc",
            b"{\n  \"mcp\": { \"pinned\": {\"type\":\"local\",\"command\":[\"test\"]}, /* keep */ },\n  \"custom\": {\"keep\":true}\n}\n",
        ),
        // OpenCode v2 inline `mcp.servers` with CRLF
        (
            "opencode",
            "opencode.jsonc",
            b"{\r\n  // opencode header\r\n  \"mcp\": {\"servers\": {\"pinned\": {\"type\":\"local\",\"command\":[\"test\"]}}},\r\n  \"custom\": {\"keep\":true}\r\n}\r\n",
        ),
        // Claude project `.mcp.json` single-line non-empty `mcpServers` with CRLF
        (
            "claude",
            ".mcp.json",
            b"{\r\n  \"mcpServers\": {\"pinned\": {\"command\":\"test\",\"args\":[]}}\r\n}\r\n",
        ),
        // Gemini project `.gemini/settings.json` single-line non-empty `mcpServers` with LF
        (
            "gemini",
            ".gemini/settings.json",
            b"{\n  \"theme\": \"dark\",\n  \"mcpServers\": {\"pinned\": {\"command\":\"test\",\"args\":[]}}\n}\n",
        ),
        // Cursor project `.cursor/mcp.json` single-line non-empty `mcpServers` with no trailing LF
        (
            "cursor",
            ".cursor/mcp.json",
            b"{\"mcpServers\": {\"pinned\": {\"command\":\"test\",\"args\":[]}}}",
        ),
    ];

    for (idx, (client, rel_path, original)) in cases.iter().enumerate() {
        let base = tempfile::tempdir().unwrap();
        let home = base.path().join("home");
        let home2 = base.path().join("home2");
        let project = base.path().join("project");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&home2).unwrap();
        fs::create_dir_all(&project).unwrap();

        let cfg = project.join(rel_path);
        if let Some(parent) = cfg.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&cfg, original).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&cfg, fs::Permissions::from_mode(0o640)).unwrap();
        }

        let home_str = home.to_str().unwrap();
        let home2_str = home2.to_str().unwrap();
        let proj_str = project.to_str().unwrap();

        // Preview leaves original bytes completely untouched.
        let prev = run_json(
            &[
                "--home",
                home_str,
                "mcp-client",
                "preview",
                client,
                "--project",
                proj_str,
                "--json",
            ],
            &[],
        );
        assert_eq!(prev["clients"][0]["status"], "added", "case {idx} {client}");
        assert_eq!(fs::read(&cfg).unwrap(), *original, "case {idx} {client}");

        // Connect -> verify status -> immediate disconnect restores EXACT bytes and mode!
        let conn = run_json(
            &[
                "--home",
                home_str,
                "mcp-client",
                "connect",
                client,
                "--project",
                proj_str,
                "--json",
            ],
            &[],
        );
        assert_eq!(conn["clients"][0]["status"], "added", "case {idx} {client}");

        let st = run_json(
            &[
                "--home",
                home_str,
                "mcp-client",
                "status",
                client,
                "--project",
                proj_str,
                "--json",
            ],
            &[],
        );
        assert_eq!(
            st["clients"][0]["status"], "connected",
            "case {idx} {client}"
        );

        let disc = run_json(
            &[
                "--home",
                home_str,
                "mcp-client",
                "disconnect",
                client,
                "--project",
                proj_str,
                "--json",
            ],
            &[],
        );
        assert_eq!(
            disc["clients"][0]["status"], "removed",
            "case {idx} {client}"
        );
        assert_eq!(
            fs::read(&cfg).unwrap(),
            *original,
            "byte-exact immediate roundtrip failed on case {idx} ({client})"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&cfg).unwrap().permissions().mode() & 0o777,
                0o640,
                "mode changed on case {idx} ({client})"
            );
        }

        // Connect -> update --home -> user edits sibling field -> disconnect preserves user edit!
        let _ = run_json(
            &[
                "--home",
                home_str,
                "mcp-client",
                "connect",
                client,
                "--project",
                proj_str,
                "--json",
            ],
            &[],
        );
        let upd = run_json(
            &[
                "--home",
                home2_str,
                "mcp-client",
                "connect",
                client,
                "--project",
                proj_str,
                "--json",
            ],
            &[],
        );
        assert_eq!(
            upd["clients"][0]["status"], "updated",
            "case {idx} {client}"
        );
        let edited = fs::read_to_string(&cfg)
            .unwrap()
            .replace("\"pinned\"", "\"pinned_edited\"");
        fs::write(&cfg, edited).unwrap();

        let disc2 = run_json(
            &[
                "--home",
                home2_str,
                "mcp-client",
                "disconnect",
                client,
                "--project",
                proj_str,
                "--json",
            ],
            &[],
        );
        assert_eq!(
            disc2["clients"][0]["status"], "removed",
            "case {idx} {client}"
        );
        let expected_after_edit = String::from_utf8(original.to_vec())
            .unwrap()
            .replace("\"pinned\"", "\"pinned_edited\"");
        assert_eq!(
            fs::read_to_string(&cfg).unwrap(),
            expected_after_edit,
            "user edit not preserved byte-exact on case {idx} ({client})"
        );
    }
}

#[test]
fn preserves_colon_comments_and_preexisting_empty_containers_and_empty_roots_across_update_and_disconnect()
 {
    // 1. Pre-existing empty `mcp` / `mcp.servers` / `mcpServers` objects AND empty roots
    //    must retain their exact original bytes and 0o640 permissions after both immediate
    //    disconnect AND update -> disconnect!
    let empty_cases: &[(&str, &str, &[u8])] = &[
        ("openwork", "opencode.jsonc", b"{\"mcp\":{}}\n"),
        ("openwork", "opencode.jsonc", b"{\"mcp\":{  }}\n"),
        ("openwork", "opencode.jsonc", b"{\"mcp\":{\n  }}\n"),
        ("openwork", "opencode.jsonc", b"{\"mcp\":{}}\r\n"),
        ("openwork", "opencode.jsonc", b"{}"),
        ("openwork", "opencode.jsonc", b"{  }"),
        ("openwork", "opencode.jsonc", b"{\n}\n"),
        ("opencode", "opencode.jsonc", b"{\"mcp\":{}}\n"),
        (
            "opencode",
            "opencode.jsonc",
            b"{\"mcp\":{\"servers\":{  }}}\n",
        ),
        ("claude", ".mcp.json", b"{\"mcpServers\":{  }}\n"),
        ("gemini", ".gemini/settings.json", b"{\"mcpServers\":{}}\n"),
        ("cursor", ".cursor/mcp.json", b"{\"mcpServers\":{\n  }}\n"),
    ];

    for (idx, (client, rel_path, original)) in empty_cases.iter().enumerate() {
        let base = tempfile::tempdir().unwrap();
        let home = base.path().join("home");
        let home2 = base.path().join("home2");
        let project = base.path().join("project");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&home2).unwrap();
        fs::create_dir_all(&project).unwrap();

        let cfg = project.join(rel_path);
        if let Some(parent) = cfg.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&cfg, original).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&cfg, fs::Permissions::from_mode(0o640)).unwrap();
        }

        let h1 = home.to_str().unwrap();
        let h2 = home2.to_str().unwrap();
        let proj = project.to_str().unwrap();

        // Immediate connect -> disconnect
        assert_eq!(
            run_json(
                &[
                    "--home",
                    h1,
                    "mcp-client",
                    "connect",
                    client,
                    "--project",
                    proj,
                    "--json"
                ],
                &[]
            )["clients"][0]["status"],
            "added"
        );
        assert_eq!(
            run_json(
                &[
                    "--home",
                    h1,
                    "mcp-client",
                    "disconnect",
                    client,
                    "--project",
                    proj,
                    "--json"
                ],
                &[]
            )["clients"][0]["status"],
            "removed"
        );
        assert_eq!(
            fs::read(&cfg).unwrap(),
            *original,
            "empty case {idx} ({client}) immediate roundtrip failed"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&cfg).unwrap().permissions().mode() & 0o777,
                0o640,
                "empty case {idx} ({client}) mode changed"
            );
        }

        // Connect -> update --home -> disconnect (ensures boolean metadata flags survive update!)
        assert_eq!(
            run_json(
                &[
                    "--home",
                    h1,
                    "mcp-client",
                    "connect",
                    client,
                    "--project",
                    proj,
                    "--json"
                ],
                &[]
            )["clients"][0]["status"],
            "added"
        );
        assert_eq!(
            run_json(
                &[
                    "--home",
                    h2,
                    "mcp-client",
                    "connect",
                    client,
                    "--project",
                    proj,
                    "--json"
                ],
                &[]
            )["clients"][0]["status"],
            "updated"
        );
        assert_eq!(
            run_json(
                &[
                    "--home",
                    h2,
                    "mcp-client",
                    "disconnect",
                    client,
                    "--project",
                    proj,
                    "--json"
                ],
                &[]
            )["clients"][0]["status"],
            "removed"
        );
        assert_eq!(
            fs::read(&cfg).unwrap(),
            *original,
            "empty case {idx} ({client}) update+disconnect roundtrip failed"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&cfg).unwrap().permissions().mode() & 0o777,
                0o640,
                "empty case {idx} ({client}) mode changed after update"
            );
        }
    }

    // 2. User comment inserted between `"magpie-rust":` and `{` (both compact inline and multiline)
    //    must survive both direct disconnect AND update -> disconnect, while keeping 0o640 mode!
    for (name, original) in [
        (
            "compact",
            "{\"mcp\":{\"pinned\":{\"type\":\"local\",\"command\":[\"test\"]}}}",
        ),
        (
            "multiline",
            "{\n  \"mcp\": {\n    \"pinned\":{\"type\":\"local\",\"command\":[\"test\"]} // keep\n  }\n}\n",
        ),
    ] {
        for do_update in [false, true] {
            let base = tempfile::tempdir().unwrap();
            let home1 = base.path().join("home1");
            let home2 = base.path().join("home2");
            let project = base.path().join("project");
            fs::create_dir_all(&home1).unwrap();
            fs::create_dir_all(&home2).unwrap();
            fs::create_dir_all(&project).unwrap();
            let cfg = project.join("opencode.jsonc");
            fs::write(&cfg, original).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&cfg, fs::Permissions::from_mode(0o640)).unwrap();
            }

            let h1 = home1.to_str().unwrap();
            let h2 = home2.to_str().unwrap();
            let proj = project.to_str().unwrap();

            assert_eq!(
                run_json(
                    &[
                        "--home",
                        h1,
                        "mcp-client",
                        "connect",
                        "openwork",
                        "--project",
                        proj,
                        "--json"
                    ],
                    &[]
                )["clients"][0]["status"],
                "added"
            );
            let with_colon_comment = fs::read_to_string(&cfg)
                .unwrap()
                .replace("\"magpie-rust\":", "\"magpie-rust\": /* 用户新增 */ ");
            fs::write(&cfg, &with_colon_comment).unwrap();

            let disc_home = if do_update {
                assert_eq!(
                    run_json(
                        &[
                            "--home",
                            h2,
                            "mcp-client",
                            "connect",
                            "openwork",
                            "--project",
                            proj,
                            "--json"
                        ],
                        &[]
                    )["clients"][0]["status"],
                    "updated"
                );
                h2
            } else {
                h1
            };

            assert_eq!(
                run_json(
                    &[
                        "--home",
                        disc_home,
                        "mcp-client",
                        "disconnect",
                        "openwork",
                        "--project",
                        proj,
                        "--json"
                    ],
                    &[]
                )["clients"][0]["status"],
                "removed"
            );
            let after = fs::read_to_string(&cfg).unwrap();
            assert_eq!(
                after.matches("/* 用户新增 */").count(),
                1,
                "{name} update={do_update}: {after:?}"
            );
            assert!(
                !after.contains("magpie-rust"),
                "{name} update={do_update}: {after:?}"
            );
            assert!(
                after.contains("\"pinned\""),
                "{name} update={do_update}: {after:?}"
            );
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(
                    fs::metadata(&cfg).unwrap().permissions().mode() & 0o777,
                    0o640
                );
            }
        }
    }
}

#[test]
fn deskdive_guide_preserves_local_confirmation_and_matches_upstream_formats() {
    let guide = run_json(&["mcp-client", "deskdive-guide", "--json"], &[]);
    assert_eq!(
        guide["deskdive_reference_version"],
        "lymvista/DeskDive v0.5.2"
    );
    assert_eq!(
        guide["openwork_reference_version"],
        "different-ai/openwork v0.18.83"
    );
    assert_eq!(guide["upstream_mcp_command"], "deskdive mcp");
    assert_eq!(
        guide["magpie_add_command"],
        "magpie-rust mcp add deskdive -- deskdive mcp"
    );
    let boundaries = guide["local_confirmation_boundary"].as_array().unwrap();
    assert!(
        boundaries
            .iter()
            .any(|v| v.as_str().unwrap_or_default().contains("Confirm"))
    );

    let clients = guide["clients"].as_array().unwrap();
    assert_eq!(clients.len(), 6);
    let ow = clients.iter().find(|c| c["client"] == "openwork").unwrap();
    let ow_snippet: Value = serde_json::from_str(ow["snippet"].as_str().unwrap()).unwrap();
    assert_eq!(ow_snippet["mcp"]["deskdive"]["type"], "local");
    assert_eq!(
        ow_snippet["mcp"]["deskdive"]["command"],
        json!(["deskdive", "mcp"])
    );

    let oc = clients.iter().find(|c| c["client"] == "opencode").unwrap();
    let oc_snippet: Value = serde_json::from_str(oc["snippet"].as_str().unwrap()).unwrap();
    assert_eq!(oc_snippet["mcp"]["servers"]["deskdive"]["type"], "local");
    assert_eq!(
        oc_snippet["mcp"]["servers"]["deskdive"]["command"],
        json!(["deskdive", "mcp"])
    );

    let gemini = clients.iter().find(|c| c["client"] == "gemini").unwrap();
    let gemini_snippet: Value = serde_json::from_str(gemini["snippet"].as_str().unwrap()).unwrap();
    assert!(
        gemini_snippet["mcpServers"]["deskdive"]
            .get("trust")
            .is_none()
    );
}

#[test]
fn status_separates_registration_from_visible_servers_and_runtime() {
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let h = home.path().to_str().unwrap();
    let p = project.path().to_str().unwrap();
    let report = |client: &str| {
        run_json(
            &[
                "--home",
                h,
                "mcp-client",
                "status",
                client,
                "--project",
                p,
                "--json",
            ],
            &[],
        )["clients"][0]
            .clone()
    };
    let human = |client: &str| {
        let out = run_cli(
            &["--home", h, "mcp-client", "status", client, "--project", p],
            &[],
        );
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap()
    };
    for client in ["claude", "cursor"] {
        run_json(
            &[
                "--home",
                h,
                "mcp-client",
                "connect",
                client,
                "--project",
                p,
                "--json",
            ],
            &[],
        );
        let row = report(client);
        assert_eq!(row["status"], "connected");
        assert_eq!(row["connected"], true);
        assert_eq!(row["runtime_checked"], false);
        assert_eq!(row["visible_servers"], 0);
    }
    let config = home.path().join(".config/magpie-rust/mcp.json");
    assert!(!config.exists());
    let add = run_cli(
        &[
            "--home",
            h,
            "mcp",
            "add",
            "math",
            "--client",
            "claude",
            "--",
            "not-an-executable-for-status",
            "PRIVATE_ARG",
        ],
        &[],
    );
    assert!(add.status.success(), "{:?}", add.stderr);
    let original = fs::read(&config).unwrap();
    assert_eq!(report("claude")["visible_servers"], 1);
    assert_eq!(report("cursor")["visible_servers"], 0);
    assert!(human("cursor").contains("No enabled MCP servers"));
    let msg = human("claude");
    assert!(msg.contains("configured") && msg.contains("approval") && msg.contains("not checked"));
    assert!(!msg.contains("PRIVATE_ARG"));
    assert_eq!(original, fs::read(&config).unwrap());
    assert!(
        run_cli(&["--home", h, "mcp", "disable", "math"], &[])
            .status
            .success()
    );
    assert_eq!(report("claude")["visible_servers"], 0);
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(config.with_file_name("mcp.lock"))
        .unwrap();
    fs2::FileExt::lock_exclusive(&lock).unwrap();
    assert_eq!(report("claude")["visible_servers"], Value::Null);
    drop(lock);
    assert_eq!(report("claude")["visible_servers"], 0);
    fs::write(&config, b"PRIVATE_DATA").unwrap();
    let row = report("claude");
    assert_eq!(row["visible_servers"], Value::Null);
    assert_eq!(row["status"], "connected");
    assert!(!row.to_string().contains("PRIVATE_DATA"));
    assert!(human("claude").contains("visibility unknown"));
    assert_eq!(fs::read(config).unwrap(), b"PRIVATE_DATA");
}
