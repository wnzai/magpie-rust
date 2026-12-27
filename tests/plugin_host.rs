use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn cli(home: &Path, args: &[&str], ok: bool) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
        .env_clear()
        .env("HOME", home)
        .env("PATH", home)
        .arg("--home")
        .arg(home)
        .args(["plugin", "host", "--json"])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        out.status.success(),
        ok,
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    if ok {
        serde_json::from_slice(&out.stdout).unwrap()
    } else {
        assert!(out.stdout.is_empty());
        serde_json::from_slice(&out.stderr).unwrap()
    }
}

fn trust(home: &Path, source: &Path) -> String {
    let path = source.to_str().unwrap();
    let inspect = cli(home, &["inspect", path], true);
    let digest = inspect["sha256"].as_str().unwrap();
    cli(
        home,
        &["trust", "--name", "local", path, "--sha256", digest],
        true,
    );
    digest.to_owned()
}

#[test]
fn explicit_approval_and_recheck_include_dependencies() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let path = home.join("plugin");
    fs::create_dir(&path).unwrap();
    let entry = "import './dep.mjs'; throw Error('must never execute')";
    fs::write(path.join("entry.mjs"), entry).unwrap();
    let pkg = path.join("package.json");
    fs::write(
        &pkg,
        r#"{"version":"1","exports":{"./server":{"import":"./entry.mjs"}}}"#,
    )
    .unwrap();
    let dep = path.join("dep.mjs");
    fs::write(&dep, "console.log('one')").unwrap();
    let mcp = ["mcp", "--name", "local"];
    let enable = ["enable", "--name", "local"];
    assert!(
        cli(home, &mcp, false)["error"]
            .as_str()
            .unwrap()
            .contains("unknown")
    );
    cli(
        home,
        &[
            "trust",
            "--name",
            "local",
            path.to_str().unwrap(),
            "--sha256",
            "wrong",
        ],
        false,
    );
    let digest = trust(home, &path);
    assert_eq!(
        cli(home, &["list"], true)["plugins"][0]["status"],
        "disabled"
    );
    cli(home, &mcp, false);
    cli(home, &enable, true);
    assert!(
        cli(home, &mcp, false)["error"]
            .as_str()
            .unwrap()
            .contains("Bun unavailable")
    );
    fs::write(&dep, "console.log('two')").unwrap();
    assert_eq!(
        cli(home, &["list"], true)["plugins"][0]["status"],
        "changed"
    );
    cli(home, &enable, false);
    cli(home, &mcp, false);
    fs::write(&dep, "console.log('one')").unwrap();
    fs::write(&pkg, r#"{"version":"2","main":"entry.mjs"}"#).unwrap();
    cli(home, &mcp, false);
    assert_ne!(trust(home, &path), digest);
    cli(home, &enable, true);
    cli(home, &["disable", "--name", "local"], true);
    cli(home, &mcp, false);
    cli(home, &["uninstall", "--name", "local"], true);
    assert_eq!(cli(home, &["list"], true)["plugins"], json!([]));
    assert!(dep.exists());
}

#[cfg(unix)]
#[test]
fn links_and_external_entry_points_are_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("plugin");
    fs::create_dir(&path).unwrap();
    fs::write(path.join("index.mjs"), "").unwrap();
    fs::write(path.join("package.json"), r#"{"main":"../outside.mjs"}"#).unwrap();
    let inspect = ["inspect", path.to_str().unwrap()];
    cli(tmp.path(), &inspect, false);
    fs::remove_file(path.join("package.json")).unwrap();
    std::os::unix::fs::symlink("index.mjs", path.join("link.mjs")).unwrap();
    cli(tmp.path(), &inspect, false);
}

#[test]
fn bun_stdio_execution_and_failures() {
    let Some(bun) = std::env::var_os("MAGPIE_TEST_BUN") else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let source = home.join("tool.mjs");
    let marker = home.join("ran");
    let body = r#"
        import { writeFileSync } from "node:fs"
        writeFileSync(MARKER, String(process.pid))
        console.log("not a frame")
        if (process.env.MAGPIE_PLUGIN_TEST_KEY) throw Error("env leak")
        export default {server: async () => ({tool: {
          run: {args: {type:"object",properties:{op:{type:"string"}}, required:["op"]},
            execute({op}) {
              if (op === "wait") while(true) {}
              if (op === "exit") process.exit(42)
              if (op === "throw") throw Error("sensitive")
              return {op}
            }}
        }})}
    "#
    .replace("MARKER", &json!(marker).to_string());
    fs::write(&source, body).unwrap();
    let try_start = || {
        let out = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
            .env_clear()
            .env("HOME", home)
            .env("PATH", Path::new(&bun).parent().unwrap())
            .arg("--home")
            .arg(home)
            .args(["plugin", "host", "mcp", "--name", "local"])
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
        assert!(!marker.exists());
    };
    try_start();
    trust(home, &source);
    try_start();
    cli(home, &["enable", "--name", "local"], true);
    let reviewed = fs::read(&source).unwrap();
    fs::write(&source, b"throw new Error('changed')").unwrap();
    try_start();
    fs::write(&source, reviewed).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
        .env_clear()
        .env("HOME", home)
        .env("MAGPIE_PLUGIN_TEST_KEY", "sensitive")
        .env("PATH", Path::new(&bun).parent().unwrap())
        .arg("--home")
        .arg(home)
        .args([
            "plugin",
            "host",
            "mcp",
            "--name",
            "local",
            "--timeout",
            "1",
            "--json",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    writeln!(stdin,r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"2025-03-26"}}}}"#).unwrap();
    writeln!(
        stdin,
        r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
    )
    .unwrap();
    writeln!(
        stdin,
        r#"{{"jsonrpc":"2.0","id":"list","method":"tools/list"}}"#
    )
    .unwrap();
    let mut stdout = std::io::BufReader::new(child.stdout.take().unwrap());
    let mut read = || {
        let mut line = String::new();
        std::io::BufRead::read_line(&mut stdout, &mut line).unwrap();
        assert!(!line.contains("sensitive"));
        serde_json::from_str::<Value>(&line).unwrap()
    };
    let mut frames = vec![read(), read()];
    for op in ["exit", "throw", "wait", "wait", "wait", "ok"] {
        writeln!(stdin,"{}",json!({"jsonrpc":"2.0","id":op,"method":"tools/call","params":{"name":"local_run","arguments":{"op":op}}})).unwrap();
        frames.push(read());
        #[cfg(unix)]
        {
            let pid = fs::read_to_string(&marker).unwrap();
            let result = Command::new("/bin/ps")
                .args(["-p", &pid, "-o", "state="])
                .output()
                .unwrap();
            assert!(
                result.stdout.is_empty(),
                "worker {pid} still present after {op}: {:?}",
                result.stdout
            );
        }
    }
    drop(stdin);
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    assert!(out.stderr.is_empty());
    assert_eq!(frames.len(), 8);
    assert_eq!(frames[0]["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(frames[1]["result"]["tools"][0]["name"], "local_run");
    for frame in &frames[2..7] {
        assert_eq!(frame["result"]["isError"], true);
    }
    for frame in &frames[4..7] {
        assert_eq!(
            frame["result"]["content"][0]["text"],
            "Bun plugin timed out"
        );
    }
    assert_eq!(frames[7]["result"]["content"][0]["text"], r#"{"op":"ok"}"#);
    assert!(marker.exists());
}
