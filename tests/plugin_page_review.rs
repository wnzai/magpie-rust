use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{Compression, write::GzEncoder};
use serde_json::{Value, json};
use sha2::{Digest, Sha512};
use std::{fs, process::Command};

#[test]
fn static_page_archive_is_reviewable_but_not_trustable() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for (name, contents) in [
        (
            "package/package.json",
            r#"{"name":"page","version":"0.1.3","magpie":{"page":{"file":"page/index.html"}}}"#,
        ),
        ("package/page/index.html", "<script src='app.js'></script>"),
        ("package/page/app.js", "throw Error('must not run')"),
    ] {
        let mut header = tar::Header::new_ustar();
        header.set_size(contents.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append_data(&mut header, name, contents.as_bytes())
            .unwrap();
    }
    let bytes = tar.into_inner().unwrap().finish().unwrap();
    let integrity = format!("sha512-{}", STANDARD.encode(Sha512::digest(&bytes)));
    fs::write(home.join("page.tgz"), bytes).unwrap();
    let cli = |args: &[&str], ok: bool| {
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
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(if ok { &output.stdout } else { &output.stderr }).unwrap()
    };
    let result = cli(
        &[
            "host",
            "unpack",
            "page.tgz",
            "--integrity",
            &integrity,
            "--dir",
            "page",
        ],
        true,
    );
    let report = cli(&["host", "inspect", "./page"], true);
    assert_eq!(report["page_only"], true);
    assert_eq!(report, result["source"]);
    for cmd in ["add", "install"] {
        let local = cli(&[cmd, "./page"], true);
        assert_eq!(local["source"], report);
        assert!(!local["next"].as_str().unwrap().contains("host trust"));
    }
    let sha = report["sha256"].as_str().unwrap();
    assert_eq!(sha.len(), 64);
    cli(
        &[
            "host", "trust", "--name", "usage", "./page", "--sha256", sha,
        ],
        false,
    );
    assert_eq!(cli(&["host", "list"], true), json!({"plugins":[]}));
}
