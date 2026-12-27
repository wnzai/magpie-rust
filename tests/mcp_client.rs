//! Comprehensive integration tests for `magpie-rust mcp-client`.

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
};

use serde_json::{Value, json};

fn magpie_bin() -> &'static str {
    env!("CARGO_BIN_EXE_magpie-rust")
}

fn run_cli(args: &[&str], env_overrides: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(magpie_bin());
    for (k, _) in std::env::vars() {
        if k.starts_with("MAGPIE_RUST_") {
            cmd.env_remove(k);
        }
    }
    for (k, v) in env_overrides {
        cmd.env(k, v);
    }
    cmd.args(args)
        .output()
        .expect("failed to execute magpie-rust")
}

fn run_json(args: &[&str], env_overrides: &[(&str, &str)]) -> Value {
    let out = run_cli(args, env_overrides);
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

/// Parses the actual written client configuration file (TOML for Codex, JSON for all other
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

/// Creates a harmless local stdio MCP JSON-RPC fixture script that supports:
/// - `mcp serve --help` (exits 0 so readiness probe passes)
/// - `[--home DIR] mcp serve --client NAME` (speaks line-delimited MCP JSON-RPC on stdio)
#[cfg(unix)]
fn create_stdio_mcp_fixture(dir: &Path, filename: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir_all(dir).unwrap();
    let script_path = dir.join(filename);
    let script = r#"#!/usr/bin/env python3
import json
import sys

args = sys.argv[1:]
home_arg = None
client_arg = None
i = 0
while i < len(args):
    if args[i] == "--home" and i + 1 < len(args):
        home_arg = args[i + 1]
        i += 2
    elif args[i] == "--client" and i + 1 < len(args):
        client_arg = args[i + 1]
        i += 2
    else:
        i += 1

if "--help" in args and "mcp" in args and "serve" in args:
    print("usage: magpie-rust [--home DIR] mcp serve --client NAME")
    sys.exit(0)

if "mcp" not in args or "serve" not in args or not client_arg:
    sys.stderr.write(f"unexpected args: {args}\n")
    sys.exit(2)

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
                "protocolVersion": "2024-11-05",
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "magpie-rust-fixture", "version": "0.0.1"},
            },
        }
    elif method == "tools/list":
        resp = {
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "tools": [
                    {
                        "name": "ping",
                        "description": "Harmless local echo fixture",
                        "inputSchema": {"type": "object", "properties": {}},
                    }
                ]
            },
        }
    elif method == "tools/call":
        resp = {
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "content": [
                    {
                        "type": "text",
                        "text": json.dumps({"client": client_arg, "home": home_arg}),
                    }
                ]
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
fn refuses_real_global_write_by_default_and_blocks_pending_core() {
    let fake_home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let fake_home_str = fake_home.path().to_str().unwrap();
    let project_str = project.path().to_str().unwrap();

    // 1. Default connect without --project / --home / --global MUST refuse.
    let out = run_cli(
        &["mcp-client", "connect", "claude", "--allow-pending-core"],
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
            "--allow-pending-core",
        ],
        &[("HOME", fake_home_str)],
    );
    assert!(!out.status.success());

    // 4. Before `mcp serve` exists in this binary, connect without --allow-pending-core MUST refuse.
    let out = run_cli(
        &["mcp-client", "connect", "claude", "--project", project_str],
        &[("HOME", fake_home_str)],
    );
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("pending MCP core integration") || stderr.contains("mcp serve"),
        "stderr was: {stderr}"
    );
    assert!(!project.path().join(".mcp.json").exists());

    // 5. Preview succeeds even before MCP core merges, reports mcp_core_ready=false, writes nothing.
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
    assert_eq!(preview["mcp_core_ready"], false);
    assert_eq!(preview["clients"][0]["status"], "added");
    assert!(!project.path().join(".mcp.json").exists());
}

#[test]
fn preserves_jsonc_comments_unknown_fields_crlf_and_subsequent_edits() {
    let project = tempfile::tempdir().unwrap();
    let project_str = project.path().to_str().unwrap();

    // OpenWork workspace opencode.jsonc with BOM, CRLF, comments, unknown keys, own MCP.
    let ow_path = project.path().join("opencode.jsonc");
    let original_ow = "\u{feff}{\r\n  // workspace header comment\r\n  \"$schema\": \"https://opencode.ai/config.json\",\r\n  \"unknownCustom\": { \"keep\": true },\r\n  \"mcp\": {\r\n    /* user's own MCP server */\r\n    \"own-local\": {\r\n      \"type\": \"local\",\r\n      \"command\": [\"my-mcp\", \"serve\"]\r\n    } // inline note\r\n  }\r\n}\r\n";
    fs::write(&ow_path, original_ow).unwrap();

    let res = run_json(
        &[
            "mcp-client",
            "connect",
            "openwork",
            "--project",
            project_str,
            "--allow-pending-core",
            "--json",
        ],
        &[],
    );
    assert_eq!(res["clients"][0]["status"], "added");

    let after_connect = fs::read_to_string(&ow_path).unwrap();
    assert!(after_connect.starts_with('\u{feff}'));
    assert!(after_connect.contains("\r\n"));
    assert!(!after_connect.replace("\r\n", "").contains('\n'));
    assert!(after_connect.contains("// workspace header comment"));
    assert!(after_connect.contains("/* user's own MCP server */"));
    assert!(after_connect.contains("// inline note"));
    assert!(after_connect.contains("\"unknownCustom\""));
    assert!(after_connect.contains("\"own-local\""));
    assert!(after_connect.contains("\"magpie-rust\""));
    assert!(after_connect.contains("\"--client\","));
    assert!(after_connect.contains("\"openwork\""));
    assert!(!after_connect.contains("\"permission\""));

    // Simulate user editing the file AFTER connect (adding another key & another comment).
    let with_later_edit = after_connect.replace(
        "\"unknownCustom\": { \"keep\": true },",
        "\"unknownCustom\": { \"keep\": true },\r\n  // added after connect\r\n  \"laterUserKey\": \"must-survive\",",
    );
    fs::write(&ow_path, &with_later_edit).unwrap();

    // Disconnect must remove ONLY magpie-rust and keep all comments + laterUserKey + CRLF + BOM.
    let disc = run_json(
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
    assert_eq!(disc["clients"][0]["status"], "removed");

    let after_disc = fs::read_to_string(&ow_path).unwrap();
    assert!(after_disc.starts_with('\u{feff}'));
    assert!(after_disc.contains("\r\n"));
    assert!(!after_disc.replace("\r\n", "").contains('\n'));
    assert!(after_disc.contains("// workspace header comment"));
    assert!(after_disc.contains("/* user's own MCP server */"));
    assert!(after_disc.contains("// inline note"));
    assert!(after_disc.contains("// added after connect"));
    assert!(after_disc.contains("\"laterUserKey\": \"must-survive\""));
    assert!(after_disc.contains("\"own-local\""));
    assert!(!after_disc.contains("magpie-rust"));

    // Second disconnect is idempotent.
    let disc2 = run_json(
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
    assert_eq!(disc2["clients"][0]["status"], "already_disconnected");
    assert_eq!(fs::read_to_string(&ow_path).unwrap(), after_disc);
}

#[test]
fn openwork_workspace_resolution_and_cross_schema_conflict_protection() {
    // 1. When .opencode/opencode.json exists (and root files do not), OpenWork edits it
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
            "--allow-pending-core",
            "--json",
        ],
        &[],
    );
    assert_eq!(
        PathBuf::from(res["clients"][0]["path"].as_str().unwrap()),
        nested_oc
    );
    assert_eq!(
        fs::read_to_string(&metadata_ow).unwrap(),
        "{\"version\": 1, \"authorizedRoots\": []}\n"
    );

    // 2. OpenWork without --project (e.g. only --home) returns a clear limitation error.
    let home = tempfile::tempdir().unwrap();
    let home_str = home.path().to_str().unwrap();
    let out = run_cli(
        &[
            "--home",
            home_str,
            "mcp-client",
            "connect",
            "openwork",
            "--allow-pending-core",
        ],
        &[],
    );
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("--project"), "stderr: {stderr}");

    // 3. Cross-schema conflict guard: if OpenWork wrote flat `mcp.magpie-rust` to
    //    <project>/opencode.jsonc, connecting `opencode` to the same project must refuse.
    let shared_ws = tempfile::tempdir().unwrap();
    let shared_str = shared_ws.path().to_str().unwrap();
    let _ = run_json(
        &[
            "mcp-client",
            "connect",
            "openwork",
            "--project",
            shared_str,
            "--allow-pending-core",
            "--json",
        ],
        &[],
    );
    let out = run_cli(
        &[
            "mcp-client",
            "connect",
            "opencode",
            "--project",
            shared_str,
            "--allow-pending-core",
        ],
        &[],
    );
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("conflict"), "stderr: {stderr}");

    // 4. `connect all --project <dir>` refuses shared opencode.jsonc collision cleanly.
    let fresh_proj = tempfile::tempdir().unwrap();
    let fresh_str = fresh_proj.path().to_str().unwrap();
    let out = run_cli(
        &[
            "mcp-client",
            "connect",
            "all",
            "--project",
            fresh_str,
            "--allow-pending-core",
        ],
        &[],
    );
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("same file"), "stderr: {stderr}");
}

#[test]
fn same_name_conflict_and_idempotent_repeated_runs_across_clients() {
    let project = tempfile::tempdir().unwrap();
    let project_str = project.path().to_str().unwrap();

    // Seed a user-owned "magpie-rust" entry in Claude .mcp.json.
    let claude_path = project.path().join(".mcp.json");
    let custom_claude = "{\n  \"mcpServers\": {\n    \"magpie-rust\": {\n      \"command\": \"my-custom-wrapper\",\n      \"args\": [\"serve\"]\n    }\n  }\n}\n";
    fs::write(&claude_path, custom_claude).unwrap();

    // Connect MUST refuse and preserve file byte-for-byte.
    let out = run_cli(
        &[
            "mcp-client",
            "connect",
            "claude",
            "--project",
            project_str,
            "--allow-pending-core",
        ],
        &[],
    );
    assert!(!out.status.success());
    assert_eq!(fs::read_to_string(&claude_path).unwrap(), custom_claude);

    // Disconnect MUST also refuse to delete unmanaged entry.
    let out = run_cli(
        &[
            "mcp-client",
            "disconnect",
            "claude",
            "--project",
            project_str,
        ],
        &[],
    );
    assert!(!out.status.success());
    assert_eq!(fs::read_to_string(&claude_path).unwrap(), custom_claude);

    // Status reports conflict.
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

    // Test Codex, Gemini, Cursor, OpenCode: connect twice (idempotent), verify no auto-approve,
    // verify update on --home change by parsing actual written config values item-by-item,
    // and verify disconnect cleans up without dropping unrelated data.
    let home_a = tempfile::tempdir().unwrap();
    let home_b = tempfile::tempdir().unwrap();
    let home_a_str = home_a.path().to_str().unwrap();
    let home_b_str = home_b.path().to_str().unwrap();
    for client in ["codex", "gemini", "cursor", "opencode"] {
        let first = run_json(
            &[
                "--home",
                home_a_str,
                "mcp-client",
                "connect",
                client,
                "--project",
                project_str,
                "--allow-pending-core",
                "--json",
            ],
            &[],
        );
        assert_eq!(first["clients"][0]["status"], "added", "{client}");
        let expected_bin = first["clients"][0]["command"].as_str().unwrap().to_owned();
        let written_path = PathBuf::from(first["clients"][0]["path"].as_str().unwrap());
        let first_bytes = fs::read(&written_path).unwrap();
        let first_text = String::from_utf8(first_bytes.clone()).unwrap();
        let (first_cmd, first_args) = parse_written_entry(client, &first_text);
        assert_eq!(first_cmd, expected_bin, "{client}");
        assert_eq!(
            first_args,
            vec!["--home", home_a_str, "mcp", "serve", "--client", client],
            "{client}"
        );

        // Repeated run is idempotent and leaves bytes identical.
        let second = run_json(
            &[
                "--home",
                home_a_str,
                "mcp-client",
                "connect",
                client,
                "--project",
                project_str,
                "--allow-pending-core",
                "--json",
            ],
            &[],
        );
        assert_eq!(
            second["clients"][0]["status"], "already_connected",
            "{client}"
        );
        assert_eq!(fs::read(&written_path).unwrap(), first_bytes, "{client}");

        // Changing --home cleanly updates only our managed entry; parse decoded values
        // rather than searching raw text (JSON escapes Windows backslashes as `\\`).
        let updated = run_json(
            &[
                "--home",
                home_b_str,
                "mcp-client",
                "connect",
                client,
                "--project",
                project_str,
                "--allow-pending-core",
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
        // Verify no auto-approval key is ever emitted.
        assert!(!text.contains("\"trust\""), "{client}");
        assert!(!text.contains("approval_policy"), "{client}");
        assert!(!text.contains("enableAllProjectMcpServers"), "{client}");

        // Second connect after --home update is also idempotent.
        let repeat_b = run_json(
            &[
                "--home",
                home_b_str,
                "mcp-client",
                "connect",
                client,
                "--project",
                project_str,
                "--allow-pending-core",
                "--json",
            ],
            &[],
        );
        assert_eq!(
            repeat_b["clients"][0]["status"], "already_connected",
            "{client}"
        );

        // Disconnect removes it cleanly.
        let disc = run_json(
            &[
                "--home",
                home_b_str,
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
        assert!(
            !fs::read_to_string(&written_path)
                .unwrap()
                .contains("magpie-rust")
        );
    }
}

#[test]
fn backslash_and_space_paths_parse_exact_command_args_and_home_across_all_clients() {
    let root = tempfile::tempdir().unwrap();
    // On Windows tempdir paths naturally use `\`; on Unix include literal `\` in directory
    // and binary names inside the tempdir so backslash escaping in JSON/TOML is always tested.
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
    fs::create_dir_all(&home_a).unwrap();
    fs::create_dir_all(&home_b).unwrap();
    fs::create_dir_all(&proj_main).unwrap();
    fs::create_dir_all(&proj_opencode).unwrap();

    let bin_path = root.path().join(if cfg!(windows) {
        r"bin with spaces\magpie-rust.exe"
    } else {
        r"bin\with spaces\magpie-rust.exe"
    });
    let bin_str = bin_path.to_str().unwrap();
    let home_a_str = home_a.to_str().unwrap();
    let home_b_str = home_b.to_str().unwrap();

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
                "--allow-pending-core",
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

        // Repeat with same home_a -> idempotent already_connected.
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
                "--allow-pending-core",
                "--json",
            ],
            &[],
        );
        assert_eq!(
            repeat_a["clients"][0]["status"], "already_connected",
            "{client}"
        );
        assert_eq!(
            fs::read_to_string(&written_path).unwrap(),
            raw_a,
            "{client}"
        );

        // Update to home_b -> updated with exact decoded values.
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
                "--allow-pending-core",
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

        // Status reports connected with exact binary & args.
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
        assert_eq!(st["clients"][0]["command"], bin_str, "{client}");
        assert_eq!(
            st["clients"][0]["args"],
            json!(["--home", home_b_str, "mcp", "serve", "--client", client]),
            "{client}"
        );

        // Disconnect cleanly removes the entry.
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

    // 2. Claude MCP (<H>/.claude.json) is a separate file from Claude proxy (<H>/.claude/settings.json),
    //    so both coexist cleanly in --home!
    let claude_mcp = run_json(
        &[
            "--home",
            home_str,
            "mcp-client",
            "connect",
            "claude",
            "--allow-pending-core",
            "--json",
        ],
        &[],
    );
    assert_eq!(claude_mcp["clients"][0]["status"], "added");
    assert!(home.path().join(".claude.json").exists());
    assert!(home.path().join(".claude").join("settings.json").exists());

    // 3. Codex, Gemini, OpenCode in --home share the exact file guarded by clients.rs's
    //    .magpie-rust.json marker -> mcp-client MUST refuse in-place edit to protect proxy integrity.
    for client in ["codex", "gemini", "opencode"] {
        let out = run_cli(
            &[
                "--home",
                home_str,
                "mcp-client",
                "connect",
                client,
                "--allow-pending-core",
            ],
            &[],
        );
        assert!(
            !out.status.success(),
            "{client} should refuse proxy-managed file"
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("HTTP proxy wiring") && stderr.contains("--project"),
            "{client} stderr: {stderr}"
        );

        // Status reports proxy_managed=true.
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
                "--allow-pending-core",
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

    let proxy_disc = run_cli(
        &["--home", home_str, "disconnect", "all", "--json"],
        &[("MAGPIE_RUST_LISTEN", "127.0.0.1:18787")],
    );
    assert!(
        proxy_disc.status.success(),
        "proxy disconnect broke: {}",
        String::from_utf8_lossy(&proxy_disc.stderr)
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
            "--allow-pending-core",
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
        &[
            "mcp-client",
            "connect",
            "claude",
            "--project",
            project_str,
            "--allow-pending-core",
        ],
        &[],
    );
    // Restore permissions before assertions so tempdir cleanup always succeeds.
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

    // Ensure no stray temp files were left behind.
    let entries: Vec<_> = fs::read_dir(project.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec![".mcp.json"]);

    // Also test read-only directory where a brand-new file cannot be created.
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
            "--allow-pending-core",
        ],
        &[],
    );
    let _ = fs::set_permissions(&ro_sub, fs::Permissions::from_mode(0o755));
    assert!(!out2.status.success());
    let stderr2 = String::from_utf8_lossy(&out2.stderr);
    assert!(
        stderr2.contains("Permission denied") || stderr2.contains("not writable"),
        "stderr2: {stderr2}"
    );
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
        &[
            "--home",
            iso_str,
            "mcp-client",
            "connect",
            "all",
            "--allow-pending-core",
            "--json",
        ],
        &env_overrides,
    );
    let clients = res["clients"].as_array().unwrap();
    assert_eq!(clients.len(), 6);
    for item in clients {
        if item["client"] == "openwork" {
            assert_eq!(item["status"], "unsupported_in_scope");
        } else {
            assert_eq!(item["status"], "added", "item: {item}");
            let path = PathBuf::from(item["path"].as_str().unwrap());
            assert!(
                path.starts_with(iso_home.path()),
                "escaped --home boundary: {}",
                path.display()
            );
        }
    }
    assert!(!decoy_opencode.exists());
    assert!(!decoy.path().join("config.toml").exists());
    assert!(!decoy.path().join("settings.json").exists());
}

#[cfg(unix)]
#[test]
fn paths_with_spaces_and_stdio_fixture_end_to_end() {
    let base = tempfile::tempdir().unwrap();
    let bin_dir = base.path().join("bin dir with spaces");
    let home_dir = base.path().join("home dir with spaces");
    let proj_dir = base.path().join("project dir with spaces");
    fs::create_dir_all(&home_dir).unwrap();
    fs::create_dir_all(&proj_dir).unwrap();

    let fixture = create_stdio_mcp_fixture(&bin_dir, "magpie fixture.py");
    let fixture_str = fixture.to_str().unwrap();
    let home_str = home_dir.to_str().unwrap();
    let proj_str = proj_dir.to_str().unwrap();

    // Connect WITHOUT --allow-pending-core: fixture passes `mcp serve --help` probe!
    // Test all 6 clients (with opencode in its own space-named project dir so it doesn't collide
    // with openwork's opencode.jsonc).
    let opencode_proj = base.path().join("opencode project dir with spaces");
    fs::create_dir_all(&opencode_proj).unwrap();
    let opencode_proj_str = opencode_proj.to_str().unwrap();

    for client in [
        "claude", "codex", "gemini", "cursor", "openwork", "opencode",
    ] {
        let target_proj = if client == "opencode" {
            opencode_proj_str
        } else {
            proj_str
        };
        let res = run_json(
            &[
                "--home",
                home_str,
                "mcp-client",
                "connect",
                client,
                "--project",
                target_proj,
                "--binary",
                fixture_str,
                "--json",
            ],
            &[],
        );
        assert_eq!(res["mcp_core_ready"], true, "{client}");
        assert_eq!(res["clients"][0]["status"], "added", "{client}");

        let path = PathBuf::from(res["clients"][0]["path"].as_str().unwrap());
        let raw = fs::read_to_string(&path).unwrap();

        // Parse the actual written client config and extract the exact argv the client will run.
        let (exec_cmd, exec_args) = parse_written_entry(client, &raw);

        assert_eq!(exec_cmd, fixture_str);
        assert_eq!(
            exec_args,
            vec!["--home", home_str, "mcp", "serve", "--client", client]
        );

        // Execute the exact parsed command over stdio and verify MCP JSON-RPC round-trip.
        let mut child = Command::new(&exec_cmd)
            .args(&exec_args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();

        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());

        let send_and_recv = |stdin: &mut std::process::ChildStdin,
                             stdout: &mut BufReader<std::process::ChildStdout>,
                             req: Value|
         -> Value {
            writeln!(stdin, "{req}").unwrap();
            stdin.flush().unwrap();
            let mut line = String::new();
            stdout.read_line(&mut line).unwrap();
            serde_json::from_str(line.trim()).unwrap()
        };

        let init = send_and_recv(
            &mut stdin,
            &mut stdout,
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
        );
        assert_eq!(init["result"]["serverInfo"]["name"], "magpie-rust-fixture");

        let tools = send_and_recv(
            &mut stdin,
            &mut stdout,
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
        );
        assert_eq!(tools["result"]["tools"][0]["name"], "ping");

        let call = send_and_recv(
            &mut stdin,
            &mut stdout,
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "ping", "arguments": {}}}),
        );
        let payload: Value =
            serde_json::from_str(call["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(payload["client"], client);
        assert_eq!(payload["home"], home_str);

        drop(stdin);
        let status = child.wait().unwrap();
        assert!(status.success(), "{client} fixture exited non-zero");

        // Disconnect with --binary removes the fixture entry cleanly.
        let disc = run_json(
            &[
                "--home",
                home_str,
                "mcp-client",
                "disconnect",
                client,
                "--project",
                target_proj,
                "--binary",
                fixture_str,
                "--json",
            ],
            &[],
        );
        assert_eq!(disc["clients"][0]["status"], "removed", "{client}");
        if matches!(client, "claude" | "cursor") {
            let after_disc: Value =
                serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
            assert_eq!(
                after_disc["mcpServers"],
                json!({}),
                "{client} dedicated MCP file must retain empty mcpServers object"
            );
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
