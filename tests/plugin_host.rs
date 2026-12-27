use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{Compression, write::GzEncoder};
use serde_json::{Value, json};
use sha2::{Digest, Sha512};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn command(home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    command
        .env_clear()
        .env("HOME", home)
        .env("PATH", home)
        .arg("--home")
        .arg(home)
        .args(["plugin", "host", "--json"]);
    command
}

fn cli(home: &Path, args: &[&str], ok: bool) -> Value {
    let out = command(home).args(args).output().unwrap();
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

fn middleware(home: &Path, bun: &Path, ok: bool) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
        .env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("TMPDIR", home)
        .env("TEMP", home)
        .env("TMP", home)
        .env("PATH", bun.parent().unwrap())
        .env("MAGPIE_PLUGIN_TEST_KEY", "sensitive")
        .current_dir(home)
        .arg("--home")
        .arg(home)
        .args([
            "plugin",
            "host",
            "check-middleware",
            "--name",
            "local",
            "--cases",
            "cases.json",
            "--timeout",
            "1",
            "--json",
        ])
        .output()
        .unwrap();
    assert_eq!(
        out.status.success(),
        ok,
        "unexpected middleware result: {out:?}"
    );
    assert!(!String::from_utf8_lossy(&out.stdout).contains("sensitive"));
    assert!(!String::from_utf8_lossy(&out.stderr).contains("sensitive"));
    if out.stdout.is_empty() {
        assert!(!ok);
        serde_json::from_slice(&out.stderr).unwrap()
    } else {
        assert!(out.stderr.is_empty());
        serde_json::from_slice(&out.stdout).unwrap()
    }
}

#[test]
fn middleware_requires_approval_and_bounded_cases() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let source = home.join("local.mjs");
    let cases = home.join("cases.json");
    fs::write(&source, "export function onRequest() {}").unwrap();
    fs::write(&cases, r#"[{"name":"test","request":{}}]"#).unwrap();
    let check = [
        "check-middleware",
        "--name",
        "local",
        "--cases",
        cases.to_str().unwrap(),
    ];
    assert!(
        cli(home, &check, false)["error"]
            .as_str()
            .unwrap()
            .contains("unknown")
    );
    trust(home, &source);
    assert!(
        cli(home, &check, false)["error"]
            .as_str()
            .unwrap()
            .contains("disabled")
    );
    cli(home, &["enable", "--name", "local"], true);
    assert!(
        cli(home, &check, false)["error"]
            .as_str()
            .unwrap()
            .contains("Bun unavailable")
    );
    for data in ["{}", "[]", "[", "null"] {
        fs::write(&cases, data).unwrap();
        assert!(
            cli(home, &check, false)["error"]
                .as_str()
                .unwrap()
                .contains("cases.json")
        );
    }
    fs::File::create(&cases)
        .unwrap()
        .set_len(4 * 1024 * 1024 + 1)
        .unwrap();
    cli(home, &check, false);
    fs::remove_file(&cases).unwrap();
    cli(home, &check, false);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&source, &cases).unwrap();
        cli(home, &check, false);
    }
}

#[test]
fn middleware_hooks_assertions_and_failures() {
    let Some(bun) = std::env::var_os("MAGPIE_TEST_BUN") else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let source = home.join("local.mjs");
    let cases = home.join("cases.json");
    let marker = home.join("ran");
    let program = r#"
        import { writeFileSync } from "node:fs"
        if (process.env.MAGPIE_PLUGIN_TEST_KEY || process.cwd() === ORIGINAL) throw Error()
        writeFileSync(MARKER, import.meta.path)
        console.log("sensitive")
        export default {
          events: ["delta"],
          async onRequest(body, ctx) {
            if (body.wait) while (true) {}
            if (body.throw) throw Error("sensitive")
            if (body.reject) {
              ctx.reject(403, "blocked by policy")
              ctx.reject(500, "ignored")
            }
            ctx.state.prefix = ctx.options.prefix
            body.changed = true
            if (body.return) return body
          },
          onProvider(body, ctx) {
            if (ctx.provider.skip) return null
            return {...body, model: ctx.provider.model, protocol: ctx.protocol}
          },
          onEvent(body, ctx) {
            if (body.drop) return null
            if (body.hold) { ctx.state.part = body.hold; return }
            return {text: (ctx.state.prefix ?? "") + (ctx.state.part ?? "") + body.text}
          },
          onResponse(body, ctx) { return {...body, status: ctx.status} }
        }
    "#
    .replace("ORIGINAL", &json!(home).to_string())
    .replace("MARKER", &json!(marker).to_string());
    fs::write(&source, &program).unwrap();
    let run = |ok| middleware(home, Path::new(&bun), ok);
    fs::write(&cases, r#"[{"name":"test","request":{}}]"#).unwrap();
    run(false);
    let digest = trust(home, &source);
    run(false);
    cli(home, &["enable", "--name", "local"], true);
    fs::write(&source, format!("{program}\n")).unwrap();
    assert!(run(false)["error"].as_str().unwrap().contains("changed"));
    fs::write(&source, &program).unwrap();
    for invalid in [
        r#"[{"name":"empty"}]"#,
        r#"[{"name":"missing data","events":[{}]}]"#,
        r#"[{"name":"no input","expect_request":{}}]"#,
        r#"[{"name":"typo","request":{},"expect_requst":{}}]"#,
        r#"[{"name":"bad","request":{},"reject":{}}]"#,
    ] {
        fs::write(&cases, invalid).unwrap();
        assert!(run(false)["error"].as_str().unwrap().contains("cases.json"));
    }
    assert!(!marker.exists());
    fs::write(&cases, r#"[{"name":"timeout","request":{"wait":true}}]"#).unwrap();
    assert_eq!(run(false)["error"], "Bun plugin timed out");
    let copied = fs::read_to_string(&marker).unwrap();
    assert_ne!(Path::new(&copied), source);
    assert!(!Path::new(&copied).exists());
    let mut data = json!([
        {"name":"full","request":{"return":true},"options":{"prefix":"!"},"provider":{"model":"m"},
         "expect_request":{"return":true,"changed":true,"model":"m","protocol":"anthropic"},
         "events":[{"event":"delta","data":{"hold":"a"}},{"event":"delta","data":{"drop":true}},
                   {"event":"other","data":{}},{"event":"delta","data":{"text":"b"}},{"data":"[DONE]"}],
         "expect_events":[{"hold":"a"},{},{"text":"!ab"},"[DONE]"],
         "response":{},"expect_response":{"status":200}},
        {"name":"fresh state","events":[{"event":"delta","data":{"text":"c"}}],"expect_events":[{"text":"c"}]},
        {"name":"reject","request":{"reject":true},"provider":{},"reject":{"status":403,"message":"policy"}},
        {"name":"unchanged","request":{},"provider":{"skip":true},"events":[{"data":{}}]}
    ]);
    fs::write(&cases, data.to_string()).unwrap();
    let result = run(true);
    assert_eq!(result["sha256"], digest);
    assert_eq!(result["passed"], 4);
    assert_eq!(result["failed"], 0);
    data[0]["expect_request"] = json!({});
    data[0]["expect_events"] = json!([]);
    data[0]["expect_response"] = json!({});
    data[1]["request"] = json!({"throw":true});
    data[2]["reject"]["message"] = json!("absent");
    fs::write(&cases, data.to_string()).unwrap();
    let result = run(false);
    assert_eq!(result["failed"], 3);
    assert_eq!(
        result["cases"],
        json!([
            {"name":"full","failures":["request","events","response"]},
            {"name":"fresh state","failures":["hook_error"]},
            {"name":"reject","failures":["reject"]},
            {"name":"unchanged","failures":[]}
        ])
    );
    cli(home, &["disable", "--name", "local"], true);
    assert!(run(false)["error"].as_str().unwrap().contains("disabled"));
}

fn archive(home: &Path, entries: &[(&str, u8)]) -> String {
    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for (name, kind) in entries {
        let data = match *name {
            "package/package.json" => {
                r#"{"name":"test","version":"1.0.0","scripts":{"postinstall":"touch ran"},"dependencies":{"fake":"1"}}"#
            }
            "package/index.js" => "throw Error('must never execute')",
            _ => "",
        };
        let mut header = tar::Header::new_ustar();
        header.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
        header.set_entry_type(tar::EntryType::new(*kind));
        header.set_size(data.len() as u64);
        header.set_mode(0o777);
        header.set_cksum();
        tar.append(&header, data.as_bytes()).unwrap();
    }
    let bytes = tar.into_inner().unwrap().finish().unwrap();
    fs::write(home.join("test.tgz"), &bytes).unwrap();
    format!("sha512-{}", STANDARD.encode(Sha512::digest(bytes)))
}

const PACKAGE: &[(&str, u8)] = &[("package/package.json", b'0'), ("package/index.js", b'0')];

#[test]
fn unpack_requires_integrity_and_separate_approval() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let file = home.join("test.tgz");
    let path = home.join("review");
    let integrity = archive(home, PACKAGE);
    let args = [
        "unpack",
        file.to_str().unwrap(),
        "--dir",
        path.to_str().unwrap(),
        "--integrity",
    ];
    assert!(
        !command(home)
            .args(&args[..4])
            .output()
            .unwrap()
            .status
            .success()
    );
    for invalid in [
        "sha256-abc",
        "sha512-abc",
        &format!("{integrity} {integrity}"),
        &format!("sha512-{}", STANDARD.encode([0; 64])),
    ] {
        cli(home, &[&args[..], &[invalid]].concat(), false);
        assert!(!path.exists());
    }
    let report = cli(home, &[&args[..], &[integrity.as_str()]].concat(), true);
    assert_eq!(
        report["source"],
        cli(home, &["inspect", path.to_str().unwrap()], true)
    );
    assert_eq!(report["source"]["package"], "test");
    assert_eq!(report["source"]["version"], "1.0.0");
    assert_eq!(
        report["manifest_fields_to_review"],
        json!(["scripts", "dependencies"])
    );
    assert_eq!(report["files"], json!(["index.js", "package.json"]));
    assert_eq!(cli(home, &["list"], true)["plugins"], json!([]));
    assert!(!home.join(".config").exists());
    assert!(!path.join("ran").exists());
    assert!(!path.join("node_modules").exists());
    cli(home, &[&args[..], &[integrity.as_str()]].concat(), false);
    assert_eq!(trust(home, &path), report["source"]["sha256"]);
    assert_eq!(
        cli(home, &["list"], true)["plugins"][0]["status"],
        "disabled"
    );
}

#[test]
fn unpack_rejects_unsafe_entries_and_removes_partial_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let file = home.join("test.tgz");
    let path = home.join("review");
    for bad in [
        ("package/index.js", b'0'),
        ("package/a", b'1'),
        ("package/a", b'2'),
        ("package/a", b'3'),
        ("package/a", b'4'),
        ("package/a", b'6'),
        ("package/a", b'x'),
        ("package/a", b'L'),
        ("package/a", b'S'),
        ("package/../../outside", b'0'),
        ("package/./x", b'0'),
        ("package//x", b'0'),
        ("package/C:/x", b'0'),
        ("package/a\\b", b'0'),
        ("package/NUL.js", b'0'),
        ("package/index.js/sub", b'0'),
        ("package/bunfig.toml", b'0'),
        ("/absolute", b'0'),
        ("package/a\0hidden", b'0'),
        ("other/x", b'0'),
    ] {
        let integrity = archive(home, &[PACKAGE, &[bad]].concat());
        cli(
            home,
            &[
                "unpack",
                file.to_str().unwrap(),
                "--dir",
                path.to_str().unwrap(),
                "--integrity",
                &integrity,
            ],
            false,
        );
        assert_eq!(fs::read_dir(home).unwrap().count(), 1, "{bad:?}");
    }
}

#[test]
fn unpack_concurrent_publish_has_one_winner() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let integrity = archive(home, PACKAGE);
    let children: Vec<_> = (0..8)
        .map(|_| {
            command(home)
                .arg("unpack")
                .arg(home.join("test.tgz"))
                .arg("--dir")
                .arg(home.join("review"))
                .args(["--integrity", &integrity])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    let results: Vec<_> = children
        .into_iter()
        .map(|child| child.wait_with_output().unwrap())
        .collect();
    assert_eq!(results.iter().filter(|out| out.status.success()).count(), 1);
    assert_eq!(fs::read_dir(home).unwrap().count(), 2);
    assert_eq!(
        fs::read_to_string(home.join("review/index.js")).unwrap(),
        "throw Error('must never execute')"
    );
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
