//! Regression tests for atomic client bind / profile switch / disconnect
//! behavior when `magpie.json`, its config directory, or client directories are
//! read-only. Ensures failed commands never leave split-brain edits or stray
//! `.magpie-rust.bak` / `.magpie-rust.json` sidecar files behind.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

fn magpie_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_magpie-rust"))
}

fn run_cli(home: &Path, args: &[&str]) -> Output {
    let mut cmd = Command::new(magpie_bin());
    for (k, _) in std::env::vars() {
        if k.starts_with("MAGPIE_RUST_") {
            cmd.env_remove(k);
        }
    }
    cmd.args(args)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_STATE_HOME", home.join(".local").join("state"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env("XDG_DATA_HOME", home.join(".local").join("share"))
        .env("MAGPIE_RUST_NO_UPDATE_CHECK", "1")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CODEX_HOME")
        .env_remove("OPENCODE_CONFIG")
        .env_remove("GEMINI_CONFIG_DIR")
        .output()
        .expect("spawn magpie-rust")
}

fn run_ok(home: &Path, args: &[&str]) -> String {
    let out = run_cli(home, args);
    assert!(
        out.status.success(),
        "command `{}` failed ({}):\nstdout: {}\nstderr: {}",
        args.join(" "),
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn assert_no_sidecars_or_tmp(dir: &Path) {
    if !dir.exists() {
        return;
    }
    for entry in fs::read_dir(dir).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(
            !name.contains(".magpie-rust.") && !name.starts_with(".tmp"),
            "unexpected leftover file `{name}` in {}",
            dir.display()
        );
    }
}

struct SeededClients {
    claude: PathBuf,
    claude_orig: Vec<u8>,
    codex: PathBuf,
    codex_orig: Vec<u8>,
    opencode: PathBuf,
    opencode_orig: Vec<u8>,
    gemini: PathBuf,
    gemini_orig: Vec<u8>,
    gemini_env: PathBuf,
    gemini_env_orig: Vec<u8>,
}

impl SeededClients {
    fn create(home: &Path) -> Self {
        let claude = home.join(".claude").join("settings.json");
        let codex = home.join(".codex").join("config.toml");
        let opencode = home.join(".config").join("opencode").join("opencode.json");
        let gemini = home.join(".gemini").join("settings.json");
        let gemini_env = home.join(".gemini").join(".env");
        for p in [&claude, &codex, &opencode, &gemini, &gemini_env] {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
        }
        let claude_orig = b"{\"theme\":\"orig\"}\n".to_vec();
        let codex_orig = b"# user codex\nmodel = \"gpt-5\"\n".to_vec();
        let opencode_orig = b"{\"theme\":\"system\"}\n".to_vec();
        let gemini_orig = b"{\"selectedAuthType\":\"oauth-personal\"}\n".to_vec();
        let gemini_env_orig = b"FOO=bar\n".to_vec();
        fs::write(&claude, &claude_orig).unwrap();
        fs::write(&codex, &codex_orig).unwrap();
        fs::write(&opencode, &opencode_orig).unwrap();
        fs::write(&gemini, &gemini_orig).unwrap();
        fs::write(&gemini_env, &gemini_env_orig).unwrap();
        Self {
            claude,
            claude_orig,
            codex,
            codex_orig,
            opencode,
            opencode_orig,
            gemini,
            gemini_orig,
            gemini_env,
            gemini_env_orig,
        }
    }

    fn assert_all_unchanged_and_clean(&self) {
        assert_eq!(fs::read(&self.claude).unwrap(), self.claude_orig);
        assert_eq!(fs::read(&self.codex).unwrap(), self.codex_orig);
        assert_eq!(fs::read(&self.opencode).unwrap(), self.opencode_orig);
        assert_eq!(fs::read(&self.gemini).unwrap(), self.gemini_orig);
        assert_eq!(fs::read(&self.gemini_env).unwrap(), self.gemini_env_orig);
        for p in [
            &self.claude,
            &self.codex,
            &self.opencode,
            &self.gemini,
            &self.gemini_env,
        ] {
            assert_no_sidecars_or_tmp(p.parent().unwrap());
        }
    }
}

#[cfg(unix)]
struct RestoreMode {
    path: PathBuf,
    mode: u32,
}

#[cfg(unix)]
impl Drop for RestoreMode {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&self.path, fs::Permissions::from_mode(self.mode));
    }
}

/// Cross-platform regression: when `magpie.json` itself is read-only, binding
/// any client must fail with exit code 1 BEFORE touching any client config file
/// or creating `.magpie-rust.*` sidecars.
#[test]
fn bind_all_clients_readonly_magpie_json_leaves_clients_untouched() {
    let tmp = tempfile::Builder::new()
        .prefix("magpie-bind-atomicity-")
        .tempdir()
        .unwrap();
    let home = tmp.path();
    run_ok(
        home,
        &[
            "provider",
            "add",
            "p1",
            "--protocol",
            "anthropic",
            "--base-url",
            "http://127.0.0.1:9",
            "--api-key-env",
            "K1",
            "--models",
            "m1",
        ],
    );
    let seeded = SeededClients::create(home);
    let magpie_json = home.join(".config").join("magpie-rust").join("magpie.json");
    let magpie_orig = fs::read(&magpie_json).unwrap();

    // Mark magpie.json read-only (works on both Unix and Windows).
    let mut ro = fs::metadata(&magpie_json).unwrap().permissions();
    ro.set_readonly(true);
    fs::set_permissions(&magpie_json, ro).unwrap();

    for client in ["claude", "codex", "opencode", "gemini"] {
        for target in ["p1/m1", "passthrough"] {
            let out = run_cli(home, &[client, target]);
            assert_eq!(
                out.status.code(),
                Some(1),
                "{client} {target} should exit 1 when magpie.json is read-only"
            );
            let stderr = String::from_utf8_lossy(&out.stderr);
            let prefix = format!("cannot write {}: ", magpie_json.display());
            let suffix = stderr
                .split_once(&prefix)
                .map(|(_, rest)| rest.trim())
                .unwrap_or_else(|| {
                    panic!("{client} {target}: expected `{prefix}` in stderr, got: {stderr}")
                });
            assert!(
                !suffix.contains(".tmp") && !suffix.contains("at path"),
                "{client} {target}: error suffix must not leak tempfile path: {stderr}"
            );
            seeded.assert_all_unchanged_and_clean();
            assert_eq!(fs::read(&magpie_json).unwrap(), magpie_orig);
        }
    }

    // Restore write permission so TempDir cleanup succeeds on Windows.
    #[allow(clippy::permissions_set_readonly_false)]
    {
        let mut rw = fs::metadata(&magpie_json).unwrap().permissions();
        rw.set_readonly(false);
        fs::set_permissions(&magpie_json, rw).unwrap();
    }
}

/// Exact BUG-1 regression (Unix): when `~/.config/magpie-rust` is mode `0555`
/// while its `locks/` subdirectory already exists and is writable (`0755`),
/// binding any client (`claude`, `codex`, `opencode`, `gemini`, including
/// `passthrough`) must exit 1 without mutating client files or leaving
/// `.magpie-rust.bak`/`.magpie-rust.json` files behind.
#[cfg(unix)]
#[test]
fn bind_all_clients_readonly_config_dir_with_writable_locks_leaves_clients_untouched() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::Builder::new()
        .prefix("magpie-bind-atomicity-")
        .tempdir()
        .unwrap();
    let home = tmp.path();
    run_ok(
        home,
        &[
            "provider",
            "add",
            "p1",
            "--protocol",
            "anthropic",
            "--base-url",
            "http://127.0.0.1:9",
            "--api-key-env",
            "K1",
            "--models",
            "m1",
        ],
    );
    let seeded = SeededClients::create(home);
    let cfg_dir = home.join(".config").join("magpie-rust");
    let locks_dir = cfg_dir.join("locks");
    fs::create_dir_all(&locks_dir).unwrap();
    let magpie_json = cfg_dir.join("magpie.json");
    let magpie_orig = fs::read(&magpie_json).unwrap();

    fs::set_permissions(&cfg_dir, fs::Permissions::from_mode(0o555)).unwrap();
    let _restore_cfg = RestoreMode {
        path: cfg_dir.clone(),
        mode: 0o755,
    };

    for client in ["claude", "codex", "opencode", "gemini"] {
        for target in ["p1/m1", "passthrough"] {
            let out = run_cli(home, &[client, target]);
            assert_eq!(
                out.status.code(),
                Some(1),
                "{client} {target} should exit 1 under 0555 config dir"
            );
            let stderr = String::from_utf8_lossy(&out.stderr);
            let prefix = format!("cannot write {}: ", magpie_json.display());
            let suffix = stderr
                .split_once(&prefix)
                .map(|(_, rest)| rest.trim())
                .unwrap_or_else(|| {
                    panic!("{client} {target}: expected `{prefix}` in stderr, got: {stderr}")
                });
            assert!(
                suffix.contains("Permission denied") || suffix.contains("os error 13"),
                "{client} {target}: expected permission error, got: {stderr}"
            );
            assert!(
                !suffix.contains(".tmp") && !suffix.contains("at path"),
                "{client} {target}: error suffix must not leak tempfile path: {stderr}"
            );
            seeded.assert_all_unchanged_and_clean();
            assert_eq!(fs::read(&magpie_json).unwrap(), magpie_orig);
        }
    }
}

/// Profile switching (`use <profile>`) must also fail atomically without
/// partial client edits when either `~/.config/magpie-rust` is read-only (0555
/// with writable `locks/`) or one of the target client directories is read-only.
#[cfg(unix)]
#[test]
fn profile_use_readonly_config_dir_and_partial_client_failure_are_atomic() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = tempfile::Builder::new()
        .prefix("magpie-bind-atomicity-")
        .tempdir()
        .unwrap();
    let home = tmp.path();
    run_ok(
        home,
        &[
            "provider",
            "add",
            "p1",
            "--protocol",
            "anthropic",
            "--base-url",
            "http://127.0.0.1:9",
            "--api-key-env",
            "K1",
            "--models",
            "m1,m2",
        ],
    );
    let seeded = SeededClients::create(home);
    run_ok(home, &["claude", "p1/m1"]);
    run_ok(home, &["codex", "p1/m1"]);
    run_ok(home, &["save", "prof-m1"]);
    run_ok(home, &["claude", "p1/m2"]);
    run_ok(home, &["codex", "p1/m2"]);
    run_ok(home, &["save", "prof-m2"]);

    let cfg_dir = home.join(".config").join("magpie-rust");
    let magpie_json = cfg_dir.join("magpie.json");
    let claude_before = fs::read(&seeded.claude).unwrap();
    let codex_before = fs::read(&seeded.codex).unwrap();
    let magpie_before = fs::read(&magpie_json).unwrap();

    // 1. Read-only ~/.config/magpie-rust (0555) with writable locks/: `use prof-m1` fails cleanly.
    {
        fs::set_permissions(&cfg_dir, fs::Permissions::from_mode(0o555)).unwrap();
        let _restore_cfg = RestoreMode {
            path: cfg_dir.clone(),
            mode: 0o755,
        };
        let out = run_cli(home, &["use", "prof-m1"]);
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(fs::read(&seeded.claude).unwrap(), claude_before);
        assert_eq!(fs::read(&seeded.codex).unwrap(), codex_before);
        assert_eq!(fs::read(&magpie_json).unwrap(), magpie_before);
    }

    // 2. Writable ~/.config/magpie-rust, read-only ~/.codex (0555): `use prof-m1` must not
    //    leave `~/.claude/settings.json` half-switched while `codex` fails.
    {
        let codex_dir = seeded.codex.parent().unwrap().to_path_buf();
        fs::set_permissions(&codex_dir, fs::Permissions::from_mode(0o555)).unwrap();
        let _restore_codex = RestoreMode {
            path: codex_dir,
            mode: 0o755,
        };
        let out = run_cli(home, &["use", "prof-m1"]);
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(fs::read(&seeded.claude).unwrap(), claude_before);
        assert_eq!(fs::read(&seeded.codex).unwrap(), codex_before);
        assert_eq!(fs::read(&magpie_json).unwrap(), magpie_before);
    }
}

/// Disconnect atomicity:
/// 1. If a symlinked client target is writable but its sidecar directory (`.claude`)
///    is read-only (0555), `disconnect claude` must fail BEFORE overwriting the
///    symlink target so the client is not left half-disconnected with stale sidecars.
/// 2. If `disconnect all` hits a read-only client directory on a later client
///    (`codex`), earlier clients (`claude`) must not be left disconnected.
#[cfg(unix)]
#[test]
fn disconnect_readonly_sidecar_dir_and_multi_client_failure_are_atomic() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let tmp = tempfile::Builder::new()
        .prefix("magpie-bind-atomicity-")
        .tempdir()
        .unwrap();
    let home = tmp.path();
    run_ok(
        home,
        &[
            "provider",
            "add",
            "p1",
            "--protocol",
            "anthropic",
            "--base-url",
            "http://127.0.0.1:9",
            "--api-key-env",
            "K1",
            "--models",
            "m1",
        ],
    );

    let dotfiles = home.join("dotfiles");
    let claude_dir = home.join(".claude");
    let codex_dir = home.join(".codex");
    fs::create_dir_all(&dotfiles).unwrap();
    fs::create_dir_all(&claude_dir).unwrap();
    fs::create_dir_all(&codex_dir).unwrap();

    let claude_real = dotfiles.join("settings.json");
    let claude_link = claude_dir.join("settings.json");
    let claude_orig = b"{\"theme\":\"symlink-orig\"}\n";
    fs::write(&claude_real, claude_orig).unwrap();
    symlink(&claude_real, &claude_link).unwrap();

    let codex_path = codex_dir.join("config.toml");
    let codex_orig = b"model = \"gpt-5\"\n";
    fs::write(&codex_path, codex_orig).unwrap();

    run_ok(home, &["claude", "p1/m1"]);
    run_ok(home, &["codex", "p1/m1"]);

    let claude_wired = fs::read(&claude_real).unwrap();
    let codex_wired = fs::read(&codex_path).unwrap();
    assert_ne!(claude_wired.as_slice(), claude_orig);
    assert_ne!(codex_wired.as_slice(), codex_orig);

    // 1. Read-only .claude dir while symlink target in dotfiles/ is writable:
    //    `disconnect claude` must fail without overwriting dotfiles/settings.json.
    {
        fs::set_permissions(&claude_dir, fs::Permissions::from_mode(0o555)).unwrap();
        let _restore_claude = RestoreMode {
            path: claude_dir.clone(),
            mode: 0o755,
        };
        let out = run_cli(home, &["disconnect", "claude"]);
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(fs::read(&claude_real).unwrap(), claude_wired);
        assert!(claude_dir.join("settings.json.magpie-rust.bak").exists());
        assert!(claude_dir.join("settings.json.magpie-rust.json").exists());
    }

    // 2. Read-only .codex dir while .claude is writable:
    //    `disconnect all` must fail without disconnecting `claude`.
    {
        fs::set_permissions(&codex_dir, fs::Permissions::from_mode(0o555)).unwrap();
        let _restore_codex = RestoreMode {
            path: codex_dir.clone(),
            mode: 0o755,
        };
        let out = run_cli(home, &["disconnect", "all"]);
        assert_eq!(out.status.code(), Some(1));
        assert_eq!(fs::read(&claude_real).unwrap(), claude_wired);
        assert!(claude_dir.join("settings.json.magpie-rust.bak").exists());
        assert!(claude_dir.join("settings.json.magpie-rust.json").exists());
        assert_eq!(fs::read(&codex_path).unwrap(), codex_wired);
    }

    // 3. Once writable again, `disconnect all` restores both byte-for-byte cleanly.
    run_ok(home, &["disconnect", "all"]);
    assert!(claude_link.is_symlink());
    assert_eq!(fs::read(&claude_real).unwrap(), claude_orig);
    assert_eq!(fs::read(&codex_path).unwrap(), codex_orig);
    assert_no_sidecars_or_tmp(&claude_dir);
    assert_no_sidecars_or_tmp(&codex_dir);
}
