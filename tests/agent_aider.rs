//! MAGPIE_TEST_AIDER_TGZ optionally supplies the unmodified community tarball.
//! No network, Bun, installed Aider or daily configuration required.
use serde_json::Value;
use std::{fs, path::Path, process::Command};

const PIN: &str = "0aa0a4a494f34d02cf8039fa44555beb099ccf1cdaae4e3193510d5e6d21ca69";
const SRI: &str = "sha512-seMdxfxZPfmwy4qRs1RgvL6TY4tRg6Tte+El8PdkT7uMQqx5VAVJUouxA/VTK72LGMAKKsTfK7frLDOur+gwNw==";

fn cli(home: &Path, args: &[&str], ok: bool) -> String {
    let mut c = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
    c.env_clear()
        .current_dir(home)
        .env("HOME", home)
        .env("TMPDIR", home)
        .env("PATH", home);
    #[cfg(windows)]
    for key in ["SystemRoot", "TMP", "TEMP"] {
        if let Some(v) = std::env::var_os(key) {
            c.env(key, v);
        }
    }
    let out = c.arg("--home").arg(home).args(args).output().unwrap();
    assert_eq!(
        out.status.success(),
        ok,
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    for bytes in [&out.stdout, &out.stderr] {
        assert!(!String::from_utf8_lossy(bytes).contains("TEST_PRIVATE"));
    }
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn refuses_a_lookalike_and_does_not_claim_existing_config() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();
    let pkg = home.join(".config/magpie-rust/plugin-packages").join(PIN);
    fs::create_dir_all(&pkg).unwrap();
    fs::write(pkg.join("package.json"),r#"{"name":"@magpie-community/agent-aider","version":"0.1.1","magpie":{"agent":"./aider.agent.js"}}"#).unwrap();
    fs::write(
        pkg.join("aider.agent.js"),
        "throw Error('must not execute')",
    )
    .unwrap();
    let target = home.join(".aider.conf.yml");
    let before = "openai-api-key: TEST_PRIVATE\n";
    fs::write(&target, before).unwrap();
    for op in ["preview", "connect"] {
        cli(
            home,
            &["agent", "aider", op, "--model", "demo/alpha"],
            false,
        );
    }
    assert!(!home.join(".magpie-rust-aider.restore.json").exists());
    cli(home, &["agent", "aider", "disconnect"], true);
    assert_eq!(fs::read_to_string(target).unwrap(), before);
}

#[test]
fn original_aider_package_and_removal() {
    let Some(tar) = std::env::var_os("MAGPIE_TEST_AIDER_TGZ") else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let pkg = h.join(".config/magpie-rust/plugin-packages").join(PIN);
    fs::create_dir_all(pkg.parent().unwrap()).unwrap();
    let report = cli(
        h,
        &[
            "plugin",
            "host",
            "unpack",
            Path::new(&tar).to_str().unwrap(),
            "--integrity",
            SRI,
            "--dir",
            pkg.to_str().unwrap(),
            "--json",
        ],
        true,
    );
    assert_eq!(
        serde_json::from_str::<Value>(&report).unwrap()["source"]["sha256"],
        PIN
    );
    let target = h.join(".aider.conf.yml");
    for action in ["preview", "connect", "connect"] {
        cli(
            h,
            &[
                "agent",
                "aider",
                action,
                "--model",
                "demo/alpha",
                "--listen",
                "127.0.0.1:9887",
            ],
            true,
        );
        if action == "preview" {
            assert!(!target.exists());
        }
    }
    let text = fs::read_to_string(&target).unwrap();
    assert!(text.contains("openai/demo/alpha") && text.contains("127.0.0.1:9887/v1"));
    fs::remove_dir_all(pkg).unwrap();
    cli(h, &["agent", "aider", "disconnect"], true);
    assert!(!target.exists());
}
