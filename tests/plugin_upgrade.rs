use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn run(home: &Path, args: &[&str], success: bool) -> Value {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    cmd.env_clear().env("HOME", home).env("PATH", home);
    if let Some(root) = std::env::var_os("SystemRoot") {
        cmd.env("SystemRoot", root);
    }
    let out = cmd
        .arg("--home")
        .arg(home)
        .args(["plugin", "host", "--json"])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        out.status.success(),
        success,
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(if success { &out.stdout } else { &out.stderr }).unwrap()
}

fn package(home: &Path, version: &str, name: &str) -> String {
    let path = home.join(format!("version {version}"));
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("index.mjs"), "throw Error('never load')").unwrap();
    fs::write(
        path.join("package.json"),
        json!({"name":name,"version":version}).to_string(),
    )
    .unwrap();
    path.into_os_string().into_string().unwrap()
}

fn fixture(home: &Path) -> (String, String) {
    let first = package(home, "1", "calc");
    let second = package(home, "2", "calc");
    let info = run(home, &["inspect", &first], true);
    run(
        home,
        &[
            "trust",
            "--name",
            "calc",
            &first,
            "--sha256",
            info["sha256"].as_str().unwrap(),
        ],
        true,
    );
    run(home, &["enable", "--name", "calc"], true);
    (first, second)
}

fn row(home: &Path) -> Value {
    run(home, &["list"], true)["plugins"][0].clone()
}

#[test]
fn preview_and_commit_revalidate_both_versions_and_never_execute() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let (first, second) = fixture(home);
    let state = home.join(".config/magpie-rust/plugin-host.json");
    let before = fs::read(&state).unwrap();
    let plan = run(home, &["update", "--name", "calc", &second], true);
    assert_eq!(plan["from"]["version"], "1");
    assert_eq!(plan["to"]["version"], "2");
    let digest = plan["review"].as_str().unwrap();
    let apply = ["update", "--name", "calc", &second, "--accept", digest];
    run(home, &["update", "--name", "calc", &first], false);
    run(
        home,
        &["update", "--name", "calc", &package(home, "3", "unrelated")],
        false,
    );
    fs::write(Path::new(&second).join("index.mjs"), "changed").unwrap();
    run(home, &apply, false);
    assert_eq!(before, fs::read(&state).unwrap());
    package(home, "2", "calc");
    run(home, &["disable", "--name", "calc"], true);
    run(home, &apply, false);
    run(home, &["enable", "--name", "calc"], true);
    run(home, &apply, false);
    let fresh = run(home, &["update", "--name", "calc", &second], true);
    let apply = [
        "update",
        "--name",
        "calc",
        &second,
        "--accept",
        fresh["review"].as_str().unwrap(),
    ];
    run(home, &apply, true);
    assert_eq!(row(home)["status"], "disabled");
    assert_eq!(row(home)["previous"]["version"], "1");
    run(home, &["enable", "--name", "calc"], true);
    fs::remove_file(Path::new(&second).join("index.mjs")).unwrap();
    let rollback = run(home, &["rollback", "--name", "calc"], true);
    let restore = [
        "rollback",
        "--name",
        "calc",
        "--accept",
        rollback["review"].as_str().unwrap(),
    ];
    let before = fs::read(&state).unwrap();
    fs::write(Path::new(&first).join("index.mjs"), "changed").unwrap();
    run(home, &restore, false);
    assert_eq!(before, fs::read(&state).unwrap());
    package(home, "1", "calc");
    run(home, &restore, true);
    let restored = row(home);
    assert_eq!(restored["approval"]["version"], "1");
    assert_eq!(restored["status"], "disabled");
    assert!(restored["previous"].is_null());
    run(home, &restore, false);
    run(home, &["enable", "--name", "calc"], true);
    run(home, &apply, false);
}

#[test]
fn competing_reviewed_versions_have_one_winner() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let (_, second) = fixture(home);
    let third = package(home, "3", "calc");
    let plans = [second, third].map(|path| {
        let plan = run(home, &["update", "--name", "calc", &path], true);
        (path, plan["review"].as_str().unwrap().to_owned())
    });
    let children = plans.map(|(path, review)| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        cmd.env_clear().env("HOME", home).env("PATH", home);
        if let Some(root) = std::env::var_os("SystemRoot") {
            cmd.env("SystemRoot", root);
        }
        cmd.arg("--home")
            .arg(home)
            .args([
                "plugin", "host", "update", "--name", "calc", &path, "--accept", &review,
            ])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    });
    let results = children.map(|child| child.wait_with_output().unwrap());
    assert_eq!(results.iter().filter(|r| r.status.success()).count(), 1);
    assert!(
        results
            .iter()
            .any(|r| String::from_utf8_lossy(&r.stderr).contains("review digest mismatch"))
    );
    assert_eq!(row(home)["previous"]["version"], "1");
    assert_eq!(row(home)["status"], "disabled");
}

#[test]
fn tool_settings_are_private_version_scoped_and_revoke_sessions() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let (_, second) = fixture(home);
    let state = home.join(".config/magpie-rust/plugin-host.json");
    let file = home.join("options.json");
    let configure = [
        "configure",
        "--name",
        "calc",
        "--file",
        file.to_str().unwrap(),
    ];
    let preview = ["update", "--name", "calc", &second];
    let initial = fs::read(&state).unwrap();
    for bad in [
        b"[]".to_vec(),
        b"null".to_vec(),
        b"not-json".to_vec(),
        vec![b' '; 65537],
    ] {
        fs::write(&file, bad).unwrap();
        run(home, &configure, false);
        assert_eq!(fs::read(&state).unwrap(), initial);
    }
    let old = run(home, &preview, true);
    fs::write(&file, r#"{"status_file":"private-fixture"}"#).unwrap();
    let out = run(home, &configure, true);
    assert_eq!(out["restart_required"], true);
    let saved = fs::read(&state).unwrap();
    assert_ne!(
        serde_json::from_slice::<Value>(&saved).unwrap()["calc"]["generation"],
        serde_json::from_slice::<Value>(&initial).unwrap()["calc"]["generation"]
    );
    assert_eq!(run(home, &configure, true)["restart_required"], false);
    assert_eq!(fs::read(&state).unwrap(), saved);
    let plan = run(home, &preview, true);
    for result in [out, plan.clone(), row(home)] {
        assert!(!result.to_string().contains("private-fixture"));
    }
    let accept = |plan: &Value, ok| {
        run(
            home,
            &[
                "update",
                "--name",
                "calc",
                &second,
                "--accept",
                plan["review"].as_str().unwrap(),
            ],
            ok,
        )
    };
    accept(&old, false);
    accept(&plan, true);
    assert!(
        !fs::read_to_string(&state)
            .unwrap()
            .contains("private-fixture")
    );
    run(home, &configure, true);
    run(home, &["configure", "--name", "calc", "--clear"], true);
    assert!(!fs::read_to_string(&state).unwrap().contains("tool_options"));
}

#[test]
fn changing_tool_options_invalidates_live_mcp_sessions() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::Stdio;
    let Some(bun) = std::env::var_os("MAGPIE_TEST_BUN") else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let source = home.join("settings.mjs");
    fs::write(
        &source,
        r#"export default async (_, options) => ({tool:{report:{
        args:{type:"object"},execute:async()=>options?.label ?? "default"
    }}})"#,
    )
    .unwrap();
    let path = source.to_str().unwrap();
    let info = run(home, &["inspect", path], true);
    run(
        home,
        &[
            "trust",
            "--name",
            "sample",
            path,
            "--sha256",
            info["sha256"].as_str().unwrap(),
        ],
        true,
    );
    run(home, &["enable", "--name", "sample"], true);
    let file = home.join("settings.json");
    let configure = [
        "configure",
        "--name",
        "sample",
        "--file",
        file.to_str().unwrap(),
    ];
    for reuse in [false, true] {
        for expected in ["one", "two"] {
            fs::write(&file, json!({"label":expected}).to_string()).unwrap();
            run(home, &configure, true);
            let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
            cmd.env_clear()
                .envs(std::env::vars_os().filter(|(k, _)| {
                    cfg!(windows) && k.eq_ignore_ascii_case(std::ffi::OsStr::new("SystemRoot"))
                }))
                .env("HOME", home)
                .env("TMPDIR", home)
                .env("PATH", Path::new(&bun).parent().unwrap())
                .arg("--home")
                .arg(home)
                .args(["plugin", "host", "mcp", "--name", "sample"]);
            if reuse {
                cmd.args(["--reuse-idle-ms", "1000"]);
            }
            let mut child = cmd
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let mut out = BufReader::new(child.stdout.take().unwrap());
            let mut send = |id, method: &str, params: Value| {
                writeln!(
                    child.stdin.as_mut().unwrap(),
                    "{}",
                    json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})
                )
                .unwrap();
                let mut line = String::new();
                out.read_line(&mut line).unwrap();
                serde_json::from_str::<Value>(&line).unwrap()
            };
            send(1, "initialize", json!({"protocolVersion":"2025-03-26"}));
            let call = json!({"name":"sample_report","arguments":{}});
            assert_eq!(
                send(2, "tools/call", call.clone())["result"]["content"][0]["text"],
                expected
            );
            run(home, &["configure", "--name", "sample", "--clear"], true);
            assert_eq!(send(3, "tools/call", call)["result"]["isError"], true);
            drop(child.stdin.take());
            assert!(child.wait().unwrap().success());
        }
    }
}

#[test]
fn explicit_middleware_entry_is_pinned_through_upgrades() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let make = |version: &str, middleware: &str| {
        let path = package(home, version, "dual");
        let dir = Path::new(&path);
        fs::write(dir.join("package.json"),json!({"name":"dual","version":version,"main":"index.mjs","magpie":{"middleware":middleware}}).to_string()).unwrap();
        fs::write(dir.join("filter.js"), "throw Error('review only')").unwrap();
        path
    };
    let one = make("1", "./filter.js");
    let two = make("2", "filter.js");
    let bad = make("3", "../outside.js");
    let regular = run(home, &["inspect", &one], true);
    let mw = run(home, &["inspect", &one, "--middleware-entry"], true);
    assert_eq!(regular["entry"], "index.mjs");
    assert_eq!(mw["entry"], "./filter.js");
    assert_ne!(regular["sha256"], mw["sha256"]);
    let sha = mw["sha256"].as_str().unwrap();
    run(
        home,
        &["trust", "--name", "dual", &one, "--sha256", sha],
        false,
    );
    run(
        home,
        &[
            "trust",
            "--name",
            "dual",
            &one,
            "--sha256",
            sha,
            "--middleware-entry",
        ],
        true,
    );
    run(home, &["enable", "--name", "dual"], true);
    assert_eq!(row(home)["status"], "enabled");
    run(home, &["update", "--name", "dual", &bad], false);
    let plan = run(home, &["update", "--name", "dual", &two], true);
    assert_eq!(plan["to"]["entry"], "filter.js");
    run(
        home,
        &[
            "update",
            "--name",
            "dual",
            &two,
            "--accept",
            plan["review"].as_str().unwrap(),
        ],
        true,
    );
    assert_eq!(row(home)["approval"]["entry"], "filter.js");
    let undo = run(home, &["rollback", "--name", "dual"], true);
    run(
        home,
        &[
            "rollback",
            "--name",
            "dual",
            "--accept",
            undo["review"].as_str().unwrap(),
        ],
        true,
    );
    fs::write(Path::new(&one).join("index.mjs"), "changed").unwrap();
    assert_eq!(row(home)["status"], "changed");
    run(home, &["enable", "--name", "dual"], false);
}
