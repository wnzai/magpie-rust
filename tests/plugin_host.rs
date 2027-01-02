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
    archive_with_manifest(
        home,
        entries,
        r#"{"name":"test","version":"1.0.0","scripts":{"postinstall":"touch ran"},"dependencies":{"fake":"1"}}"#,
    )
}

fn archive_with_manifest(home: &Path, entries: &[(&str, u8)], manifest: &str) -> String {
    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for (name, kind) in entries {
        let data = match *name {
            "package/package.json" => manifest,
            "package/repair.middleware.js" | "package/index.js" => {
                "throw Error('must never execute')"
            }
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
fn middleware_package_entry_is_a_reviewed_fallback() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let dir = home.join("community");
    fs::create_dir(&dir).unwrap();
    let manifest = dir.join("package.json");
    let inspect = |ok| cli(home, &["inspect", dir.to_str().unwrap()], ok);
    let declare = |entry: Value| {
        fs::write(
            &manifest,
            json!({"name":"review","version":"1.0.0","magpie":{"middleware":entry}}).to_string(),
        )
        .unwrap()
    };
    fs::write(
        dir.join("repair.middleware.js"),
        "throw Error('not executed')",
    )
    .unwrap();
    fs::write(home.join("outside.js"), "throw Error('outside')").unwrap();
    for bad in [
        json!("../outside.js"),
        json!(home.join("outside.js")),
        json!("missing.js"),
        json!(true),
    ] {
        declare(bad);
        inspect(false);
    }
    declare(json!("./repair.middleware.js"));
    let approved = inspect(true);
    let integrity = archive_with_manifest(
        home,
        &[
            ("package/package.json", b'0'),
            ("package/repair.middleware.js", b'0'),
        ],
        &fs::read_to_string(&manifest).unwrap(),
    );
    let report = cli(
        home,
        &[
            "unpack",
            home.join("test.tgz").to_str().unwrap(),
            "--dir",
            home.join("unpacked").to_str().unwrap(),
            "--integrity",
            &integrity,
        ],
        true,
    );
    assert_eq!(report["source"]["entry"], "./repair.middleware.js");
    assert_eq!(report["manifest_fields_to_review"], json!(["magpie"]));
    assert_eq!(approved["entry"], "./repair.middleware.js");
    assert_eq!(cli(home, &["list"], true)["plugins"], json!([]));
    fs::write(dir.join("index.mjs"), "export default {}").unwrap();
    let prior = inspect(true);
    assert_eq!(prior["entry"], "index.mjs");
    assert_ne!(prior["sha256"], approved["sha256"]);
}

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
              if (op === "soldOut") return {isError:true, content:[{type:"text",text:"sold out"}], debug:"sensitive"}
              if (op === "stock") return {isError:false, structuredContent:{available:42}, content:[{type:"text",text:"42 left"},{type:"text",text:"in stock"}]}
              if (op === "structured") return {structuredContent:{available:0},content:[], debug:"sensitive"}
              if (op === "emptyError") return {isError:true,content:[]}
              if (op === "blankDoc") return {isError:false,id:7,content:[]}
              if (op === "mixDoc") return {isError:false,id:7,content:[{type:"text",text:"intro"},{type:"code",body:"1+1"}]}
              if (op === "doc") return {isError:false,id:7,content:{body:"hello"}}
              if (op === "lines") return {isError:false,content:["a","b"]}
              if (op === "mix") return {isError:true,content:[{type:"text",text:"caption"},{type:"image",data:"abc"}]}
              if (op === "bare") return {isError:true,debug:"sensitive"}
              if (op === "blank") return {output:"",structuredContent:{available:3}}
              if (op === "body") return {isError:false,id:7,content:"hello"}
              if (op === "plain") return {isError:false,available:5}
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
    for op in [
        "exit",
        "throw",
        "wait",
        "wait",
        "wait",
        "ok",
        "soldOut",
        "stock",
        "structured",
        "emptyError",
        "blankDoc",
        "mixDoc",
        "doc",
        "lines",
        "mix",
        "bare",
        "blank",
        "body",
        "plain",
    ] {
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
    assert_eq!(frames.len(), 21);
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
    let by_id = |id: &str| &frames.iter().find(|frame| frame["id"] == id).unwrap()["result"];
    assert_eq!(
        by_id("soldOut"),
        &json!({"isError":true,"content":[{"type":"text","text":"sold out"}]})
    );
    assert_eq!(by_id("stock")["isError"], false);
    assert_eq!(by_id("stock")["structuredContent"], json!({"available":42}));
    assert_eq!(by_id("stock")["content"].as_array().unwrap().len(), 2);
    assert_eq!(
        by_id("structured")["structuredContent"],
        json!({"available":0})
    );
    assert_eq!(
        by_id("structured")["content"][0]["text"],
        r#"{"available":0}"#
    );
    for (op, content) in [
        ("doc", json!({"body":"hello"})),
        ("lines", json!(["a", "b"])),
        ("body", json!("hello")),
    ] {
        let record: Value =
            serde_json::from_str(by_id(op)["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(record["content"], content);
    }
    for op in ["blankDoc", "mixDoc"] {
        let record: Value =
            serde_json::from_str(by_id(op)["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(record["id"], 7);
        if op == "mixDoc" {
            assert_eq!(record["content"][1]["body"], "1+1");
        }
    }
    assert_eq!(by_id("mix")["content"][0]["text"], "caption");
    assert_eq!(by_id("mix")["isError"], true);
    assert_eq!(by_id("bare")["isError"], true);
    assert_eq!(by_id("blank")["content"][0]["text"], r#"{"available":3}"#);
    assert_eq!(by_id("emptyError")["isError"], true);
    assert_eq!(
        by_id("plain")["content"][0]["text"],
        r#"{"isError":false,"available":5}"#
    );
    assert!(marker.exists());
}

#[cfg(unix)]
#[test]
fn bun_resolution_prefers_path_and_ignores_untrusted_sources() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let isolated_home = root.join("isolated-home");
    let fake_env_home = root.join("fake-env-home");
    let project_cwd = root.join("project-cwd");
    let plugin_dir = root.join("plugin");
    let empty_path_dir = root.join("empty-path");
    let decoy_marker = root.join("decoy-ran");
    for dir in [
        &isolated_home,
        &fake_env_home,
        &project_cwd,
        &plugin_dir,
        &empty_path_dir,
    ] {
        fs::create_dir_all(dir).unwrap();
    }

    let write_decoy = |path: &Path| {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            path,
            format!(
                "#!/bin/sh\necho ran > '{}'\nexit 0\n",
                decoy_marker.display()
            ),
        )
        .unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    };
    for decoy in [
        project_cwd.join("bun"),
        project_cwd.join(".bun/bin/bun"),
        isolated_home.join("bun"),
        isolated_home.join(".bun/bin/bun"),
        isolated_home.join(".config/magpie-rust/bun"),
        fake_env_home.join(".bun/bin/bun"),
        plugin_dir.join("bun"),
    ] {
        write_decoy(&decoy);
    }

    let plugin_entry = plugin_dir.join("index.mjs");
    fs::write(
        &plugin_entry,
        format!(
            r#"
            export default {{
              server: async () => ({{
                tool: {{
                  check: {{
                    args: {{ type: "object", properties: {{}} }},
                    execute() {{
                      return {{
                        home_is_cwd: process.env.HOME === process.cwd(),
                        home_not_fake: process.env.HOME !== {fake},
                        has_secret: Boolean(process.env.MAGPIE_PLUGIN_TEST_KEY),
                        has_path: Boolean(process.env.PATH),
                      }}
                    }}
                  }}
                }}
              }})
            }}
            "#,
            fake = json!(fake_env_home),
        ),
    )
    .unwrap();

    let bin = env!("CARGO_BIN_EXE_magpie-rust");
    let cfg = isolated_home.join(".config/magpie-rust/magpie-rust.env");

    // Inspect, trust, enable, and register MCP route with minimal isolated env.
    let inspect = Command::new(bin)
        .env_clear()
        .env("MAGPIE_RUST_CONFIG", &cfg)
        .args([
            "plugin",
            "host",
            "--json",
            "inspect",
            plugin_dir.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(inspect.status.success());
    let digest = serde_json::from_slice::<Value>(&inspect.stdout).unwrap()["sha256"]
        .as_str()
        .unwrap()
        .to_owned();
    for args in [
        vec![
            "plugin",
            "host",
            "--json",
            "trust",
            "--name",
            "calc",
            plugin_dir.to_str().unwrap(),
            "--sha256",
            &digest,
        ],
        vec!["plugin", "host", "--json", "enable", "--name", "calc"],
        vec![
            "mcp", "add", "math", "--plugin", "calc", "--client", "claude",
        ],
    ] {
        let out = Command::new(bin)
            .env_clear()
            .env("MAGPIE_RUST_CONFIG", &cfg)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // 1. Unset PATH and relative/isolated PATH must report Bun unavailable and never run decoys.
    for path_opt in [
        None,
        Some(empty_path_dir.as_os_str().to_os_string()),
        Some(std::ffi::OsString::from(".:./bin")),
    ] {
        let mut direct = Command::new(bin);
        direct
            .env_clear()
            .env("HOME", &fake_env_home)
            .env("MAGPIE_RUST_HOME", &isolated_home)
            .env("MAGPIE_RUST_CONFIG", &cfg)
            .current_dir(&project_cwd)
            .args(["plugin", "host", "--json", "mcp", "--name", "calc"]);
        if let Some(p) = &path_opt {
            direct.env("PATH", p);
        }
        let out = direct.output().unwrap();
        assert!(!out.status.success());
        let err: Value = serde_json::from_slice(&out.stderr).unwrap();
        assert!(err["error"].as_str().unwrap().contains("Bun unavailable"));

        let mut probe = Command::new(bin);
        probe
            .env_clear()
            .env("HOME", &fake_env_home)
            .env("MAGPIE_RUST_HOME", &isolated_home)
            .env("MAGPIE_RUST_CONFIG", &cfg)
            .current_dir(&project_cwd)
            .args(["mcp", "doctor", "--probe", "math", "--json", "--strict"]);
        if let Some(p) = &path_opt {
            probe.env("PATH", p);
        }
        let out = probe.output().unwrap();
        assert!(!out.status.success());
        let rows: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(rows[0]["state"], "error");
        assert_eq!(rows[0]["detail"], "bun_unavailable");
        let hint = rows[0]["hint"].as_str().unwrap();
        assert!(hint.contains("PATH"));
        for secret in [&isolated_home, &fake_env_home, &project_cwd, &plugin_dir] {
            assert!(!hint.contains(secret.to_str().unwrap()));
        }
        assert!(!decoy_marker.exists());
    }

    let old_dir = root.join("old-runtime");
    fs::create_dir(&old_dir).unwrap();
    let old = old_dir.join("bun");
    fs::write(&old, "#!/bin/sh\necho 1.4.5\n").unwrap();
    fs::set_permissions(&old, fs::Permissions::from_mode(0o700)).unwrap();
    let out = Command::new(bin)
        .env_clear()
        .env("HOME", &fake_env_home)
        .env("MAGPIE_RUST_CONFIG", &cfg)
        .env("PATH", &old_dir)
        .args(["mcp", "doctor", "--probe", "math", "--json"])
        .output()
        .unwrap();
    let rows: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(rows[0]["detail"], "bun_unavailable");
    let hint = rows[0]["hint"].as_str().unwrap();
    assert!(
        hint.contains("Bun 1.4.5 is too old (requires >=1.5.0)"),
        "{hint}"
    );
    assert!(hint.contains("magpie-rust plugin host setup-bun"));
    assert!(!hint.contains(root.to_str().unwrap()));

    // 2. macOS GUI LaunchServices PATH must never execute decoys from cwd, --home, temp HOME, or plugin dir.
    let gui_probe = Command::new(bin)
        .env_clear()
        .env("HOME", &fake_env_home)
        .env("TMPDIR", &root)
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .env("MAGPIE_RUST_CONFIG", &cfg)
        .current_dir(&project_cwd)
        .args(["mcp", "doctor", "--probe", "math", "--json"])
        .output()
        .unwrap();
    assert!(gui_probe.status.success());
    assert!(!decoy_marker.exists());
    let rows: Value = serde_json::from_slice(&gui_probe.stdout).unwrap();
    if rows[0]["state"] == "error" {
        assert_eq!(rows[0]["detail"], "bun_unavailable");
        let hint = rows[0]["hint"].as_str().unwrap();
        assert!(hint.contains("PATH"));
        #[cfg(target_os = "macos")]
        {
            if !hint.contains("too old") {
                assert!(hint.contains("~/.bun/bin/bun"));
                assert!(hint.contains("/opt/homebrew/bin/bun"));
                assert!(hint.contains("/usr/local/bin/bun"));
            }
        }
    }

    // 3. When Bun is on PATH (before or after GUI system dirs), PATH wins across probe and mcp serve.
    let Some(real_bun) = std::env::var_os("MAGPIE_TEST_BUN") else {
        return;
    };
    let trusted_bin = root.join("trusted-bin");
    fs::create_dir_all(&trusted_bin).unwrap();
    symlink(Path::new(&real_bun), trusted_bin.join("bun")).unwrap();
    for path_val in [
        format!("{}:/usr/bin:/bin:/usr/sbin:/sbin", trusted_bin.display()),
        format!("/usr/bin:/bin:/usr/sbin:/sbin:{}", trusted_bin.display()),
    ] {
        let probe = Command::new(bin)
            .env_clear()
            .env("HOME", &fake_env_home)
            .env("TMPDIR", &root)
            .env("PATH", &path_val)
            .env("MAGPIE_RUST_CONFIG", &cfg)
            .env("MAGPIE_PLUGIN_TEST_KEY", "sensitive")
            .current_dir(&project_cwd)
            .args(["mcp", "doctor", "--probe", "math", "--json", "--strict"])
            .output()
            .unwrap();
        assert!(
            probe.status.success(),
            "probe failed for PATH={path_val}: {}",
            String::from_utf8_lossy(&probe.stdout)
        );
        let rows: Value = serde_json::from_slice(&probe.stdout).unwrap();
        assert_eq!(rows[0]["state"], "ok");
        assert_eq!(rows[0]["tools"], 1);

        let mut serve = Command::new(bin)
            .env_clear()
            .env("HOME", &fake_env_home)
            .env("TMPDIR", &root)
            .env("PATH", &path_val)
            .env("MAGPIE_RUST_CONFIG", &cfg)
            .env("MAGPIE_PLUGIN_TEST_KEY", "sensitive")
            .current_dir(&project_cwd)
            .args(["mcp", "serve", "--client", "claude"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = serve.stdin.take().unwrap();
        let mut stdout = std::io::BufReader::new(serve.stdout.take().unwrap());
        let mut read_frame = || {
            let mut line = String::new();
            std::io::BufRead::read_line(&mut stdout, &mut line).unwrap();
            serde_json::from_str::<Value>(&line).unwrap()
        };
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"2025-11-25","capabilities":{{}},"clientInfo":{{"name":"test","version":"1"}}}}}}"#
        )
        .unwrap();
        let _ = read_frame();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
        )
        .unwrap();
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{{}}}}"#
        )
        .unwrap();
        let list = read_frame();
        assert_eq!(list["result"]["tools"][0]["name"], "math__calc_check");
        writeln!(
            stdin,
            r#"{{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{{"name":"math__calc_check","arguments":{{}}}}}}"#
        )
        .unwrap();
        let call = read_frame();
        drop(stdin);
        let out = serve.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let payload: Value =
            serde_json::from_str(call["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(payload["home_is_cwd"], true);
        assert_eq!(payload["home_not_fake"], true);
        assert_eq!(payload["has_secret"], false);
        assert_eq!(payload["has_path"], false);
        assert!(!decoy_marker.exists());
    }
}

#[cfg(unix)]
#[test]
fn ordinary_stdio_mcp_works_under_gui_path_without_home_or_path_mutation() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let fake_home = root.join("fake-home");
    fs::create_dir_all(&fake_home).unwrap();
    let cfg = fake_home.join(".config/magpie-rust/magpie-rust.env");

    let script = root.join("plain_mcp.sh");
    fs::write(
        &script,
        r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-11-25","capabilities":{"tools":{}},"serverInfo":{"name":"plain","version":"1.0"}}}'
      ;;
    *'"method":"tools/list"'*)
      printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"env_check","description":"check","inputSchema":{"type":"object","properties":{}}}]}}'
      ;;
    *'"method":"tools/call"'*)
      if [ -n "${HOME+x}" ]; then has_home=true; else has_home=false; fi
      printf '{"jsonrpc":"2.0","id":3,"result":{"content":[{"type":"text","text":"{\\"has_home\\":%s,\\"path\\":\\"%s\\"}"}]}}\n' "$has_home" "${PATH:-}"
      ;;
  esac
done
"#,
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

    let bin = env!("CARGO_BIN_EXE_magpie-rust");
    let gui_path = "/usr/bin:/bin:/usr/sbin:/sbin";
    let add = Command::new(bin)
        .env_clear()
        .env("HOME", &fake_home)
        .env("TMPDIR", &root)
        .env("PATH", gui_path)
        .env("MAGPIE_RUST_CONFIG", &cfg)
        .args([
            "mcp",
            "add",
            "plain",
            "--client",
            "claude",
            "--",
            "/bin/sh",
            script.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        add.status.success(),
        "{}",
        String::from_utf8_lossy(&add.stderr)
    );

    let probe = Command::new(bin)
        .env_clear()
        .env("HOME", &fake_home)
        .env("TMPDIR", &root)
        .env("PATH", gui_path)
        .env("MAGPIE_RUST_CONFIG", &cfg)
        .args(["mcp", "doctor", "--probe", "plain", "--json", "--strict"])
        .output()
        .unwrap();
    assert!(
        probe.status.success(),
        "{}",
        String::from_utf8_lossy(&probe.stdout)
    );
    let rows: Value = serde_json::from_slice(&probe.stdout).unwrap();
    assert_eq!(rows[0]["state"], "ok");
    assert_eq!(rows[0]["tools"], 1);

    let mut serve = Command::new(bin)
        .env_clear()
        .env("HOME", &fake_home)
        .env("TMPDIR", &root)
        .env("PATH", gui_path)
        .env("MAGPIE_RUST_CONFIG", &cfg)
        .args(["mcp", "serve", "--client", "claude"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = serve.stdin.take().unwrap();
    let mut stdout = std::io::BufReader::new(serve.stdout.take().unwrap());
    let mut read_frame = || {
        let mut line = String::new();
        std::io::BufRead::read_line(&mut stdout, &mut line).unwrap();
        serde_json::from_str::<Value>(&line).unwrap()
    };
    writeln!(
        stdin,
        r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"protocolVersion":"2025-11-25","capabilities":{{}},"clientInfo":{{"name":"test","version":"1"}}}}}}"#
    )
    .unwrap();
    let _ = read_frame();
    writeln!(
        stdin,
        r#"{{"jsonrpc":"2.0","method":"notifications/initialized"}}"#
    )
    .unwrap();
    writeln!(
        stdin,
        r#"{{"jsonrpc":"2.0","id":2,"method":"tools/list","params":{{}}}}"#
    )
    .unwrap();
    let _ = read_frame();
    writeln!(
        stdin,
        r#"{{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{{"name":"plain__env_check","arguments":{{}}}}}}"#
    )
    .unwrap();
    let call = read_frame();
    drop(stdin);
    let out = serve.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let payload: Value =
        serde_json::from_str(call["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(payload["has_home"], false);
    assert_eq!(payload["path"], gui_path);
}

fn interactive_add(home: &Path, path: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    command
        .env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .arg("--home")
        .arg(home)
        .args(["plugin", "add"])
        .arg(path)
        .args(["--trust", "--json"]);
    command
}

#[test]
fn add_trust_refuses_pipes_and_dry_runs() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let out = interactive_add(home, home)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!out.status.success());
    let error: Value = serde_json::from_slice(&out.stderr).unwrap();
    let error = error["error"].as_str().unwrap();
    assert!(
        error.contains("interactive terminal")
            && error.contains("--sha256")
            && error.contains("plugin host enable")
    );
    assert!(
        !interactive_add(home, home)
            .arg("--dry-run")
            .output()
            .unwrap()
            .status
            .success()
    );
    assert_eq!(cli(home, &["list"], true)["plugins"], json!([]));
}

#[cfg(any(target_os = "linux", target_vendor = "apple"))]
#[test]
fn add_trust_terminal_requires_explicit_approval() {
    use std::{
        io::Read,
        os::fd::{AsRawFd, FromRawFd},
        ptr,
        time::{Duration, Instant},
    };
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let path = home.join("fixture");
    fs::create_dir(&path).unwrap();
    fs::write(path.join("package.json"),r#"{"name":"@magpie-community/opencode-demo-auth","version":"1.0.0","magpie":{"permissions":["usage:day"]}}"#).unwrap();
    fs::write(path.join("index.js"), "throw Error('never run')").unwrap();
    let reviewed = cli(home, &["inspect", path.to_str().unwrap()], true);
    let digest = reviewed["sha256"].as_str().unwrap();
    let terminal = |input: &[u8]| {
        let (mut master, mut slave) = (-1, -1);
        // SAFETY: openpty writes two descriptors on success. Each is owned
        // by exactly one File, and optional name and settings are omitted.
        let (mut master, slave) = unsafe {
            assert_eq!(
                libc::openpty(
                    &mut master,
                    &mut slave,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut()
                ),
                0
            );
            (fs::File::from_raw_fd(master), fs::File::from_raw_fd(slave))
        };
        let mut child = interactive_add(home, &path)
            .stdin(slave.try_clone().unwrap())
            .stderr(slave)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut prompt = Vec::new();
        let mut poll_fd = libc::pollfd {
            fd: master.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // PTYs may split even short writes. Wait for the complete question
        // before replying so the test also exercises the prompt flush.
        const QUESTION: &str = "as demo? [y/N]";
        while !prompt
            .windows(QUESTION.len())
            .any(|w| w == QUESTION.as_bytes())
        {
            let remaining = deadline.saturating_duration_since(Instant::now());
            // SAFETY: poll_fd is one initialized entry and master is still open.
            let ready = unsafe { libc::poll(&mut poll_fd, 1, remaining.as_millis() as i32) };
            if remaining.is_zero() || ready <= 0 || poll_fd.revents & libc::POLLIN == 0 {
                let _ = child.kill();
                let _ = child.wait();
                panic!("incomplete prompt: {}", String::from_utf8_lossy(&prompt));
            }
            let mut buf = [0; 128];
            let n = master.read(&mut buf).unwrap();
            assert_ne!(n, 0);
            prompt.extend_from_slice(&buf[..n]);
        }
        master.write_all(input).unwrap();
        let out = child.wait_with_output().unwrap();
        let prompt = String::from_utf8_lossy(&prompt);
        assert!(out.status.success(), "{prompt}");
        for expected in [
            "demo-auth",
            "1.0.0",
            "index.js",
            "Files 2",
            "usage:day",
            "Limitations",
            digest,
            QUESTION,
        ] {
            assert!(prompt.contains(expected), "{prompt}");
        }
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    for answer in [b"n\n".as_slice(), b"\x04", b"nope\n"] {
        assert_eq!(terminal(answer)["action"], "local_review");
        assert_eq!(cli(home, &["list"], true)["plugins"], json!([]));
    }
    assert_eq!(terminal(b"y\n")["action"], "trusted_enabled");
    let list = cli(home, &["list"], true);
    assert_eq!(list["plugins"][0]["status"], "enabled");
    assert_eq!(list["plugins"][0]["approval"]["sha256"], digest);
}

#[test]
fn configure_rejects_decoded_controls_and_flag_names_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let source = home.join("demo.mjs");
    fs::write(&source, "export default () => ({})").unwrap();
    let path = source.to_str().unwrap();
    let report = cli(home, &["inspect", path], true);
    cli(
        home,
        &[
            "trust",
            "--name",
            "demo",
            path,
            "--sha256",
            report["sha256"].as_str().unwrap(),
        ],
        true,
    );
    let registry = home.join(".config/magpie-rust/plugin-host.json");
    let before = fs::read(&registry).unwrap();
    for flag in [
        r#"--provider-option=demo.color="\u001b[31m""#,
        r#"--provider-option=demo.data=[{"nested":["\n"]}]"#,
        r#"--provider-option=demo.data={"bad\u007f":true}"#,
        "--provider-option=--flag.key=true",
        "--provider-option=demo.--flag=true",
        "--unset-provider-option=-flag.key",
        "--unset-provider-option=demo.-flag",
    ] {
        cli(
            home,
            &[
                "configure",
                "--name",
                "demo",
                "--provider-option=demo.first=true",
                flag,
            ],
            false,
        );
        assert_eq!(fs::read(&registry).unwrap(), before, "{flag}");
    }
    let file = home.join("tools.json");
    fs::write(&file, r#"{"nested":[{"\u001b":true}]}"#).unwrap();
    cli(
        home,
        &[
            "configure",
            "--name",
            "demo",
            "--file",
            file.to_str().unwrap(),
        ],
        false,
    );
    assert_eq!(fs::read(registry).unwrap(), before);
}

#[test]
fn runtime_only_configuration_is_reported_by_configure_and_list() {
    for flag in [
        "--idle-timeout-secs=5",
        "--env-allow=DEMO_VAR",
        "--inherit-path=true",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let source = home.join("local.mjs");
        fs::write(&source, "export default () => ({})").unwrap();
        trust(home, &source);
        let listed = || cli(home, &["list"], true)["plugins"][0]["configured"].clone();
        assert_eq!(listed(), false);
        let result = cli(home, &["configure", "--name", "local", flag], true);
        assert_eq!(result["configured"], true, "{flag}");
        assert_eq!(listed(), true, "{flag}");
    }
}
