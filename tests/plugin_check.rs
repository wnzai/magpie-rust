use serde_json::{Value, json};
use std::{fs, process::Command};

#[test]
fn mixed_check_is_read_only_and_continues_after_a_bad_input() {
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    for (name, manifest, file) in [
        (
            "tools",
            json!({"main":"index.js","scripts":{"install":"DO_NOT_PRINT"},"magpie":{"options":{"password":"DO_NOT_PRINT"}}}),
            "index.js",
        ),
        (
            "agent",
            json!({"magpie":{"agent":"x.agent.js"}}),
            "x.agent.js",
        ),
        (
            "page",
            json!({"magpie":{"page":{"file":"index.html"},"permissions":["unavailable:read"]}}),
            "index.html",
        ),
        (
            "filter",
            json!({"magpie":{"middleware":"filter.js"}}),
            "filter.js",
        ),
    ] {
        let dir = h.join(name);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("package.json"), manifest.to_string()).unwrap();
        fs::write(dir.join(file), "throw new Error('DO_NOT_PRINT')").unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
        .env_clear()
        .env("HOME", h)
        .env("TMPDIR", h)
        .current_dir(h)
        .arg("--home")
        .arg(h)
        .args([
            "plugin",
            "check",
            "./tools",
            "./missing",
            "./agent",
            "./page",
            "./filter",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["executed"], false);
    assert!(!v.to_string().contains("DO_NOT_PRINT"));
    let states: Vec<_> = v["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["status"].as_str().unwrap())
        .collect();
    assert_eq!(
        states,
        [
            "bun_entry",
            "error",
            "review_only",
            "unsupported_page",
            "middleware_entry"
        ],
        "{v}"
    );
    assert_eq!(v["failed"], 3);
    assert!(!h.join(".config").exists());
}

#[test]
fn offline_page_requires_local_assets_but_does_not_read_usage() {
    let dir = tempfile::tempdir().unwrap();
    let h = dir.path();
    let page = h.join("page");
    fs::create_dir(&page).unwrap();
    fs::write(
        page.join("package.json"),
        r#"{"magpie":{"page":{"file":"index.html"},"permissions":["usage:summary"]}}"#,
    )
    .unwrap();
    fs::write(page.join("index.html"), r#"<script src="app.js"></script>"#).unwrap();
    let config = h.join(".config/magpie-rust");
    fs::create_dir_all(&config).unwrap();
    let ledger = config.join("usage.jsonl");
    fs::write(&ledger, b"PRIVATE-incomplete").unwrap();
    for (valid, status) in [(false, "unsupported_page"), (true, "offline_page")] {
        if valid {
            fs::write(page.join("app.js"), "throw new Error('not executed')").unwrap();
        }
        let out = Command::new(env!("CARGO_BIN_EXE_magpie-rust"))
            .env_clear()
            .env("HOME", h)
            .env("TMPDIR", h)
            .current_dir(h)
            .arg("--home")
            .arg(h)
            .args(["plugin", "check", "./page", "--json"])
            .output()
            .unwrap();
        assert_eq!(out.status.success(), valid);
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["items"][0]["status"], status);
        assert!(!report.to_string().contains("PRIVATE"));
        assert_eq!(fs::read(&ledger).unwrap(), b"PRIVATE-incomplete");
        assert!(!config.join("plugin-packages").exists());
    }
}
