use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{Compression, write::GzEncoder};
use serde_json::{Value, json};
use sha2::{Digest, Sha512};
use std::{fs, process::Command};

#[test]
fn unpack_distinguishes_main_entries_offline_pages_and_unsupported_services() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
            .env_clear()
            .env("HOME", home)
            .env("USERPROFILE", home)
            .env("TMPDIR", home)
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .current_dir(home)
            .arg("--home")
            .arg(home)
            .args(["plugin", "--json"])
            .args(args)
            .output()
            .unwrap()
    };
    for (name, main, service, missing_asset, status) in [
        ("main", true, false, false, "bun_entry"),
        ("service", true, true, false, "bun_entry"),
        ("offline", false, false, false, "offline_page"),
        ("missing", false, false, true, "unsupported_page"),
    ] {
        let mut manifest =
            json!({"name":name,"version":"1.0.0","magpie":{"page":{"file":"page.html"}}});
        if main {
            manifest["main"] = json!("entry.js");
        }
        if service {
            manifest["magpie"]["page"]["service"] = json!("entry.js");
        }
        let page = if missing_asset {
            "<script src='missing.js'></script>"
        } else {
            "<h1>OrcaQA snapshot</h1>"
        };
        let package = manifest.to_string();
        let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
        for (path, contents) in [
            ("package/package.json", package.as_str()),
            ("package/page.html", page),
            (
                "package/entry.js",
                "throw new Error('fixture must stay static');",
            ),
        ] {
            let mut header = tar::Header::new_ustar();
            header.set_size(contents.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, path, contents.as_bytes())
                .unwrap();
        }
        let bytes = tar.into_inner().unwrap().finish().unwrap();
        let integrity = format!("sha512-{}", STANDARD.encode(Sha512::digest(&bytes)));
        fs::write(home.join("page.tgz"), bytes).unwrap();
        let out = cli(&[
            "host",
            "unpack",
            "page.tgz",
            "--integrity",
            &integrity,
            "--dir",
            name,
        ]);
        assert!(out.status.success());
        let result: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(result["action"], "unpacked_for_review");
        assert_eq!(result["executed"], false);
        assert_eq!(result["compatibility"]["status"], status);
        assert_eq!(
            result["source"]["manifest"]["executable"]["entry_source"],
            if main { json!("main") } else { Value::Null }
        );
        let next = result["next"].as_str().unwrap();
        assert_eq!(next.contains("plugin host page"), status == "offline_page");
        assert_eq!(next.contains("page service is unsupported"), service);
        if missing_asset {
            assert_eq!(next, result["source"]["page_preview_error"]);
        }
        let checked = cli(&["check", &format!("./{name}")]);
        let checked: Value = serde_json::from_slice(&checked.stdout).unwrap();
        assert_eq!(checked["items"][0]["status"], status);
        assert_eq!(checked["executed"], false);

        let sha = result["source"]["sha256"].as_str().unwrap();
        let store = home.join(".config/magpie-rust/plugin-packages");
        fs::create_dir_all(&store).unwrap();
        fs::rename(home.join(name), store.join(sha)).unwrap();
        let output = format!("{name}.html");
        let exported = cli(&["host", "page", "--sha256", sha, "--output", &output]);
        assert_eq!(exported.status.success(), status == "offline_page");
        assert_eq!(home.join(output).exists(), status == "offline_page");
    }
}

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
