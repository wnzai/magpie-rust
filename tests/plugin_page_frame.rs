use serde_json::{Value, json};
use std::{fs, process::Command};

#[test]
fn only_reviewed_pages_export_and_grants_are_explicit() {
    let home = tempfile::tempdir().unwrap();
    let store = home.path().join(".config/magpie-rust/plugin-packages");
    let pkg = store.join("stage");
    fs::create_dir_all(&pkg).unwrap();
    let output = home.path().join("snapshot.html");
    let cli = |args: &[&str], ok: bool| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
        cmd.env_clear()
            .env("HOME", home.path())
            .env("XDG_CONFIG_HOME", home.path().join(".config"))
            .env("TMPDIR", home.path())
            .env("PATH", home.path());
        #[cfg(windows)]
        for name in ["SystemRoot", "TEMP", "TMP"] {
            if let Some(val) = std::env::var_os(name) {
                cmd.env(name, val);
            }
        }
        let r = cmd
            .arg("--home")
            .arg(home.path())
            .args(["plugin", "host", "--json"])
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            r.status.success(),
            ok,
            "{}",
            String::from_utf8_lossy(&r.stderr)
        );
        if ok {
            serde_json::from_slice::<Value>(&r.stdout).unwrap()
        } else {
            Value::Null
        }
    };
    fs::write(
        pkg.join("package.json"),
        json!({"name":"unit-page","version":"1.0.0","magpie":{"page":{"file":"page.html"}}})
            .to_string(),
    )
    .unwrap();
    fs::write(
        pkg.join("page.html"),
        "<script src='_magpie/bridge.js'></script><script src='app.js'></script>",
    )
    .unwrap();
    fs::write(pkg.join("app.js"), "document.title='local';").unwrap();
    let inspect = cli(&["inspect", pkg.to_str().unwrap()], true);
    let sha = inspect["sha256"].as_str().unwrap();
    let installed = store.join(sha);
    fs::rename(&pkg, &installed).unwrap();
    let path = output.to_str().unwrap();
    let args = ["page", "--sha256", sha, "--output", path];
    cli(&[&args[..], &["--allow-usage-summary"]].concat(), false);
    assert!(!output.exists());
    let result = cli(&args, true);
    assert_eq!(result["usage_summary"], false);
    let body = fs::read_to_string(&output).unwrap();
    assert!(body.contains("sandbox=\"allow-scripts\""));
    assert!(!body.contains("allow-same-origin"));
    cli(&args, false);
    assert_eq!(body, fs::read_to_string(&output).unwrap());
    fs::remove_file(output.as_path()).unwrap();
    fs::write(installed.join("app.js"), "changed").unwrap();
    cli(&args, false);
    assert!(!output.exists());

    fs::write(installed.join("package.json"),json!({"name":"unit-page","version":"1.0.0","magpie":{"page":{"file":"page.html"},"permissions":["usage:day"]}}).to_string()).unwrap();
    let inspect = cli(&["inspect", installed.to_str().unwrap()], true);
    let daily = inspect["sha256"].as_str().unwrap();
    fs::rename(&installed, store.join(daily)).unwrap();
    let args = ["page", "--sha256", daily, "--output", path];
    cli(&args, false);
    cli(&[&args[..], &["--allow-usage-summary"]].concat(), false);
    cli(
        &[&args[..], &["--allow-usage-day", "--allow-usage-summary"]].concat(),
        false,
    );
    assert!(!output.exists());
    let report = cli(
        &[
            &args[..],
            &["--allow-usage-day", "--day-offset-minutes", "480"],
        ]
        .concat(),
        true,
    );
    assert_eq!(report["usage_day"], true);
    assert_eq!(report["usage_summary"], false);
    assert!(fs::read_to_string(&output).unwrap().contains("UTC+08:00"));
}
