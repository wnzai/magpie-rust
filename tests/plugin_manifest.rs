use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{Compression, write::GzEncoder};
use serde_json::{Value, json};
use sha2::{Digest, Sha512};
use std::{collections::BTreeSet, fs, path::Path, process::Command};

fn cli(home: &Path, args: &[&str], ok: bool) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
        .env_clear()
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("TMPDIR", home)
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
        "stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if ok {
        serde_json::from_slice(&out.stdout).unwrap()
    } else {
        assert!(out.stdout.is_empty());
        serde_json::from_slice(&out.stderr).unwrap()
    }
}

fn make_tarball(dest: &Path, entries: &[(&str, &str)]) -> String {
    let mut tar = tar::Builder::new(GzEncoder::new(Vec::new(), Compression::fast()));
    for (name, data) in entries {
        let mut header = tar::Header::new_ustar();
        header.as_mut_bytes()[..name.len()].copy_from_slice(name.as_bytes());
        header.set_entry_type(tar::EntryType::file());
        header.set_size(data.len() as u64);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append(&header, data.as_bytes()).unwrap();
    }
    let bytes = tar.into_inner().unwrap().finish().unwrap();
    fs::write(dest, &bytes).unwrap();
    format!("sha512-{}", STANDARD.encode(Sha512::digest(bytes)))
}

#[test]
fn unpack_and_inspect_match_with_capabilities_redaction_and_legacy_approval_compat() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let archive = home.join("hybrid.tgz");
    let manifest = json!({
        "name": "@synthetic/hybrid-pack",
        "version": "2.0.0",
        "main": "./index.mjs",
        "scripts": { "postinstall": "echo SYNTH_NO_RUN" },
        "dependencies": { "bundled-lib": "1.0.0" },
        "config": { "secret": "SYNTH_CONFIG_VALUE" },
        "magpie": {
            "middleware": "./separate.middleware.js",
            "agent": "./connector.agent.js",
            "hooks": "./life.hooks.mjs",
            "page": {
                "title": "SYNTH_PAGE_NAME",
                "file": "page/index.html",
                "service": { "port": 3998, "option": "port" }
            },
            "panels": [{ "slot": "agents", "file": "page/panel.html" }],
            "actions": [{ "id": "open", "menu": "agent" }],
            "gateway": "./ext.gateway.js",
            "permissions": ["skills:read", "providers:list", "sk-SYNTH_BAD_PERM"],
            "providers": { "fake": { "risk": true, "token": "SYNTH_PROV_TOKEN" } },
            "options": { "apiKey": "sk-SYNTH_OPT_TOKEN", "baseUrl": "https://SYNTH_OPT_HOST" },
            "maxConcurrency": 4
        }
    });
    let integrity = make_tarball(
        &archive,
        &[
            ("package/package.json", &manifest.to_string()),
            ("package/index.mjs", "export default {}"),
            (
                "package/separate.middleware.js",
                "export function onRequest() {}",
            ),
        ],
    );
    let dest = home.join("unpacked");
    let unpacked = cli(
        home,
        &[
            "unpack",
            archive.to_str().unwrap(),
            "--dir",
            dest.to_str().unwrap(),
            "--integrity",
            &integrity,
        ],
        true,
    );
    let inspected = cli(home, &["inspect", dest.to_str().unwrap()], true);

    // unpack's `source` must match `inspect` verbatim.
    assert_eq!(unpacked["source"], inspected);
    assert_eq!(
        unpacked["manifest_fields_to_review"],
        json!(["scripts", "dependencies", "config", "magpie"])
    );
    assert_eq!(inspected["entry"], "./index.mjs");
    assert_eq!(inspected["manifest"]["executable"]["entry_source"], "main");
    assert_eq!(
        inspected["manifest"]["executable_declared"],
        json!(["module_entry"])
    );
    assert_eq!(
        inspected["manifest"]["permissions"],
        json!(["providers:list", "skills:read"])
    );
    for cap in [
        "actions",
        "agent",
        "config",
        "dependencies",
        "gateway",
        "hooks",
        "max_concurrency",
        "middleware",
        "options",
        "page",
        "page_service",
        "panels",
        "permissions",
        "providers",
        "scripts",
    ] {
        assert!(
            inspected["manifest"]["non_executable_declared"]
                .as_array()
                .unwrap()
                .contains(&json!(cap)),
            "missing non_executable_declared {cap}: {inspected}"
        );
    }

    // Ensure no synthetic option/config/provider/display secret values appear in unpack or inspect.
    let combined = format!("{unpacked}{inspected}");
    for secret in [
        "SYNTH_NO_RUN",
        "SYNTH_CONFIG_VALUE",
        "SYNTH_PAGE_NAME",
        "SYNTH_BAD_PERM",
        "SYNTH_PROV_TOKEN",
        "SYNTH_OPT_TOKEN",
        "SYNTH_OPT_HOST",
    ] {
        assert!(!combined.contains(secret), "leaked {secret}");
    }

    // Trust and enable using inspect's sha256; verify persisted plugin-host.json keeps legacy 5-field Approval.
    let sha = inspected["sha256"].as_str().unwrap();
    cli(
        home,
        &[
            "trust",
            "--name",
            "hybrid",
            dest.to_str().unwrap(),
            "--sha256",
            sha,
        ],
        true,
    );
    cli(home, &["enable", "--name", "hybrid"], true);

    let state_path = home.join(".config/magpie-rust/plugin-host.json");
    let state: Value = serde_json::from_slice(&fs::read(&state_path).unwrap()).unwrap();
    let approval_keys: BTreeSet<&str> = state["hybrid"]["approval"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        approval_keys,
        BTreeSet::from(["entry", "package", "path", "sha256", "version"])
    );

    // Simulate a legacy plugin-host.json written by an older release (no generation/previous, 5-field approval).
    let legacy = json!({
        "legacy": {
            "approval": {
                "path": inspected["path"],
                "entry": inspected["entry"],
                "package": inspected["package"],
                "version": inspected["version"],
                "sha256": inspected["sha256"]
            },
            "enabled": false
        }
    });
    fs::write(&state_path, serde_json::to_vec_pretty(&legacy).unwrap()).unwrap();
    let listed = cli(home, &["list"], true);
    assert_eq!(listed["plugins"][0]["name"], "legacy");
    assert_eq!(listed["plugins"][0]["status"], "disabled");
    cli(home, &["enable", "--name", "legacy"], true);
    let listed = cli(home, &["list"], true);
    assert_eq!(listed["plugins"][0]["status"], "enabled");
}

#[test]
fn middleware_only_unpack_and_non_executable_manifest_rejection() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();

    // 1. Middleware-only package succeeds and marks hosts=["middleware"], options redacted.
    let mw_tgz = home.join("mw.tgz");
    let mw_manifest = json!({
        "name": "@synthetic/mw-pack",
        "version": "0.2.0",
        "magpie": {
            "middleware": "./strip.middleware.js",
            "options": { "secretPhrase": "SYNTH_MW_OPT_SECRET" }
        }
    });
    let mw_integrity = make_tarball(
        &mw_tgz,
        &[
            ("package/package.json", &mw_manifest.to_string()),
            (
                "package/strip.middleware.js",
                "export function onResponse(b) { return b }",
            ),
        ],
    );
    let mw_dest = home.join("mw-dir");
    let unpacked = cli(
        home,
        &[
            "unpack",
            mw_tgz.to_str().unwrap(),
            "--dir",
            mw_dest.to_str().unwrap(),
            "--integrity",
            &mw_integrity,
        ],
        true,
    );
    let inspected = cli(home, &["inspect", mw_dest.to_str().unwrap()], true);
    assert_eq!(unpacked["source"], inspected);
    assert_eq!(
        inspected["manifest"]["executable"]["entry_source"],
        "magpie.middleware"
    );
    assert_eq!(
        inspected["manifest"]["executable"]["hosts"],
        json!(["middleware"])
    );
    assert_eq!(
        inspected["manifest"]["executable_declared"],
        json!(["middleware"])
    );
    assert_eq!(
        inspected["manifest"]["non_executable_declared"],
        json!(["options"])
    );
    assert!(!unpacked.to_string().contains("SYNTH_MW_OPT_SECRET"));

    // 2. Static pages and declared files can be reviewed. Page services remain unsupported.
    for (name, magpie_obj, extra_file) in [
        (
            "agent-only",
            json!({ "agent": "./a.agent.js" }),
            ("package/a.agent.js", "export default {}"),
        ),
        (
            "page-only",
            json!({ "page": { "title": "P", "file": "page/index.html" } }),
            ("package/page/index.html", "<h1>x</h1>"),
        ),
        (
            "page-service",
            json!({"page":{"file":"page/index.html","service":{"port":3000}}}),
            ("package/page/index.html", "<h1>service</h1>"),
        ),
        (
            "mail-watch",
            json!({ "hooks": "./mail-watch.hooks.js" }),
            ("package/mail-watch.hooks.js", "throw Error('never run')"),
        ),
        (
            "hooks-only",
            json!({ "hooks": "./h.hooks.mjs" }),
            ("package/h.hooks.mjs", "export default {}"),
        ),
    ] {
        let dir = home.join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("package.json"),
            json!({ "name": name, "version": "1.0.0", "magpie": magpie_obj }).to_string(),
        )
        .unwrap();
        let rel = extra_file.0.strip_prefix("package/").unwrap();
        let full = dir.join(rel);
        if let Some(p) = full.parent() {
            fs::create_dir_all(p).unwrap();
        }
        fs::write(full, extra_file.1).unwrap();
        let inspected = cli(
            home,
            &["inspect", dir.to_str().unwrap()],
            name != "page-service",
        );
        if name == "page-service" {
            assert!(inspected["error"].is_string());
            continue;
        }
        if name == "page-only" {
            assert_eq!(inspected["page_only"], true);
            assert_eq!(inspected["page_file"], "page/index.html");
        } else {
            assert_eq!(inspected["review_only"], true);
            assert_eq!(inspected["manifest"]["executable"]["hosts"], json!([]));
            assert_eq!(inspected["manifest"]["executable_declared"], json!([]));
        }
        cli(
            home,
            &[
                "trust",
                "--name",
                "sample",
                dir.to_str().unwrap(),
                "--sha256",
                inspected["sha256"].as_str().unwrap(),
            ],
            false,
        );
    }
}
