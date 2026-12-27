//! Comprehensive integration tests for `magpie-rust mcp-client` integrated with `magpie-rust mcp`.

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::OnceLock,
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

fn default_isolated_user_env() -> (&'static Path, &'static Path) {
    static ISOLATED: OnceLock<(tempfile::TempDir, PathBuf, PathBuf)> = OnceLock::new();
    let (_, home, tmp) = ISOLATED.get_or_init(|| {
        let root = tempfile::tempdir().expect("create isolated test user root");
        let home = root.path().join("user-home");
        let tmp = root.path().join("user-tmp");
        fs::create_dir_all(&home).expect("create isolated test user home");
        fs::create_dir_all(&tmp).expect("create isolated test user tmp");
        (root, home, tmp)
    });
    (home.as_path(), tmp.as_path())
}

fn apply_isolated_user_env(cmd: &mut Command, user_home: &Path, user_tmp: &Path) {
    for (k, _) in std::env::vars() {
        if k.starts_with("MAGPIE_RUST_") {
            cmd.env_remove(k);
        }
    }
    for key in [
        "XDG_CONFIG_HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
        "XDG_DATA_HOME",
        "APPDATA",
        "LOCALAPPDATA",
    ] {
        cmd.env_remove(key);
    }
    cmd.env("HOME", user_home);
    cmd.env("USERPROFILE", user_home);
    cmd.env("TMPDIR", user_tmp);
    cmd.env("TMP", user_tmp);
    cmd.env("TEMP", user_tmp);
}

fn run_cli_in_with_removes(
    cwd: Option<&Path>,
    args: &[&str],
    env_overrides: &[(&str, &str)],
    env_removes: &[&str],
) -> Output {
    let mut cmd = Command::new(magpie_bin());
    let (default_home, default_tmp) = default_isolated_user_env();
    apply_isolated_user_env(&mut cmd, default_home, default_tmp);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    for (k, v) in env_overrides {
        cmd.env(k, v);
    }
    for k in env_removes {
        cmd.env_remove(k);
    }
    cmd.args(args)
        .output()
        .expect("failed to execute magpie-rust")
}

fn run_cli_in(cwd: Option<&Path>, args: &[&str], env_overrides: &[(&str, &str)]) -> Output {
    run_cli_in_with_removes(cwd, args, env_overrides, &[])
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
    let (default_home, default_tmp) = default_isolated_user_env();
    let mut child_cmd = Command::new(&saved_cmd);
    apply_isolated_user_env(&mut child_cmd, default_home, default_tmp);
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
        let (default_home, default_tmp) = default_isolated_user_env();
        let mut child_cmd = Command::new(&exec_cmd);
        apply_isolated_user_env(&mut child_cmd, default_home, default_tmp);
        let mut child = child_cmd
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
    let iso_user_home = root.path().join("iso-user-home");
    let iso_user_tmp = root.path().join("iso-user-tmp");
    fs::create_dir_all(&cellar_old).unwrap();
    fs::create_dir_all(&cellar_new).unwrap();
    fs::create_dir_all(&brew_bin).unwrap();
    fs::create_dir_all(&iso_user_home).unwrap();
    fs::create_dir_all(&iso_user_tmp).unwrap();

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
        apply_isolated_user_env(&mut cmd, &iso_user_home, &iso_user_tmp);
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
        apply_isolated_user_env(&mut st_cmd, &iso_user_home, &iso_user_tmp);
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
        apply_isolated_user_env(&mut disc_cmd, &iso_user_home, &iso_user_tmp);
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
    apply_isolated_user_env(&mut v1_cmd, &iso_user_home, &iso_user_tmp);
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
    apply_isolated_user_env(&mut st_cmd, &iso_user_home, &iso_user_tmp);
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
    apply_isolated_user_env(&mut mig_cmd, &iso_user_home, &iso_user_tmp);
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

#[cfg(unix)]
#[test]
fn project_state_persists_across_tmpdir_changes_home_switches_and_binary_upgrades() {
    use std::os::unix::fs::PermissionsExt;

    let root = tempfile::tempdir().unwrap();
    let user_home = root.path().join("user-home");
    let xdg_dir = root.path().join("custom-xdg");
    let home_a = root.path().join("state-home-a");
    let home_b = root.path().join("state-home-b");
    let tmp1 = root.path().join("tmp-session-1");
    let tmp2 = root.path().join("tmp-session-2");
    let tmp3 = root.path().join("tmp-session-3");
    let proj = root.path().join("proj-main");
    let proj_xdg = root.path().join("proj-xdg");
    let bin_v1_dir = root.path().join("bin-v1");
    let bin_v2_dir = root.path().join("bin-v2");
    for d in [
        &user_home,
        &xdg_dir,
        &home_a,
        &home_b,
        &tmp1,
        &tmp2,
        &tmp3,
        &proj,
        &proj_xdg,
        &bin_v1_dir,
        &bin_v2_dir,
    ] {
        fs::create_dir_all(d).unwrap();
    }

    let bin_v1 = bin_v1_dir.join("magpie-rust");
    let bin_v2 = bin_v2_dir.join("magpie-rust");
    copy_executable_atomic(magpie_bin(), &bin_v1);
    copy_executable_atomic(magpie_bin(), &bin_v2);

    let home_a_str = home_a.to_str().unwrap();
    let home_b_str = home_b.to_str().unwrap();
    let proj_str = proj.to_str().unwrap();

    // 1. Connect claude and codex with bin_v1, --home A, --project proj under TMPDIR=tmp1.
    for client in ["claude", "codex"] {
        let mut cmd = Command::new(&bin_v1);
        apply_isolated_user_env(&mut cmd, &user_home, &tmp1);
        cmd.args([
            "--home",
            home_a_str,
            "mcp-client",
            "connect",
            client,
            "--project",
            proj_str,
            "--json",
        ]);
        let out = output_retry_etxtbsy(&mut cmd);
        assert!(
            out.status.success(),
            "connect {client} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let res: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(res["clients"][0]["status"], "added", "{res}");
    }

    // Locks & ownership records MUST live in user_home/.config/magpie-rust/locks (0700 / 0600),
    // NEVER in tmp1, NEVER in proj, and NEVER in --home A.
    assert!(
        !tmp1.join("magpie-rust-mcp-locks").exists(),
        "project metadata must not be written into TMPDIR"
    );
    assert!(
        !home_a
            .join(".config")
            .join("magpie-rust")
            .join("locks")
            .exists(),
        "project metadata must live in current user state dir, not --home"
    );
    let locks_dir = user_home.join(".config").join("magpie-rust").join("locks");
    assert!(
        locks_dir.is_dir(),
        "expected stable locks dir at {}",
        locks_dir.display()
    );
    assert_eq!(
        fs::metadata(&locks_dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
    let mut state_count = 0usize;
    for entry in fs::read_dir(&locks_dir).unwrap() {
        let p = entry.unwrap().path();
        let name = p.file_name().and_then(|s| s.to_str()).unwrap();
        if name.starts_with("mcp-created-") && name.ends_with(".json") {
            state_count += 1;
            assert_eq!(
                fs::metadata(&p).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }
    assert_eq!(state_count, 2, "expected 2 binding state files");

    // 2. Under a brand-new TMPDIR=tmp2 (simulating reboot / temp purge), same binary + --home A
    // still sees connected status, and switching --home A -> --home B migrates cleanly.
    let mut st_cmd = Command::new(&bin_v1);
    apply_isolated_user_env(&mut st_cmd, &user_home, &tmp2);
    st_cmd.args([
        "--home",
        home_a_str,
        "mcp-client",
        "status",
        "claude",
        "--project",
        proj_str,
        "--json",
    ]);
    let st_out = output_retry_etxtbsy(&mut st_cmd);
    assert!(st_out.status.success());
    let st: Value = serde_json::from_slice(&st_out.stdout).unwrap();
    assert_eq!(st["clients"][0]["status"], "connected", "{st}");
    assert_eq!(st["clients"][0]["connected"], true, "{st}");

    let mut switch_cmd = Command::new(&bin_v1);
    apply_isolated_user_env(&mut switch_cmd, &user_home, &tmp2);
    switch_cmd.args([
        "--home",
        home_b_str,
        "mcp-client",
        "connect",
        "claude",
        "--project",
        proj_str,
        "--json",
    ]);
    let switch_out = output_retry_etxtbsy(&mut switch_cmd);
    assert!(
        switch_out.status.success(),
        "switching --home A -> B failed: {}",
        String::from_utf8_lossy(&switch_out.stderr)
    );
    let sw: Value = serde_json::from_slice(&switch_out.stdout).unwrap();
    assert_eq!(sw["clients"][0]["status"], "updated", "{sw}");
    let (_, claude_args) = parse_written_entry(
        "claude",
        &fs::read_to_string(proj.join(".mcp.json")).unwrap(),
    );
    assert_eq!(
        claude_args,
        vec![
            "--home",
            canon_no_verbatim(&home_b).to_str().unwrap(),
            "mcp",
            "serve",
            "--client",
            "claude",
        ]
    );

    // 3. Remove bin_v1 (binary relocation/upgrade) and switch to TMPDIR=tmp3:
    // - claude (--home B) upgrades cleanly via connect then disconnects cleanly.
    // - codex (--home A) disconnects directly with bin_v2 without needing prior connect.
    fs::remove_dir_all(&bin_v1_dir).unwrap();

    let mut st_v2 = Command::new(&bin_v2);
    apply_isolated_user_env(&mut st_v2, &user_home, &tmp3);
    st_v2.args([
        "--home",
        home_b_str,
        "mcp-client",
        "status",
        "claude",
        "--project",
        proj_str,
        "--json",
    ]);
    let st_v2_out = output_retry_etxtbsy(&mut st_v2);
    let st_v2_val: Value = serde_json::from_slice(&st_v2_out.stdout).unwrap();
    assert_eq!(
        st_v2_val["clients"][0]["status"], "connected_outdated",
        "{st_v2_val}"
    );

    let mut upg_v2 = Command::new(&bin_v2);
    apply_isolated_user_env(&mut upg_v2, &user_home, &tmp3);
    upg_v2.args([
        "--home",
        home_b_str,
        "mcp-client",
        "connect",
        "claude",
        "--project",
        proj_str,
        "--json",
    ]);
    let upg_out = output_retry_etxtbsy(&mut upg_v2);
    assert!(
        upg_out.status.success(),
        "binary upgrade under new TMPDIR failed: {}",
        String::from_utf8_lossy(&upg_out.stderr)
    );
    let upg_val: Value = serde_json::from_slice(&upg_out.stdout).unwrap();
    assert_eq!(upg_val["clients"][0]["status"], "updated", "{upg_val}");

    let mut disc_claude = Command::new(&bin_v2);
    apply_isolated_user_env(&mut disc_claude, &user_home, &tmp3);
    disc_claude.args([
        "--home",
        home_b_str,
        "mcp-client",
        "disconnect",
        "claude",
        "--project",
        proj_str,
        "--json",
    ]);
    let disc_claude_out = output_retry_etxtbsy(&mut disc_claude);
    assert!(disc_claude_out.status.success());
    let disc_claude_val: Value = serde_json::from_slice(&disc_claude_out.stdout).unwrap();
    assert_eq!(disc_claude_val["clients"][0]["status"], "removed");
    assert_eq!(disc_claude_val["clients"][0]["file_removed"], true);
    assert!(!proj.join(".mcp.json").exists());

    // Direct disconnect of codex with bin_v2 + SAME --home A under new TMPDIR=tmp3 succeeds!
    let mut disc_codex = Command::new(&bin_v2);
    apply_isolated_user_env(&mut disc_codex, &user_home, &tmp3);
    disc_codex.args([
        "--home",
        home_a_str,
        "mcp-client",
        "disconnect",
        "codex",
        "--project",
        proj_str,
        "--json",
    ]);
    let disc_codex_out = output_retry_etxtbsy(&mut disc_codex);
    assert!(
        disc_codex_out.status.success(),
        "direct disconnect after binary upgrade failed: {}",
        String::from_utf8_lossy(&disc_codex_out.stderr)
    );
    assert!(!proj.join(".codex").join("config.toml").exists());

    // 4. Explicit XDG_CONFIG_HOME stores project locks & state under $XDG_CONFIG_HOME/magpie-rust/locks.
    let xdg_res = run_json(
        &[
            "--home",
            home_a_str,
            "mcp-client",
            "connect",
            "cursor",
            "--project",
            proj_xdg.to_str().unwrap(),
            "--json",
        ],
        &[
            ("HOME", user_home.to_str().unwrap()),
            ("XDG_CONFIG_HOME", xdg_dir.to_str().unwrap()),
            ("TMPDIR", tmp1.to_str().unwrap()),
        ],
    );
    assert_eq!(xdg_res["clients"][0]["status"], "added");
    assert!(xdg_dir.join("magpie-rust").join("locks").is_dir());
    let xdg_st = run_json(
        &[
            "--home",
            home_a_str,
            "mcp-client",
            "status",
            "cursor",
            "--project",
            proj_xdg.to_str().unwrap(),
            "--json",
        ],
        &[
            ("HOME", user_home.to_str().unwrap()),
            ("XDG_CONFIG_HOME", xdg_dir.to_str().unwrap()),
            ("TMPDIR", tmp2.to_str().unwrap()),
        ],
    );
    assert_eq!(xdg_st["clients"][0]["status"], "connected");
}

#[test]
fn wrong_home_disconnect_is_blocked_for_single_and_all_until_migrated() {
    let root = tempfile::tempdir().unwrap();
    let user_home = root.path().join("user-home");
    let home_a = root.path().join("home A");
    let home_b = root.path().join("home B");
    let tmp = root.path().join("tmp");
    let proj_main = root.path().join("proj-main");
    let proj_ow = root.path().join("proj-openwork");
    let proj_default = root.path().join("proj-default");
    for d in [
        &user_home,
        &home_a,
        &home_b,
        &tmp,
        &proj_main,
        &proj_ow,
        &proj_default,
    ] {
        fs::create_dir_all(d).unwrap();
    }

    let env = [
        ("HOME", user_home.to_str().unwrap()),
        ("TMPDIR", tmp.to_str().unwrap()),
    ];
    let home_a_str = home_a.to_str().unwrap();
    let home_b_str = home_b.to_str().unwrap();
    let home_a_canon = canon_no_verbatim(&home_a);
    let home_a_canon_str = home_a_canon.to_str().unwrap();
    let proj_main_str = proj_main.to_str().unwrap();
    let proj_ow_str = proj_ow.to_str().unwrap();
    let proj_default_str = proj_default.to_str().unwrap();

    // Connect 5 non-colliding project clients under --home A in proj_main, and openwork in proj_ow.
    for client in ["opencode", "claude", "codex", "gemini", "cursor"] {
        let res = run_json(
            &[
                "--home",
                home_a_str,
                "mcp-client",
                "connect",
                client,
                "--project",
                proj_main_str,
                "--json",
            ],
            &env,
        );
        assert_eq!(res["clients"][0]["status"], "added", "{client}");
    }
    let ow_res = run_json(
        &[
            "--home",
            home_a_str,
            "mcp-client",
            "connect",
            "openwork",
            "--project",
            proj_ow_str,
            "--json",
        ],
        &env,
    );
    assert_eq!(ow_res["clients"][0]["status"], "added");

    let tracked_files = [
        proj_main.join("opencode.jsonc"),
        proj_main.join(".mcp.json"),
        proj_main.join(".codex").join("config.toml"),
        proj_main.join(".gemini").join("settings.json"),
        proj_main.join(".cursor").join("mcp.json"),
    ];
    let snapshots: Vec<Vec<u8>> = tracked_files.iter().map(|p| fs::read(p).unwrap()).collect();
    let ow_file = proj_ow.join("opencode.jsonc");
    let ow_snapshot = fs::read(&ow_file).unwrap();

    // 1. Single-client disconnect with wrong --home B MUST fail and explain switching back to --home A.
    for client in ["opencode", "claude", "codex", "gemini", "cursor"] {
        let out = run_cli(
            &[
                "--home",
                home_b_str,
                "mcp-client",
                "disconnect",
                client,
                "--project",
                proj_main_str,
            ],
            &env,
        );
        assert!(
            !out.status.success(),
            "wrong --home B disconnect must fail for {client}"
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains(home_a_canon_str),
            "{client}: stderr must tell user how to switch back to original home ({home_a_canon_str}), got: {stderr}"
        );
    }

    // 2. Single-client disconnect WITHOUT --home on a --home A project MUST also fail.
    let no_home_disc = run_cli(
        &[
            "mcp-client",
            "disconnect",
            "codex",
            "--project",
            proj_main_str,
        ],
        &env,
    );
    assert!(!no_home_disc.status.success());
    let no_home_stderr = String::from_utf8_lossy(&no_home_disc.stderr);
    assert!(
        no_home_stderr.contains(home_a_canon_str),
        "{no_home_stderr}"
    );

    // 3. Batch `disconnect all` with wrong --home B or without --home MUST fail with ZERO writes!
    let batch_b = run_cli(
        &[
            "--home",
            home_b_str,
            "mcp-client",
            "disconnect",
            "all",
            "--project",
            proj_main_str,
        ],
        &env,
    );
    assert!(!batch_b.status.success());
    let batch_b_stderr = String::from_utf8_lossy(&batch_b.stderr);
    assert!(
        batch_b_stderr.contains(home_a_canon_str),
        "{batch_b_stderr}"
    );

    let batch_none = run_cli(
        &[
            "mcp-client",
            "disconnect",
            "all",
            "--project",
            proj_main_str,
        ],
        &env,
    );
    assert!(!batch_none.status.success());

    // OpenWork single + batch disconnect with wrong --home B MUST fail and leave file untouched.
    let ow_single_b = run_cli(
        &[
            "--home",
            home_b_str,
            "mcp-client",
            "disconnect",
            "openwork",
            "--project",
            proj_ow_str,
        ],
        &env,
    );
    assert!(!ow_single_b.status.success());
    let ow_batch_b = run_cli(
        &[
            "--home",
            home_b_str,
            "mcp-client",
            "disconnect",
            "all",
            "--project",
            proj_ow_str,
        ],
        &env,
    );
    assert!(!ow_batch_b.status.success());
    assert_eq!(fs::read(&ow_file).unwrap(), ow_snapshot);

    // Every file in proj_main MUST remain byte-for-byte untouched!
    for (p, snap) in tracked_files.iter().zip(snapshots.iter()) {
        assert_eq!(fs::read(p).unwrap(), *snap, "modified {}", p.display());
    }

    // 4. Explicit connect A -> B migration for codex succeeds, after which --home B disconnects codex
    //    (and --home A refuses codex, while --home A disconnects the remaining 4 clients cleanly).
    let mig = run_json(
        &[
            "--home",
            home_b_str,
            "mcp-client",
            "connect",
            "codex",
            "--project",
            proj_main_str,
            "--json",
        ],
        &env,
    );
    assert_eq!(mig["clients"][0]["status"], "updated");

    // Now --home A cannot disconnect codex (it belongs to B now!), nor batch disconnect all!
    let a_disc_codex = run_cli(
        &[
            "--home",
            home_a_str,
            "mcp-client",
            "disconnect",
            "codex",
            "--project",
            proj_main_str,
        ],
        &env,
    );
    assert!(!a_disc_codex.status.success());
    let a_disc_all = run_cli(
        &[
            "--home",
            home_a_str,
            "mcp-client",
            "disconnect",
            "all",
            "--project",
            proj_main_str,
        ],
        &env,
    );
    assert!(
        !a_disc_all.status.success(),
        "mixed-home batch disconnect all must fail atomically in Phase 1"
    );
    assert!(proj_main.join(".mcp.json").exists());

    // Disconnect codex with --home B succeeds, then remaining 4 clients with --home A succeed!
    let b_disc_codex = run_json(
        &[
            "--home",
            home_b_str,
            "mcp-client",
            "disconnect",
            "codex",
            "--project",
            proj_main_str,
            "--json",
        ],
        &env,
    );
    assert_eq!(b_disc_codex["clients"][0]["status"], "removed");
    let a_disc_rest = run_json(
        &[
            "--home",
            home_a_str,
            "mcp-client",
            "disconnect",
            "all",
            "--project",
            proj_main_str,
            "--json",
        ],
        &env,
    );
    assert_eq!(a_disc_rest["action"], "disconnect");
    for p in &tracked_files {
        assert!(!p.exists(), "expected {} removed", p.display());
    }

    // 5. Project bound WITHOUT --home (default home) refuses explicit --home B disconnect (single & all).
    let def_add = run_json(
        &[
            "mcp-client",
            "connect",
            "claude",
            "--project",
            proj_default_str,
            "--json",
        ],
        &env,
    );
    assert_eq!(def_add["clients"][0]["status"], "added");
    let def_snap = fs::read(proj_default.join(".mcp.json")).unwrap();

    for target in ["claude", "all"] {
        let out = run_cli(
            &[
                "--home",
                home_b_str,
                "mcp-client",
                "disconnect",
                target,
                "--project",
                proj_default_str,
            ],
            &env,
        );
        assert!(!out.status.success(), "target={target}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("without `--home`"), "{stderr}");
        assert_eq!(fs::read(proj_default.join(".mcp.json")).unwrap(), def_snap);
    }

    let def_ok = run_json(
        &[
            "mcp-client",
            "disconnect",
            "claude",
            "--project",
            proj_default_str,
            "--json",
        ],
        &env,
    );
    assert_eq!(def_ok["clients"][0]["status"], "removed");
}

#[cfg(unix)]
#[test]
fn legacy_tmp_project_metadata_read_only_status_migration_and_security() {
    use sha2::{Digest, Sha256};
    use std::os::unix::fs::{PermissionsExt, symlink};

    let root = tempfile::tempdir().unwrap();
    let user_home = root.path().join("fresh-user-home");
    let tmp1 = root.path().join("legacy-tmp1");
    let tmp2 = root.path().join("fresh-tmp2");
    let proj_mig = root.path().join("proj-migrate");
    let proj_disc = root.path().join("proj-disconnect");
    let proj_incomplete = root.path().join("proj-incomplete");
    let proj_symlink = root.path().join("proj-symlink");
    let outside = root.path().join("outside");
    for d in [
        &user_home,
        &tmp1,
        &tmp2,
        &proj_mig,
        &proj_disc,
        &proj_incomplete,
        &proj_symlink,
        &outside,
    ] {
        fs::create_dir_all(d).unwrap();
    }

    let abs_bin = canon_no_verbatim(Path::new(magpie_bin()));
    let bin_str = abs_bin.to_str().unwrap();
    let legacy_dir = tmp1.join("magpie-rust-mcp-locks");
    fs::create_dir_all(&legacy_dir).unwrap();

    let sha256_path = |p: &Path| -> String {
        let canon = canon_no_verbatim(p);
        format!("{:x}", Sha256::digest(canon.as_os_str().as_encoded_bytes()))
    };
    let sha256_bytes = |b: &[u8]| -> String { format!("{:x}", Sha256::digest(b)) };

    let write_legacy_claude = |proj: &Path| -> (PathBuf, PathBuf) {
        let mcp_path = proj.join(".mcp.json");
        let content = format!(
            "{{\n  \"mcpServers\": {{\n    \"magpie-rust\": {{\n      \"command\": {},\n      \"args\": [\"mcp\", \"serve\", \"--client\", \"claude\"]\n    }}\n  }}\n}}\n",
            serde_json::to_string(bin_str).unwrap()
        );
        fs::write(&mcp_path, &content).unwrap();
        let digest = sha256_path(&mcp_path);
        let state_path = legacy_dir.join(format!("mcp-created-{digest}.json"));
        let state = json!({
            "created": true,
            "installed_sha256": sha256_bytes(content.as_bytes()),
            "registered_command": bin_str,
            "registered_args": ["mcp", "serve", "--client", "claude"],
            "preserve_empty_container": false,
            "preserve_empty_parent_mcp": false,
        });
        fs::write(&state_path, serde_json::to_vec(&state).unwrap()).unwrap();
        fs::set_permissions(&state_path, fs::Permissions::from_mode(0o600)).unwrap();
        (mcp_path, state_path)
    };

    let (mig_mcp, mig_legacy_state) = write_legacy_claude(&proj_mig);
    let env_t1 = [
        ("HOME", user_home.to_str().unwrap()),
        ("TMPDIR", tmp1.to_str().unwrap()),
    ];
    let env_t2 = [
        ("HOME", user_home.to_str().unwrap()),
        ("TMPDIR", tmp2.to_str().unwrap()),
    ];

    // 1. Pure read (`status` & `preview`) reads legacy tmp record WITHOUT writing to user_home or tmp!
    let st = run_json(
        &[
            "mcp-client",
            "status",
            "claude",
            "--project",
            proj_mig.to_str().unwrap(),
            "--json",
        ],
        &env_t1,
    );
    assert_eq!(st["clients"][0]["status"], "connected", "{st}");
    assert_eq!(st["clients"][0]["connected"], true, "{st}");
    let human = run_cli(
        &[
            "mcp-client",
            "status",
            "claude",
            "--project",
            proj_mig.to_str().unwrap(),
        ],
        &env_t1,
    );
    assert!(human.status.success());
    let text = String::from_utf8(human.stdout).unwrap();
    assert!(
        text.contains("Temporary registration record")
            && text.contains("mcp-client connect claude --project")
    );
    let prev = run_json(
        &[
            "mcp-client",
            "preview",
            "claude",
            "--project",
            proj_mig.to_str().unwrap(),
            "--json",
        ],
        &env_t1,
    );
    assert_eq!(prev["clients"][0]["status"], "already_connected", "{prev}");
    assert_eq!(prev["clients"][0]["would_write"], false, "{prev}");
    assert!(
        !user_home.join(".config").exists(),
        "pure read status/preview must NEVER create user config/state directories"
    );
    assert!(
        mig_legacy_state.exists(),
        "pure read status/preview must NEVER delete legacy tmp metadata"
    );

    // 2. Running `connect` on already-connected legacy binding migrates metadata to stable user dir
    //    and cleans up the legacy tmp record so subsequent TMPDIR changes keep working!
    let mig_conn = run_json(
        &[
            "mcp-client",
            "connect",
            "claude",
            "--project",
            proj_mig.to_str().unwrap(),
            "--json",
        ],
        &env_t1,
    );
    assert_eq!(
        mig_conn["clients"][0]["status"], "already_connected",
        "{mig_conn}"
    );
    let primary_state = user_home
        .join(".config")
        .join("magpie-rust")
        .join("locks")
        .join(format!("mcp-created-{}.json", sha256_path(&mig_mcp)));
    assert!(
        primary_state.is_file(),
        "connect must migrate legacy record to {}",
        primary_state.display()
    );
    assert!(
        !mig_legacy_state.exists(),
        "connect must clean up migrated legacy tmp record"
    );

    // Under fresh TMPDIR=tmp2, status stays connected and disconnect succeeds!
    let st_t2 = run_json(
        &[
            "mcp-client",
            "status",
            "claude",
            "--project",
            proj_mig.to_str().unwrap(),
            "--json",
        ],
        &env_t2,
    );
    assert_eq!(st_t2["clients"][0]["status"], "connected", "{st_t2}");
    let disc_t2 = run_json(
        &[
            "mcp-client",
            "disconnect",
            "claude",
            "--project",
            proj_mig.to_str().unwrap(),
            "--json",
        ],
        &env_t2,
    );
    assert_eq!(disc_t2["clients"][0]["status"], "removed");
    assert!(!mig_mcp.exists());

    // 3. Direct disconnect from legacy tmp cleans up BOTH project file and legacy tmp record.
    let (disc_mcp, disc_legacy_state) = write_legacy_claude(&proj_disc);
    let direct_disc = run_json(
        &[
            "mcp-client",
            "disconnect",
            "claude",
            "--project",
            proj_disc.to_str().unwrap(),
            "--json",
        ],
        &env_t1,
    );
    assert_eq!(direct_disc["clients"][0]["status"], "removed");
    assert_eq!(direct_disc["clients"][0]["file_removed"], true);
    assert!(!disc_mcp.exists());
    assert!(
        !disc_legacy_state.exists(),
        "disconnect must remove legacy tmp record so stale metadata cannot resurrect"
    );

    // 4. Legacy metadata missing registered_command/registered_args MUST NOT claim hand-written entry.
    let inc_mcp = proj_incomplete.join(".mcp.json");
    let inc_content = format!(
        "{{\n  \"mcpServers\": {{\n    \"magpie-rust\": {{\n      \"command\": {},\n      \"args\": [\"mcp\", \"serve\", \"--client\", \"claude\"]\n    }}\n  }}\n}}\n",
        serde_json::to_string(bin_str).unwrap()
    );
    fs::write(&inc_mcp, &inc_content).unwrap();
    let inc_state = legacy_dir.join(format!("mcp-created-{}.json", sha256_path(&inc_mcp)));
    fs::write(
        &inc_state,
        serde_json::to_vec(&json!({
            "created": false,
            "installed_sha256": sha256_bytes(inc_content.as_bytes()),
        }))
        .unwrap(),
    )
    .unwrap();
    let inc_st = run_json(
        &[
            "mcp-client",
            "status",
            "claude",
            "--project",
            proj_incomplete.to_str().unwrap(),
            "--json",
        ],
        &env_t1,
    );
    assert_eq!(inc_st["clients"][0]["status"], "conflict", "{inc_st}");
    assert!(
        !run_cli(
            &[
                "mcp-client",
                "connect",
                "claude",
                "--project",
                proj_incomplete.to_str().unwrap(),
            ],
            &env_t1,
        )
        .status
        .success()
    );

    // 5. Symlinked or world-writable legacy tmp metadata MUST be rejected without touching external targets!
    let sym_mcp = proj_symlink.join(".mcp.json");
    fs::write(&sym_mcp, &inc_content).unwrap();
    let sentinel = outside.join("legacy-sentinel.json");
    fs::write(
        &sentinel,
        serde_json::to_vec(&json!({
            "created": true,
            "installed_sha256": sha256_bytes(inc_content.as_bytes()),
            "registered_command": bin_str,
            "registered_args": ["mcp", "serve", "--client", "claude"],
        }))
        .unwrap(),
    )
    .unwrap();
    fs::set_permissions(&sentinel, fs::Permissions::from_mode(0o644)).unwrap();
    let sentinel_bytes = fs::read(&sentinel).unwrap();
    let sym_legacy_state = legacy_dir.join(format!("mcp-created-{}.json", sha256_path(&sym_mcp)));
    symlink(&sentinel, &sym_legacy_state).unwrap();

    for action in ["status", "preview", "connect", "disconnect"] {
        let out = run_cli(
            &[
                "mcp-client",
                action,
                "claude",
                "--project",
                proj_symlink.to_str().unwrap(),
            ],
            &env_t1,
        );
        assert!(
            !out.status.success(),
            "symlinked legacy tmp state must be rejected on {action}"
        );
    }
    assert_eq!(fs::read(&sentinel).unwrap(), sentinel_bytes);
    assert_eq!(
        fs::metadata(&sentinel).unwrap().permissions().mode() & 0o777,
        0o644
    );

    // World-writable (0666) regular legacy tmp file must also be rejected.
    fs::remove_file(&sym_legacy_state).unwrap();
    fs::write(&sym_legacy_state, &sentinel_bytes).unwrap();
    fs::set_permissions(&sym_legacy_state, fs::Permissions::from_mode(0o666)).unwrap();
    for action in ["status", "preview", "connect", "disconnect"] {
        let out = run_cli(
            &[
                "mcp-client",
                action,
                "claude",
                "--project",
                proj_symlink.to_str().unwrap(),
            ],
            &env_t1,
        );
        assert!(
            !out.status.success(),
            "world-writable legacy tmp state must be rejected on {action}"
        );
    }
}

#[cfg(unix)]
#[test]
fn project_state_rejects_unsafe_env_and_state_dir_symlinks_and_preserves_cross_command_lock() {
    use fs2::FileExt;
    use std::os::unix::fs::{PermissionsExt, symlink};

    let root = tempfile::tempdir().unwrap();
    let proj = root.path().join("proj");
    let home_a = root.path().join("home-a");
    let home_b = root.path().join("home-b");
    let user_home = root.path().join("user-home");
    let tmp = root.path().join("tmp");
    let outside = root.path().join("outside");
    for d in [&proj, &home_a, &home_b, &user_home, &tmp, &outside] {
        fs::create_dir_all(d).unwrap();
    }
    let proj_str = proj.to_str().unwrap();

    // 1. Unsafe env paths (relative XDG_CONFIG_HOME, `..`, file XDG_CONFIG_HOME, missing HOME+XDG).
    let file_xdg = root.path().join("xdg-is-a-file");
    fs::write(&file_xdg, b"not-a-dir").unwrap();
    let bad_envs: Vec<Vec<(&str, &str)>> = vec![
        vec![
            ("HOME", user_home.to_str().unwrap()),
            ("XDG_CONFIG_HOME", "relative/xdg"),
        ],
        vec![
            ("HOME", user_home.to_str().unwrap()),
            ("XDG_CONFIG_HOME", "/tmp/foo/../bar"),
        ],
        vec![
            ("HOME", user_home.to_str().unwrap()),
            ("XDG_CONFIG_HOME", file_xdg.to_str().unwrap()),
        ],
        vec![("HOME", "relative/home")],
    ];
    for env_case in &bad_envs {
        for action in ["status", "preview", "connect", "disconnect"] {
            let out = run_cli(
                &["mcp-client", action, "claude", "--project", proj_str],
                env_case,
            );
            assert!(
                !out.status.success(),
                "unsafe env {env_case:?} must fail on {action}"
            );
        }
    }
    let missing_env_out = run_cli_in_with_removes(
        None,
        &["mcp-client", "connect", "claude", "--project", proj_str],
        &[],
        &["HOME", "USERPROFILE", "XDG_CONFIG_HOME", "APPDATA"],
    );
    assert!(
        !missing_env_out.status.success(),
        "missing HOME/XDG must error rather than falling back to TMPDIR"
    );
    assert!(!proj.join(".mcp.json").exists());

    // 2. Symlinked project state dir (`locks` -> outside) must be rejected without touching outside.
    let bad_user = root.path().join("bad-user-home");
    let bad_app_dir = bad_user.join(".config").join("magpie-rust");
    fs::create_dir_all(&bad_app_dir).unwrap();
    symlink(&outside, bad_app_dir.join("locks")).unwrap();
    let bad_env = [
        ("HOME", bad_user.to_str().unwrap()),
        ("TMPDIR", tmp.to_str().unwrap()),
    ];
    for action in ["status", "preview", "connect", "disconnect"] {
        let out = run_cli(
            &["mcp-client", action, "claude", "--project", proj_str],
            &bad_env,
        );
        assert!(
            !out.status.success(),
            "symlinked project locks dir must be rejected on {action}"
        );
    }
    assert!(
        fs::read_dir(&outside).unwrap().next().is_none(),
        "outside dir must stay untouched"
    );

    // 3. Cross-command lock across DIFFERENT --home flags on the same project!
    let good_env = [
        ("HOME", user_home.to_str().unwrap()),
        ("TMPDIR", tmp.to_str().unwrap()),
    ];
    let first = run_json(
        &[
            "--home",
            home_a.to_str().unwrap(),
            "mcp-client",
            "connect",
            "claude",
            "--project",
            proj_str,
            "--json",
        ],
        &good_env,
    );
    assert_eq!(first["clients"][0]["status"], "added");

    let locks_dir = user_home.join(".config").join("magpie-rust").join("locks");
    let lock_path = fs::read_dir(&locks_dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|n| n.starts_with("mcp-client-") && n.ends_with(".lock"))
        })
        .expect("project lock file created");

    // Acquire exclusive OS flock on the exact lock file created by --home A, then invoke --home B!
    let lock_file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&lock_path)
        .unwrap();
    lock_file.lock_exclusive().unwrap();

    let mut child_cmd = Command::new(magpie_bin());
    apply_isolated_user_env(&mut child_cmd, &user_home, &tmp);
    child_cmd
        .args([
            "--home",
            home_b.to_str().unwrap(),
            "mcp-client",
            "connect",
            "claude",
            "--project",
            proj_str,
            "--json",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = spawn_retry_etxtbsy(&mut child_cmd);

    std::thread::sleep(Duration::from_millis(200));
    assert!(
        child.try_wait().unwrap().is_none(),
        "--home B connect must block on the same project lock held by --home A"
    );

    // Release the lock -> child immediately finishes and updates binding to --home B!
    drop(lock_file);
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "unblocked --home B connect failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let res: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(res["clients"][0]["status"], "updated", "{res}");

    // 4. Symlinked lock file inside project user state dir must never touch external sentinel.
    let sentinel = outside.join("lock-sentinel");
    fs::write(&sentinel, b"DO_NOT_TOUCH").unwrap();
    fs::set_permissions(&sentinel, fs::Permissions::from_mode(0o644)).unwrap();
    fs::remove_file(&lock_path).unwrap();
    symlink(&sentinel, &lock_path).unwrap();
    let sym_out = run_cli(
        &[
            "--home",
            home_b.to_str().unwrap(),
            "mcp-client",
            "connect",
            "claude",
            "--project",
            proj_str,
        ],
        &good_env,
    );
    assert!(!sym_out.status.success());
    assert_eq!(fs::read(&sentinel).unwrap(), b"DO_NOT_TOUCH");
    assert_eq!(
        fs::metadata(&sentinel).unwrap().permissions().mode() & 0o777,
        0o644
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
    assert!(msg.contains("--home DIR mcp doctor --probe NAME"));
    assert!(human("cursor").contains("--home DIR mcp list"));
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

#[test]
fn opencode_protects_flat_configs_across_single_batch_preview_and_allows_safe_undo() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let state = root.path().join("state");
    let tmp = root.path().join("tmp");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&state).unwrap();
    fs::create_dir_all(&tmp).unwrap();
    let env = [
        ("HOME", home.to_str().unwrap()),
        ("TMPDIR", tmp.to_str().unwrap()),
    ];

    // 1. Single-client & batch --project with flat OpenWork `opencode.jsonc` (Bug 2 reproducer):
    //    `preview`, `status`, and `connect` for `opencode` MUST reject without touching bytes,
    //    while `openwork` continues to work cleanly.
    let flat_proj = root.path().join("flat-proj");
    fs::create_dir_all(&flat_proj).unwrap();
    let flat_file = flat_proj.join("opencode.jsonc");
    let orig_flat = "{\n  // Existing OpenWork workspace flat MCP server\n  \"mcp\": {\n    \"user-local\": {\n      \"type\": \"local\",\n      \"command\": [\"echo\", \"hello\"],\n    },\n  },\n}\n";
    fs::write(&flat_file, orig_flat).unwrap();

    let st_ow = run_json(
        &[
            "--home",
            state.to_str().unwrap(),
            "mcp-client",
            "status",
            "openwork",
            "--project",
            flat_proj.to_str().unwrap(),
            "--json",
        ],
        &env,
    );
    assert_eq!(st_ow["clients"][0]["status"], "not_connected");

    let st_oc = run_json(
        &[
            "--home",
            state.to_str().unwrap(),
            "mcp-client",
            "status",
            "opencode",
            "--project",
            flat_proj.to_str().unwrap(),
            "--json",
        ],
        &env,
    );
    assert_eq!(st_oc["clients"][0]["connected"], false);
    assert_eq!(st_oc["clients"][0]["status"], "conflict");
    assert!(
        st_oc["clients"][0]["error"]
            .as_str()
            .unwrap()
            .contains("user-local"),
        "{st_oc}"
    );

    let prev_oc = run_json(
        &[
            "--home",
            state.to_str().unwrap(),
            "mcp-client",
            "preview",
            "opencode",
            "--project",
            flat_proj.to_str().unwrap(),
            "--json",
        ],
        &env,
    );
    assert_eq!(prev_oc["batch_executable"], false, "{prev_oc}");
    assert_eq!(prev_oc["clients"][0]["status"], "conflict", "{prev_oc}");
    assert_eq!(prev_oc["clients"][0]["would_write"], false, "{prev_oc}");
    assert!(prev_oc["clients"][0].get("preview_content").is_none());
    assert_eq!(fs::read(&flat_file).unwrap(), orig_flat.as_bytes());

    let conn_oc = run_cli(
        &[
            "--home",
            state.to_str().unwrap(),
            "mcp-client",
            "connect",
            "opencode",
            "--project",
            flat_proj.to_str().unwrap(),
            "--json",
        ],
        &env,
    );
    assert!(!conn_oc.status.success());
    let conn_oc_stderr = String::from_utf8_lossy(&conn_oc.stderr);
    assert!(
        conn_oc_stderr.contains("user-local") && conn_oc_stderr.contains("flat"),
        "stderr: {conn_oc_stderr}"
    );
    assert_eq!(fs::read(&flat_file).unwrap(), orig_flat.as_bytes());

    // Batch `preview all` & `connect all` in flat project also refuse with zero writes.
    let prev_all_proj = run_json(
        &[
            "--home",
            state.to_str().unwrap(),
            "mcp-client",
            "preview",
            "all",
            "--project",
            flat_proj.to_str().unwrap(),
            "--json",
        ],
        &env,
    );
    assert_eq!(prev_all_proj["batch_executable"], false);
    let conn_all_proj = run_cli(
        &[
            "--home",
            state.to_str().unwrap(),
            "mcp-client",
            "connect",
            "all",
            "--project",
            flat_proj.to_str().unwrap(),
        ],
        &env,
    );
    assert!(!conn_all_proj.status.success());
    assert_eq!(fs::read(&flat_file).unwrap(), orig_flat.as_bytes());
    assert!(!flat_proj.join(".mcp.json").exists());

    // OpenWork still connects & disconnects cleanly on the untouched flat config.
    let conn_ow = run_json(
        &[
            "--home",
            state.to_str().unwrap(),
            "mcp-client",
            "connect",
            "openwork",
            "--project",
            flat_proj.to_str().unwrap(),
            "--json",
        ],
        &env,
    );
    assert_eq!(conn_ow["clients"][0]["status"], "added");
    let disc_ow = run_json(
        &[
            "--home",
            state.to_str().unwrap(),
            "mcp-client",
            "disconnect",
            "openwork",
            "--project",
            flat_proj.to_str().unwrap(),
            "--json",
        ],
        &env,
    );
    assert_eq!(disc_ow["clients"][0]["status"], "removed");
    assert_eq!(fs::read(&flat_file).unwrap(), orig_flat.as_bytes());

    // 2. Batch & single `--home` with flat `<HOME>/.config/opencode/opencode.jsonc`:
    //    `preview all --home` blocks the whole batch and `connect all --home` writes zero files.
    let flat_iso_home = root.path().join("flat-iso-home");
    let flat_home_cfg = flat_iso_home
        .join(".config")
        .join("opencode")
        .join("opencode.jsonc");
    fs::create_dir_all(flat_home_cfg.parent().unwrap()).unwrap();
    fs::write(&flat_home_cfg, orig_flat).unwrap();

    let prev_home_all = run_json(
        &[
            "--home",
            flat_iso_home.to_str().unwrap(),
            "mcp-client",
            "preview",
            "all",
            "--json",
        ],
        &env,
    );
    assert_eq!(prev_home_all["batch_executable"], false, "{prev_home_all}");
    for item in prev_home_all["clients"].as_array().unwrap() {
        assert_eq!(item["would_write"], false, "{item}");
        let name = item["client"].as_str().unwrap();
        if name == "opencode" {
            assert_eq!(item["status"], "conflict", "{item}");
        } else if name != "openwork" {
            assert_eq!(item["blocked_by_batch_conflict"], true, "{item}");
            assert_eq!(item["would_write_individually"], true, "{item}");
        }
    }
    let conn_home_all = run_cli(
        &[
            "--home",
            flat_iso_home.to_str().unwrap(),
            "mcp-client",
            "connect",
            "all",
        ],
        &env,
    );
    assert!(!conn_home_all.status.success());
    assert_eq!(fs::read(&flat_home_cfg).unwrap(), orig_flat.as_bytes());
    assert!(!flat_iso_home.join(".claude.json").exists());
    assert!(!flat_iso_home.join(".codex").exists());
    assert!(!flat_iso_home.join(".gemini").exists());
    assert!(!flat_iso_home.join(".cursor").exists());

    // 3. Pre-existing Bug 2 wrong wiring (mixed flat `mcp.user-local` + verified managed
    //    `mcp.servers.magpie-rust`): refuse further writes/updates, but ALLOW safe undo via
    //    both single `disconnect opencode` AND batch `disconnect all`!
    for use_batch_disconnect in [false, true] {
        let mixed_proj = root.path().join(if use_batch_disconnect {
            "mixed-undo-batch"
        } else {
            "mixed-undo-single"
        });
        fs::create_dir_all(&mixed_proj).unwrap();
        let mixed_file = mixed_proj.join("opencode.jsonc");
        fs::write(
            &mixed_file,
            "{\n  // Keep this flat comment\n  \"mcp\": {}\n}\n",
        )
        .unwrap();

        // Create a genuine Magpie-Rust binding record via clean connect first.
        let added = run_json(
            &[
                "--home",
                state.to_str().unwrap(),
                "mcp-client",
                "connect",
                "opencode",
                "--project",
                mixed_proj.to_str().unwrap(),
                "--json",
            ],
            &env,
        );
        assert_eq!(added["clients"][0]["status"], "added");
        if use_batch_disconnect {
            let claude_added = run_json(
                &[
                    "--home",
                    state.to_str().unwrap(),
                    "mcp-client",
                    "connect",
                    "claude",
                    "--project",
                    mixed_proj.to_str().unwrap(),
                    "--json",
                ],
                &env,
            );
            assert_eq!(claude_added["clients"][0]["status"], "added");
        }

        // Introduce flat `mcp.user-local` alongside the managed `mcp.servers.magpie-rust`
        // (matching the exact on-disk state produced by v0.14.1 Bug 2).
        let connected_text = fs::read_to_string(&mixed_file).unwrap();
        let mixed_text = connected_text.replacen(
            "\"servers\": {",
            "\"user-local\": {\n      \"type\": \"local\",\n      \"command\": [\"echo\", \"hello\"]\n    },\n    \"servers\": {",
            1,
        );
        fs::write(&mixed_file, &mixed_text).unwrap();

        let st_mixed = run_json(
            &[
                "--home",
                state.to_str().unwrap(),
                "mcp-client",
                "status",
                "opencode",
                "--project",
                mixed_proj.to_str().unwrap(),
                "--json",
            ],
            &env,
        );
        assert_eq!(st_mixed["clients"][0]["status"], "conflict", "{st_mixed}");
        assert!(
            st_mixed["clients"][0]["error"]
                .as_str()
                .unwrap()
                .contains("disconnect opencode"),
            "{st_mixed}"
        );

        let prev_mixed = run_json(
            &[
                "--home",
                state.to_str().unwrap(),
                "mcp-client",
                "preview",
                "opencode",
                "--project",
                mixed_proj.to_str().unwrap(),
                "--json",
            ],
            &env,
        );
        assert_eq!(prev_mixed["batch_executable"], false);
        assert_eq!(prev_mixed["clients"][0]["would_write"], false);
        assert_eq!(fs::read_to_string(&mixed_file).unwrap(), mixed_text);

        // Further connect/update MUST refuse and leave the mixed file untouched.
        let other_state = root.path().join("other-state");
        fs::create_dir_all(&other_state).unwrap();
        let reconnect_mixed = run_cli(
            &[
                "--home",
                other_state.to_str().unwrap(),
                "mcp-client",
                "connect",
                "opencode",
                "--project",
                mixed_proj.to_str().unwrap(),
            ],
            &env,
        );
        assert!(!reconnect_mixed.status.success());
        assert_eq!(fs::read_to_string(&mixed_file).unwrap(), mixed_text);

        // Safe undo removes ONLY `mcp.servers.magpie-rust` (and prunes empty `servers`),
        // restoring the flat config so OpenWork works again!
        let target_arg = if use_batch_disconnect {
            "all"
        } else {
            "opencode"
        };
        let disc = run_json(
            &[
                "--home",
                state.to_str().unwrap(),
                "mcp-client",
                "disconnect",
                target_arg,
                "--project",
                mixed_proj.to_str().unwrap(),
                "--json",
            ],
            &env,
        );
        let oc_res = disc["clients"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["client"] == "opencode")
            .unwrap();
        assert_eq!(oc_res["status"], "removed", "{disc}");
        assert_eq!(oc_res["file_removed"], false, "{disc}");

        let restored = fs::read_to_string(&mixed_file).unwrap();
        assert!(restored.contains("// Keep this flat comment"), "{restored}");
        assert!(restored.contains("\"user-local\""), "{restored}");
        assert!(!restored.contains("\"servers\""), "{restored}");
        assert!(!restored.contains("magpie-rust"), "{restored}");

        let st_ow_after = run_json(
            &[
                "--home",
                state.to_str().unwrap(),
                "mcp-client",
                "status",
                "openwork",
                "--project",
                mixed_proj.to_str().unwrap(),
                "--json",
            ],
            &env,
        );
        assert_eq!(st_ow_after["clients"][0]["status"], "not_connected");
    }

    // 4. Unmanaged mixed `mcp.servers.magpie-rust` (no binding record) MUST still refuse disconnect.
    let unm_proj = root.path().join("mixed-unmanaged");
    fs::create_dir_all(&unm_proj).unwrap();
    let unm_file = unm_proj.join("opencode.jsonc");
    let unm_text = format!(
        "{{\n  \"mcp\": {{\n    \"user-local\": {{\"type\": \"local\", \"command\": [\"echo\", \"hi\"]}},\n    \"servers\": {{\n      \"magpie-rust\": {{\"type\": \"local\", \"command\": [{}, \"mcp\", \"serve\", \"--client\", \"opencode\"]}}\n    }}\n  }}\n}}\n",
        serde_json::to_string(magpie_bin()).unwrap()
    );
    fs::write(&unm_file, &unm_text).unwrap();
    let disc_unm = run_cli(
        &[
            "--home",
            state.to_str().unwrap(),
            "mcp-client",
            "disconnect",
            "opencode",
            "--project",
            unm_proj.to_str().unwrap(),
        ],
        &env,
    );
    assert!(!disc_unm.status.success());
    assert_eq!(fs::read_to_string(&unm_file).unwrap(), unm_text);
}

#[test]
fn opencode_protects_dot_opencode_configs_allows_safe_undo_and_keeps_normal_projects_working() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let state = root.path().join("state");
    let tmp = root.path().join("tmp");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&state).unwrap();
    fs::create_dir_all(&tmp).unwrap();
    let env = [
        ("HOME", home.to_str().unwrap()),
        ("TMPDIR", tmp.to_str().unwrap()),
    ];

    // 1. Existing `.opencode/opencode.jsonc` AND `.opencode/opencode.json` (no root file):
    //    single-client `preview`/`status`/`connect opencode` AND batch `preview`/`connect all`
    //    MUST refuse without creating root `opencode.jsonc` or modifying `.opencode/opencode.json(c)`.
    for dot_name in ["opencode.jsonc", "opencode.json"] {
        let proj = root.path().join(format!("dot-{dot_name}"));
        fs::create_dir_all(proj.join(".opencode")).unwrap();
        let dot_file = proj.join(".opencode").join(dot_name);
        let orig_dot = "{\n  \"mcp\": {\n    \"ow-tool\": {\n      \"type\": \"local\",\n      \"command\": [\"echo\", \"hello\"]\n    }\n  }\n}\n";
        fs::write(&dot_file, orig_dot).unwrap();

        let st_oc = run_json(
            &[
                "--home",
                state.to_str().unwrap(),
                "mcp-client",
                "status",
                "opencode",
                "--project",
                proj.to_str().unwrap(),
                "--json",
            ],
            &env,
        );
        assert_eq!(st_oc["clients"][0]["connected"], false, "{st_oc}");
        assert_eq!(st_oc["clients"][0]["status"], "conflict", "{st_oc}");
        assert!(
            st_oc["clients"][0]["error"]
                .as_str()
                .unwrap()
                .contains(".opencode"),
            "{st_oc}"
        );

        let prev_oc = run_json(
            &[
                "--home",
                state.to_str().unwrap(),
                "mcp-client",
                "preview",
                "opencode",
                "--project",
                proj.to_str().unwrap(),
                "--json",
            ],
            &env,
        );
        assert_eq!(prev_oc["batch_executable"], false, "{prev_oc}");
        assert_eq!(prev_oc["clients"][0]["status"], "conflict", "{prev_oc}");
        assert_eq!(prev_oc["clients"][0]["would_write"], false, "{prev_oc}");
        assert!(prev_oc["clients"][0].get("preview_content").is_none());
        assert!(!proj.join("opencode.jsonc").exists());
        assert!(!proj.join("opencode.json").exists());
        assert_eq!(fs::read(&dot_file).unwrap(), orig_dot.as_bytes());

        let conn_oc = run_cli(
            &[
                "--home",
                state.to_str().unwrap(),
                "mcp-client",
                "connect",
                "opencode",
                "--project",
                proj.to_str().unwrap(),
            ],
            &env,
        );
        assert!(!conn_oc.status.success());
        assert!(!proj.join("opencode.jsonc").exists());
        assert!(!proj.join("opencode.json").exists());
        assert_eq!(fs::read(&dot_file).unwrap(), orig_dot.as_bytes());

        let prev_all = run_json(
            &[
                "--home",
                state.to_str().unwrap(),
                "mcp-client",
                "preview",
                "all",
                "--project",
                proj.to_str().unwrap(),
                "--json",
            ],
            &env,
        );
        assert_eq!(prev_all["batch_executable"], false, "{prev_all}");
        assert!(
            prev_all["batch_conflicts"][0]["reason"]
                .as_str()
                .unwrap()
                .contains("shadow"),
            "{prev_all}"
        );
        let conn_all = run_cli(
            &[
                "--home",
                state.to_str().unwrap(),
                "mcp-client",
                "connect",
                "all",
                "--project",
                proj.to_str().unwrap(),
            ],
            &env,
        );
        assert!(!conn_all.status.success());
        assert!(!proj.join("opencode.jsonc").exists());
        assert!(!proj.join(".mcp.json").exists());
        assert_eq!(fs::read(&dot_file).unwrap(), orig_dot.as_bytes());

        // Single disconnect when no root file exists is a clean no-op leaving .opencode untouched.
        let disc_noop = run_json(
            &[
                "--home",
                state.to_str().unwrap(),
                "mcp-client",
                "disconnect",
                "opencode",
                "--project",
                proj.to_str().unwrap(),
                "--json",
            ],
            &env,
        );
        assert_eq!(disc_noop["clients"][0]["status"], "already_disconnected");
        assert_eq!(fs::read(&dot_file).unwrap(), orig_dot.as_bytes());

        // OpenWork connects and disconnects `.opencode/opencode.json(c)` cleanly (including `disconnect all`).
        let conn_ow = run_json(
            &[
                "--home",
                state.to_str().unwrap(),
                "mcp-client",
                "connect",
                "openwork",
                "--project",
                proj.to_str().unwrap(),
                "--json",
            ],
            &env,
        );
        assert_eq!(conn_ow["clients"][0]["status"], "added");
        assert_eq!(
            canon_no_verbatim(Path::new(conn_ow["clients"][0]["path"].as_str().unwrap())),
            canon_no_verbatim(&dot_file)
        );
        let disc_all = run_json(
            &[
                "--home",
                state.to_str().unwrap(),
                "mcp-client",
                "disconnect",
                "all",
                "--project",
                proj.to_str().unwrap(),
                "--json",
            ],
            &env,
        );
        let ow_disc = disc_all["clients"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["client"] == "openwork")
            .unwrap();
        assert_eq!(ow_disc["status"], "removed", "{disc_all}");
        assert_eq!(fs::read(&dot_file).unwrap(), orig_dot.as_bytes());
    }

    // 2. Pre-existing Bug 3 wrong wiring (shadowing root `opencode.jsonc` created alongside
    //    `.opencode/opencode.jsonc`): refuse further writes/updates, but ALLOW safe undo via both
    //    single `disconnect opencode` and batch `disconnect all`!
    for use_batch_disconnect in [false, true] {
        let shadow_proj = root.path().join(if use_batch_disconnect {
            "shadow-undo-batch"
        } else {
            "shadow-undo-single"
        });
        fs::create_dir_all(&shadow_proj).unwrap();

        // First connect `opencode` cleanly to create root `opencode.jsonc` + genuine binding state.
        let conn = run_json(
            &[
                "--home",
                state.to_str().unwrap(),
                "mcp-client",
                "connect",
                "opencode",
                "--project",
                shadow_proj.to_str().unwrap(),
                "--json",
            ],
            &env,
        );
        assert_eq!(conn["clients"][0]["status"], "added");
        let root_cfg = shadow_proj.join("opencode.jsonc");
        let root_before = fs::read(&root_cfg).unwrap();

        // Add `.opencode/opencode.jsonc` so the directory matches v0.14.1 Bug 3's shadowing state.
        fs::create_dir_all(shadow_proj.join(".opencode")).unwrap();
        let dot_cfg = shadow_proj.join(".opencode").join("opencode.jsonc");
        let orig_dot = "{\n  \"mcp\": {\n    \"ow-tool\": {\n      \"type\": \"local\",\n      \"command\": [\"echo\", \"hello\"]\n    }\n  }\n}\n";
        fs::write(&dot_cfg, orig_dot).unwrap();

        let st = run_json(
            &[
                "--home",
                state.to_str().unwrap(),
                "mcp-client",
                "status",
                "opencode",
                "--project",
                shadow_proj.to_str().unwrap(),
                "--json",
            ],
            &env,
        );
        assert_eq!(st["clients"][0]["status"], "conflict", "{st}");
        assert!(
            st["clients"][0]["error"]
                .as_str()
                .unwrap()
                .contains("disconnect opencode"),
            "{st}"
        );

        let prev = run_json(
            &[
                "--home",
                state.to_str().unwrap(),
                "mcp-client",
                "preview",
                "opencode",
                "--project",
                shadow_proj.to_str().unwrap(),
                "--json",
            ],
            &env,
        );
        assert_eq!(prev["batch_executable"], false);
        assert_eq!(prev["clients"][0]["would_write"], false);

        let other_state = root.path().join("shadow-other-state");
        fs::create_dir_all(&other_state).unwrap();
        let update_try = run_cli(
            &[
                "--home",
                other_state.to_str().unwrap(),
                "mcp-client",
                "connect",
                "opencode",
                "--project",
                shadow_proj.to_str().unwrap(),
            ],
            &env,
        );
        assert!(!update_try.status.success());
        assert_eq!(fs::read(&root_cfg).unwrap(), root_before);
        assert_eq!(fs::read(&dot_cfg).unwrap(), orig_dot.as_bytes());

        // Safe undo deletes the untouched shadowing root `opencode.jsonc` and restores OpenWork!
        let target_arg = if use_batch_disconnect {
            "all"
        } else {
            "opencode"
        };
        let disc = run_json(
            &[
                "--home",
                state.to_str().unwrap(),
                "mcp-client",
                "disconnect",
                target_arg,
                "--project",
                shadow_proj.to_str().unwrap(),
                "--json",
            ],
            &env,
        );
        let oc_disc = disc["clients"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["client"] == "opencode")
            .unwrap();
        assert_eq!(oc_disc["status"], "removed", "{disc}");
        assert_eq!(oc_disc["file_removed"], true, "{disc}");
        assert!(!root_cfg.exists(), "shadowing root file should be removed");
        assert_eq!(fs::read(&dot_cfg).unwrap(), orig_dot.as_bytes());

        let st_ow = run_json(
            &[
                "--home",
                state.to_str().unwrap(),
                "mcp-client",
                "status",
                "openwork",
                "--project",
                shadow_proj.to_str().unwrap(),
                "--json",
            ],
            &env,
        );
        assert_eq!(st_ow["clients"][0]["status"], "not_connected", "{st_ow}");
        assert_eq!(
            canon_no_verbatim(Path::new(st_ow["clients"][0]["path"].as_str().unwrap())),
            canon_no_verbatim(&dot_cfg)
        );
    }

    // 3. Normal projects continue working seamlessly:
    //    (a) Project with `.opencode/openwork.json` metadata ONLY (no `.opencode/opencode.json(c)`)
    let meta_only_proj = root.path().join("meta-only-proj");
    fs::create_dir_all(meta_only_proj.join(".opencode")).unwrap();
    let meta_file = meta_only_proj.join(".opencode").join("openwork.json");
    let orig_meta = "{\"version\": 1, \"authorizedRoots\": []}\n";
    fs::write(&meta_file, orig_meta).unwrap();

    let prev_meta = run_json(
        &[
            "--home",
            state.to_str().unwrap(),
            "mcp-client",
            "preview",
            "opencode",
            "--project",
            meta_only_proj.to_str().unwrap(),
            "--json",
        ],
        &env,
    );
    assert_eq!(prev_meta["batch_executable"], true, "{prev_meta}");
    assert_eq!(prev_meta["clients"][0]["status"], "added");
    assert_eq!(prev_meta["clients"][0]["would_write"], true);

    let conn_meta = run_json(
        &[
            "--home",
            state.to_str().unwrap(),
            "mcp-client",
            "connect",
            "opencode",
            "--project",
            meta_only_proj.to_str().unwrap(),
            "--json",
        ],
        &env,
    );
    assert_eq!(conn_meta["clients"][0]["status"], "added");
    let st_meta = run_json(
        &[
            "--home",
            state.to_str().unwrap(),
            "mcp-client",
            "status",
            "opencode",
            "--project",
            meta_only_proj.to_str().unwrap(),
            "--json",
        ],
        &env,
    );
    assert_eq!(st_meta["clients"][0]["status"], "connected");
    let disc_meta = run_json(
        &[
            "--home",
            state.to_str().unwrap(),
            "mcp-client",
            "disconnect",
            "opencode",
            "--project",
            meta_only_proj.to_str().unwrap(),
            "--json",
        ],
        &env,
    );
    assert_eq!(disc_meta["clients"][0]["status"], "removed");
    assert_eq!(disc_meta["clients"][0]["file_removed"], true);
    assert_eq!(fs::read_to_string(&meta_file).unwrap(), orig_meta);

    //    (b) Normal OpenCode v2 project with existing `mcp.servers.user-v2` and comments
    let v2_proj = root.path().join("normal-v2-proj");
    fs::create_dir_all(&v2_proj).unwrap();
    let v2_cfg = v2_proj.join("opencode.jsonc");
    let orig_v2 = "{\n  // OpenCode v2 project config\n  \"mcp\": {\n    \"servers\": {\n      \"user-v2\": {\n        \"type\": \"local\",\n        \"command\": [\"echo\", \"v2\"],\n      },\n    },\n  },\n}\n";
    fs::write(&v2_cfg, orig_v2).unwrap();

    let prev_v2 = run_json(
        &[
            "--home",
            state.to_str().unwrap(),
            "mcp-client",
            "preview",
            "opencode",
            "--project",
            v2_proj.to_str().unwrap(),
            "--json",
        ],
        &env,
    );
    assert_eq!(prev_v2["batch_executable"], true, "{prev_v2}");
    assert_eq!(prev_v2["clients"][0]["status"], "added");
    assert_eq!(prev_v2["clients"][0]["would_write"], true);

    let conn_v2 = run_json(
        &[
            "--home",
            state.to_str().unwrap(),
            "mcp-client",
            "connect",
            "opencode",
            "--project",
            v2_proj.to_str().unwrap(),
            "--json",
        ],
        &env,
    );
    assert_eq!(conn_v2["clients"][0]["status"], "added");
    let st_v2 = run_json(
        &[
            "--home",
            state.to_str().unwrap(),
            "mcp-client",
            "status",
            "opencode",
            "--project",
            v2_proj.to_str().unwrap(),
            "--json",
        ],
        &env,
    );
    assert_eq!(st_v2["clients"][0]["status"], "connected");
    let disc_v2 = run_json(
        &[
            "--home",
            state.to_str().unwrap(),
            "mcp-client",
            "disconnect",
            "opencode",
            "--project",
            v2_proj.to_str().unwrap(),
            "--json",
        ],
        &env,
    );
    assert_eq!(disc_v2["clients"][0]["status"], "removed");
    assert_eq!(fs::read(&v2_cfg).unwrap(), orig_v2.as_bytes());

    // 4. Escaping `.opencode` symlink inside `--project` must be rejected by `opencode` too.
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let esc_proj = root.path().join("esc-dot-opencode");
        let outside = root.path().join("outside-dot");
        fs::create_dir_all(&esc_proj).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("opencode.jsonc"), "{}\n").unwrap();
        symlink(&outside, esc_proj.join(".opencode")).unwrap();
        for action in ["preview", "status", "connect"] {
            let out = run_cli(
                &[
                    "--home",
                    state.to_str().unwrap(),
                    "mcp-client",
                    action,
                    "opencode",
                    "--project",
                    esc_proj.to_str().unwrap(),
                ],
                &env,
            );
            assert!(
                !out.status.success(),
                "escaping .opencode symlink must fail for opencode {action}"
            );
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(
                stderr.contains("outside the isolated project boundary"),
                "{action} stderr: {stderr}"
            );
        }
    }
}

#[test]
fn opencode_distinguishes_nested_server_names_from_flat_properties() {
    let project = tempfile::tempdir().unwrap();
    let path = project.path().join("opencode.jsonc");
    let p = project.path().to_str().unwrap();
    let call = |action| {
        run_json(
            &["mcp-client", action, "opencode", "--project", p, "--json"],
            &[],
        )["clients"][0]
            .clone()
    };
    for name in ["type", "command", "url", "enabled"] {
        let nested =
            json!({"mcp":{"servers":{name:{"type":"local","command":["example"]}}}}).to_string();
        fs::write(&path, &nested).unwrap();
        assert_eq!(call("preview")["status"], "added", "{name}");
        assert_eq!(call("connect")["status"], "added");
        assert_eq!(call("status")["status"], "connected");
        assert_eq!(call("disconnect")["status"], "removed");
        assert_eq!(fs::read_to_string(&path).unwrap(), nested);
    }
    for server in [
        json!({"type":"local","command":["example"]}),
        json!({"type":"remote","url":"https://example.org"}),
        json!({"enabled":false}),
    ] {
        let flat = json!({"mcp":{"servers":server}}).to_string();
        fs::write(&path, &flat).unwrap();
        assert_eq!(call("preview")["status"], "conflict");
        assert_eq!(fs::read_to_string(&path).unwrap(), flat);
    }
}
