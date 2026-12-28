use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{Compression, write::GzEncoder};
use serde_json::{Value, json};
use sha2::{Digest, Sha512};
use std::{fs, path::Path, process::Command};

fn cli(home: &Path, args: &[&str], ok: bool) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
        .env_clear()
        .env("HOME", home)
        .env("USERPROFILE", home)
        .current_dir(home)
        .arg("--home")
        .arg(home)
        .args(["plugin", "--json"])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        output.status.success(),
        ok,
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(if ok { &output.stdout } else { &output.stderr }).unwrap()
}

#[test]
fn review_only_archive_never_yields_an_approval() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for (name, contents) in [
        (
            "package/package.json",
            r#"{"name":"sample","version":"1.0.0","magpie":{"agent":"./test.agent.mjs","hooks":"test.hooks.mjs","gateway":"test.gateway.js"}}"#,
        ),
        ("package/test.agent.mjs", "throw Error('never run')"),
        ("package/test.hooks.mjs", "throw Error('never run')"),
        ("package/test.gateway.js", "throw Error('never run')"),
    ] {
        let mut header = tar::Header::new_ustar();
        header.set_size(contents.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append_data(&mut header, name, contents.as_bytes())
            .unwrap();
    }
    let bytes = tar.into_inner().unwrap().finish().unwrap();
    let pin = format!("sha512-{}", STANDARD.encode(Sha512::digest(&bytes)));
    fs::write(home.join("sample.tgz"), bytes).unwrap();
    let result = cli(
        home,
        &[
            "host",
            "unpack",
            "sample.tgz",
            "--integrity",
            &pin,
            "--dir",
            "pkg",
        ],
        true,
    );
    let report = cli(home, &["host", "inspect", "./pkg"], true);
    assert_eq!(report, result["source"]);
    assert_eq!(report["review_only"], true);
    assert_eq!(report["review_files"]["agent"], "./test.agent.mjs");
    assert_eq!(report["manifest"]["executable"]["hosts"], json!([]));
    assert_eq!(report["manifest"]["executable_declared"], json!([]));
    assert_eq!(
        report["manifest"]["non_executable_declared"],
        json!(["agent", "gateway", "hooks"])
    );
    assert!(report.get("entry").is_none());
    for cmd in ["add", "install"] {
        let local = cli(home, &[cmd, "./pkg"], true);
        assert_eq!(local["source"], report);
        assert_eq!(local["next"], result["next"]);
        assert!(!local["next"].as_str().unwrap().contains("host trust"));
    }
    let sha = report["sha256"].as_str().unwrap();
    cli(
        home,
        &[
            "host", "trust", "--name", "sample", "./pkg", "--sha256", sha,
        ],
        false,
    );
    cli(
        home,
        &["host", "inspect", "./pkg", "--middleware-entry"],
        false,
    );
    assert_eq!(cli(home, &["host", "list"], true), json!({"plugins":[]}));
    fs::write(home.join("pkg/test.agent.mjs"), "changed").unwrap();
    assert_ne!(
        cli(home, &["host", "inspect", "./pkg"], true)["sha256"],
        sha
    );
    fs::remove_file(home.join("pkg/test.gateway.js")).unwrap();
    cli(home, &["host", "inspect", "./pkg"], false);
}

#[test]
fn only_real_declared_files_are_reviewable_and_host_entries_take_priority() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let pkg = home.join("pkg");
    fs::create_dir(&pkg).unwrap();
    let manifest = |magpie: Value| {
        fs::write(
            pkg.join("package.json"),
            json!({"magpie":magpie}).to_string(),
        )
        .unwrap()
    };
    fs::write(pkg.join("test.agent.js"), "export default {}").unwrap();
    fs::write(pkg.join("test.hooks.js"), "throw Error()").unwrap();
    fs::create_dir(pkg.join("dir.agent.js")).unwrap();
    for bad in [
        json!({}),
        json!({"agent":true}),
        json!({"agent":"no.agent.js"}),
        json!({"agent":"../test.agent.js"}),
        json!({"agent":"dir.agent.js"}),
        json!({"hooks":"test.agent.js"}),
        json!({"hooks":"test.hooks.js","page":{"service":"service.js"}}),
        json!({"gateway":"test.agent.js"}),
        json!({"agent":"test.agent.js","hooks":"missing.hooks.mjs"}),
    ] {
        manifest(bad);
        cli(home, &["add", "./pkg"], false);
    }
    for (key, name) in [
        ("hooks", "test.hooks.ts"),
        ("hooks", "test.hooks.mts"),
        ("gateway", "test.gateway.mjs"),
    ] {
        fs::write(pkg.join(name), "throw Error('not a Bun entry')").unwrap();
        manifest(json!({(key):name}));
        let report = cli(home, &["host", "inspect", "./pkg"], true);
        assert_eq!(report["review_files"][key], name);
        assert_eq!(report["review_only"], true);
        cli(
            home,
            &[
                "host",
                "trust",
                "--name",
                "sample",
                "./pkg",
                "--sha256",
                report["sha256"].as_str().unwrap(),
            ],
            false,
        );
    }
    manifest(json!({"agent":"test.agent.js"}));
    assert_eq!(
        cli(home, &["add", "./pkg"], true)["source"]["review_only"],
        true
    );
    fs::write(pkg.join("index.js"), "export default {}").unwrap();
    let report = cli(home, &["host", "inspect", "./pkg"], true);
    assert_eq!(report["entry"], "index.js");
    assert!(report.get("review_only").is_none());
}
