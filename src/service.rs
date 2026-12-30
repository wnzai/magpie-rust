//! Install and remove a per-user service for the background gateway.
use clap::Subcommand;
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Command as Process,
};

#[derive(Subcommand, Debug)]
pub enum ServiceCmd {
    Install,
    Uninstall,
    Status,
}

fn home_dir() -> PathBuf {
    env::var_os("MAGPIE_RUST_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(PathBuf::from))
        .or_else(|| env::var_os("USERPROFILE").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}
fn label() -> String {
    let home = home_dir();
    let default = env::var_os("HOME")
        .map(PathBuf::from)
        .is_some_and(|p| p == home);
    if default {
        return "com.wnzai.magpie-rust".into();
    }
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(home.to_string_lossy().as_bytes());
    let suffix = digest[..6]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let mut s = String::from("com.wnzai.magpie-rust-");
    s.push_str(&suffix);
    s
}
fn executable() -> io::Result<PathBuf> {
    // Preserve a package-manager entry point such as /opt/homebrew/bin/magpie-rust.
    // current_exe() resolves the Cellar target and becomes invalid after cleanup.
    if let Some(arg0) = env::args_os().next() {
        let p = PathBuf::from(arg0);
        if p.is_absolute() && fs::symlink_metadata(&p).is_ok_and(|m| m.file_type().is_symlink()) {
            return Ok(p);
        }
    }
    env::current_exe()
}
fn paths() -> (PathBuf, PathBuf, PathBuf) {
    let h = home_dir();
    let root = if cfg!(target_os = "macos") {
        h.join("Library/LaunchAgents")
    } else {
        h.join(".config/systemd/user")
    };
    let name = if cfg!(target_os = "macos") {
        format!("{}.plist", label())
    } else {
        "magpie-rust.service".to_owned()
    };
    let logs = h.join(".local/share/magpie-rust/logs");
    (root.join(name), logs.join("service.log"), logs)
}
pub(crate) fn installed() -> bool {
    paths().0.exists()
}
fn rotate_log(path: &Path) -> io::Result<()> {
    const LIMIT: u64 = 10 * 1024 * 1024;
    if fs::metadata(path).is_ok_and(|m| m.len() > LIMIT) {
        let data = fs::read(path)?;
        let keep = &data[data.len().saturating_sub((LIMIT / 2) as usize)..];
        fs::write(path, keep)?;
    }
    Ok(())
}
fn configured_listen() -> Option<String> {
    if let Ok(value) = env::var("MAGPIE_RUST_LISTEN") {
        return Some(value);
    }
    let path = home_dir().join(".config/magpie-rust/magpie-rust.env");
    fs::read_to_string(path).ok().and_then(|text| {
        text.lines()
            .find_map(|line| line.strip_prefix("MAGPIE_RUST_LISTEN=").map(str::to_owned))
    })
}
fn plist(_path: &Path, log: &Path, exe: &Path) -> String {
    let home = home_dir();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key><string>{}</string><key>ProgramArguments</key><array><string>{}</string><string>serve</string><string>--home</string><string>{}</string></array>
<key>RunAtLoad</key><true/><key>KeepAlive</key><true/><key>ThrottleInterval</key><integer>10</integer><key>EnvironmentVariables</key><dict><key>MAGPIE_RUST_HOME</key><string>{}</string><key>PATH</key><string>/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin</string></dict><key>StandardOutPath</key><string>{}</string><key>StandardErrorPath</key><string>{}</string>
</dict></plist>
"#,
        label(),
        exe.display(),
        home.display(),
        home.display(),
        log.display(),
        log.display()
    )
}
fn unit(exe: &Path) -> String {
    format!(
        "[Unit]\nDescription=Magpie-Rust gateway\n\n[Service]\nType=simple\nExecStart={} serve --home {}\nRestart=always\nRestartSec=2\nEnvironment=HOME={}\nEnvironment=MAGPIE_RUST_HOME={}\nEnvironment=PATH=/home/%u/.bun/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin\n\n[Install]\nWantedBy=default.target\n",
        exe.display(),
        home_dir().display(),
        home_dir().display(),
        home_dir().display()
    )
}
fn upstream_available() -> Result<bool, String> {
    if env::var_os("MAGPIE_RUST_UPSTREAM").is_some_and(|v| !v.is_empty()) {
        return Ok(true);
    }
    if let Some((_, settings)) = crate::setup::load()? {
        if settings
            .iter()
            .any(|(key, value)| key == "MAGPIE_RUST_UPSTREAM" && !value.is_empty())
        {
            return Ok(true);
        }
    }
    Ok(crate::registry::load_default_upstream()
        .map_err(|e| e.to_string())?
        .is_some())
}
fn installed_executable(path: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(path).ok()?;
    let marker = "<key>ProgramArguments</key><array><string>";
    let start = text.find(marker)? + marker.len();
    let end = text[start..].find("</string>")? + start;
    Some(PathBuf::from(&text[start..end]))
}
fn run_os(args: &[&str]) {
    let _ = Process::new(args[0]).args(&args[1..]).status();
}
#[cfg(unix)]
fn uid() -> String {
    unsafe { libc::geteuid().to_string() }
}
#[cfg(not(unix))]
fn uid() -> String {
    "0".into()
}

pub fn run(cmd: ServiceCmd) -> Result<(), String> {
    let (file, log, logs) = paths();
    match cmd {
        ServiceCmd::Install => {
            if !upstream_available()? {
                return Err("no upstream configured. Run `magpie-rust setup` before installing the service.".into());
            }
            let exe = executable().map_err(|e| e.to_string())?;
            fs::create_dir_all(file.parent().unwrap()).map_err(|e| e.to_string())?;
            fs::create_dir_all(&logs).map_err(|e| e.to_string())?;
            rotate_log(&log).map_err(|e| e.to_string())?;
            let body = if cfg!(target_os = "macos") {
                plist(&file, &log, &exe)
            } else if cfg!(target_os = "linux") {
                unit(&exe)
            } else {
                return Err("service install is supported on macOS and Linux. Windows requires Task Scheduler; run `magpie-rust up` from a startup task.".into());
            };
            fs::write(&file, body).map_err(|e| e.to_string())?;
            if cfg!(target_os = "macos") {
                run_os(&[
                    "launchctl",
                    "bootstrap",
                    &format!("gui/{}", uid()),
                    file.to_str().unwrap(),
                ]);
            }
            if cfg!(target_os = "linux") {
                run_os(&["systemctl", "--user", "daemon-reload"]);
                run_os(&[
                    "systemctl",
                    "--user",
                    "enable",
                    "--now",
                    "magpie-rust.service",
                ]);
            }
            println!("Installed user service {}", file.display());
            println!(
                "The service uses the current executable path {}. Re-run service install after package upgrades if that path changes.",
                exe.display()
            );
        }
        ServiceCmd::Uninstall => {
            if cfg!(target_os = "macos") {
                run_os(&[
                    "launchctl",
                    "bootout",
                    &format!("gui/{}", uid()),
                    file.to_str().unwrap(),
                ]);
            }
            if cfg!(target_os = "linux") {
                run_os(&[
                    "systemctl",
                    "--user",
                    "disable",
                    "--now",
                    "magpie-rust.service",
                ]);
            }
            let _ = fs::remove_file(&file);
            println!("Uninstalled user service");
        }
        ServiceCmd::Status => {
            let _ = rotate_log(&log);
            let registered = file.exists();
            let configured_exe = installed_executable(&file);
            if let Some(exe) = &configured_exe {
                if !exe.exists() {
                    println!(
                        "warning: service binary {} is missing; run `magpie-rust service install` again",
                        exe.display()
                    );
                } else if executable().ok().is_some_and(|current| current != *exe) {
                    println!(
                        "warning: service uses {}; run `magpie-rust service install` to update it",
                        exe.display()
                    );
                }
            }
            let mut running = false;
            let mut port = None;
            let lease = home_dir().join(".config/magpie-rust/magpie-rust.pid");
            if let Ok(pid) = fs::read_to_string(&lease)
                .ok()
                .and_then(|s| s.trim().parse::<u32>().ok())
                .ok_or(())
            {
                running = Process::new("kill")
                    .args(["-0", &pid.to_string()])
                    .status()
                    .is_ok_and(|s| s.success());
            }
            let listen = lease.with_extension("listen");
            if let Ok(v) = fs::read_to_string(listen) {
                port = Some(v.trim().to_owned());
            }
            if port.is_none() {
                port = configured_listen().or_else(|| Some("127.0.0.1:8787".into()));
            }
            if cfg!(target_os = "macos") && registered {
                let domain = format!("gui/{}/{}", uid(), label());
                if let Ok(output) = Process::new("launchctl").args(["print", &domain]).output() {
                    let text = String::from_utf8_lossy(&output.stdout);
                    if let Some(pid) = text
                        .lines()
                        .find_map(|line| line.trim().strip_prefix("pid = "))
                    {
                        running = Process::new("kill")
                            .args(["-0", pid.trim()])
                            .status()
                            .is_ok_and(|s| s.success());
                    }
                }
            }
            if cfg!(target_os = "linux") && registered {
                if let Ok(output) = Process::new("systemctl")
                    .args([
                        "--user",
                        "show",
                        "magpie-rust.service",
                        "--property=ActiveState",
                    ])
                    .output()
                {
                    running =
                        String::from_utf8_lossy(&output.stdout).contains("ActiveState=active");
                }
            }
            println!(
                "registered: {}\nrunning: {}\nlistening: {}",
                registered,
                running,
                port.unwrap_or_else(|| "unknown".into())
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn generated_unit_has_restart() {
        let generated = unit(Path::new("/bin/magpie-rust"));
        assert!(generated.contains("Type=simple"));
        assert!(generated.contains("Restart=always"));
        assert!(generated.contains("Environment=HOME="));
        assert!(generated.contains("Environment=MAGPIE_RUST_HOME="));
    }

    #[test]
    fn plist_binary_is_parsed_for_status() {
        let dir = tempfile::tempdir().unwrap();
        let plist_path = dir.path().join("service.plist");
        fs::write(
            &plist_path,
            plist(&plist_path, &dir.path().join("log"), Path::new("/bin/x")),
        )
        .unwrap();
        assert_eq!(
            installed_executable(&plist_path),
            Some(PathBuf::from("/bin/x"))
        );
    }
}
