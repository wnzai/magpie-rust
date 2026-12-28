//! MAGPIE_TEST_AIDER_TGZ, MAGPIE_TEST_FREEFALL_TGZ and MAGPIE_TEST_AGENT_DIST (a folder with
//! agent-rhino9-ai.tgz, agent-type4me.tgz and agent-opencodereview.tgz) optionally supply the
//! original archives.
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

#[test]
fn original_freefall_package_and_removal() {
    let Some(tar) = std::env::var_os("MAGPIE_TEST_FREEFALL_TGZ") else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let pin = "c47e9cc94d4111f985ad98445305578747fd7bac23f2118084593d1c2df6fd90";
    let sri = "sha512-L7u0vESDbTXIRlE6NQW3UwibItRzPw0XzyMHwlbwwlPiCAIKA4G4+QGaKbqzFMePrtVRYp4Ev2Z+PC5G4YVbZA==";
    let pkg = h.join(".config/magpie-rust/plugin-packages").join(pin);
    fs::create_dir_all(pkg.parent().unwrap()).unwrap();
    let report = cli(
        h,
        &[
            "plugin",
            "host",
            "unpack",
            Path::new(&tar).to_str().unwrap(),
            "--integrity",
            sri,
            "--dir",
            pkg.to_str().unwrap(),
            "--json",
        ],
        true,
    );
    assert_eq!(
        serde_json::from_str::<Value>(&report).unwrap()["source"]["sha256"],
        pin
    );
    let config = h.join(".config/freefall/config.toml");
    let request = |action: &str, ok: bool| {
        cli(
            h,
            &[
                "agent",
                "freefall",
                action,
                "--model",
                "demo/alpha",
                "--listen",
                "127.0.0.1:9887",
            ],
            ok,
        )
    };
    request("preview", true);
    assert!(!config.exists());
    request("connect", true);
    let wired = fs::read_to_string(&config).unwrap();
    assert!(
        wired.contains("openai-compatible:demo/alpha")
            && wired.contains("127.0.0.1:9887/agent/freefall/v1")
    );
    fs::write(pkg.join("freefall.agent.js"), "changed").unwrap();
    request("connect", false);
    assert_eq!(fs::read_to_string(&config).unwrap(), wired);
    fs::remove_dir_all(pkg).unwrap();
    cli(h, &["agent", "freefall", "disconnect"], true);
    assert!(!config.exists());
}

#[test]
fn original_json_agent_packages_and_removal() {
    let Some(dist) = std::env::var_os("MAGPIE_TEST_AGENT_DIST") else {
        return;
    };
    let dist = Path::new(&dist);
    for (id, sri, pin, config, expect) in [
        (
            "rhino9-ai",
            "sha512-uxG+damJSWVA/xekwM1uicSkGYncjokY6DrLuYc8RwAX+KbRVOZ/HSTU6AEQ5x2GSk46W8cglD89YsvSqbQiyw==",
            "98180f8c358805399ebfbda53a0e2fef7677a892ef3f74d07187cbf82df14084",
            ".config/rhino9-magpie/settings.json",
            "\"baseUrl\": \"http://127.0.0.1:9887\"",
        ),
        (
            "type4me",
            "sha512-hlMFSSoVx2fw0ORjsk0rJPd2IUOHsz4+A0oJLMSAqsqhnpqfqY2aIwD0Lb7vWuaK1tEcZxgbuYG3dNjXTbNQ0g==",
            "19a019e46e85c22a3b42351d813795743c4a62e1c007485690da01219205cc8e",
            "Library/Application Support/Type4Me/magpie-agent.json",
            "\"baseURL\": \"http://127.0.0.1:9887/v1\"",
        ),
        (
            "opencodereview",
            "sha512-EZqS7KthCZf5WEc1BDpcHzxqvyPe8E8Ya4laqhRdoZAWU5vNMxA+iuwDBIjDsyIsPbNa/8gLKWkDVn3jdgroRw==",
            "e90f03e03e6cdf95307a007a33941dc5f9dba266f35a153360affa186f58f478",
            ".opencodereview/config.json",
            "\"protocol\": \"anthropic\"",
        ),
    ] {
        let tmp = tempfile::tempdir().unwrap();
        let h = tmp.path();
        let pkg = h.join(".config/magpie-rust/plugin-packages").join(pin);
        fs::create_dir_all(pkg.parent().unwrap()).unwrap();
        let tar = dist.join(format!("agent-{id}.tgz"));
        let report = cli(
            h,
            &[
                "plugin",
                "host",
                "unpack",
                tar.to_str().unwrap(),
                "--integrity",
                sri,
                "--dir",
                pkg.to_str().unwrap(),
                "--json",
            ],
            true,
        );
        assert_eq!(
            serde_json::from_str::<Value>(&report).unwrap()["source"]["sha256"],
            pin
        );
        let target = h.join(config);
        let request = |action: &str, ok: bool| {
            cli(
                h,
                &[
                    "agent",
                    id,
                    action,
                    "--model",
                    "demo/alpha",
                    "--listen",
                    "127.0.0.1:9887",
                ],
                ok,
            )
        };
        request("preview", true);
        assert!(!target.exists());
        request("connect", true);
        let wired = fs::read_to_string(&target).unwrap();
        assert!(
            wired.contains(expect) && wired.contains("demo/alpha"),
            "{id}"
        );
        let entry = pkg.join(format!("{id}.agent.js"));
        fs::write(&entry, "changed").unwrap();
        request("connect", false);
        assert_eq!(fs::read_to_string(&target).unwrap(), wired);
        fs::remove_dir_all(pkg).unwrap();
        cli(h, &["agent", id, "disconnect"], true);
        assert!(!target.exists(), "{id}");
    }
}

#[test]
fn original_bub_package_bub_home_and_removal() {
    let Some(dist) = std::env::var_os("MAGPIE_TEST_AGENT_DIST") else {
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let h = tmp.path();
    let pin = "1be7f55fd729ecae92d8958fc9eefa3f5e8f87962ead499909e6a71868e7e476";
    let sri = "sha512-BqDzkX0R7sVWyvpdiZcOtARjh8Aq6hyJMXRntajQQ+Fs3mZ0cjnkHA0zPwZGikdphz3rAZ0dIl4CTmILce3y4w==";
    let pkg = h.join(".config/magpie-rust/plugin-packages").join(pin);
    fs::create_dir_all(pkg.parent().unwrap()).unwrap();
    let tar = Path::new(&dist).join("agent-bub.tgz");
    let report = cli(
        h,
        &[
            "plugin",
            "host",
            "unpack",
            tar.to_str().unwrap(),
            "--integrity",
            sri,
            "--dir",
            pkg.to_str().unwrap(),
            "--json",
        ],
        true,
    );
    assert_eq!(
        serde_json::from_str::<Value>(&report).unwrap()["source"]["sha256"],
        pin
    );
    let config = h.join(".bub/config.yml");
    let args = [
        "agent",
        "bub",
        "connect",
        "--model",
        "demo/alpha",
        "--listen",
        "127.0.0.1:9887",
    ];
    // An explicitly empty BUB_HOME resolves to the working directory in Bub.
    let mismatched = |op: &str| {
        for dir in [h.join("elsewhere"), std::path::PathBuf::new()] {
            let mut command = Command::new(env!("CARGO_BIN_EXE_magpie-rust"));
            command
                .env_clear()
                .env("HOME", h)
                .env("PATH", h)
                .env("BUB_HOME", dir)
                .arg("--home")
                .arg(h);
            if op == "connect" {
                command.args(args);
            } else {
                command.args(["agent", "bub", op]);
            }
            let out = command.output().unwrap();
            assert!(!out.status.success());
            assert!(String::from_utf8_lossy(&out.stderr).contains("BUB_HOME"));
        }
    };
    mismatched("connect");
    assert!(!config.exists() && !h.join("elsewhere").exists());
    let mut preview = args;
    preview[2] = "preview";
    cli(h, &preview, true);
    assert!(!config.exists());
    cli(h, &args, true);
    let wired = fs::read_to_string(&config).unwrap();
    assert!(wired.contains("magpie:demo/alpha") && wired.contains("127.0.0.1:9887/agent/bub/v1"));
    mismatched("status");
    mismatched("disconnect");
    assert_eq!(fs::read_to_string(&config).unwrap(), wired);
    fs::write(pkg.join("bub.agent.js"), "changed").unwrap();
    cli(h, &args, false);
    assert_eq!(fs::read_to_string(&config).unwrap(), wired);
    fs::remove_dir_all(pkg).unwrap();
    cli(h, &["agent", "bub", "disconnect"], true);
    assert!(!config.exists());
}
