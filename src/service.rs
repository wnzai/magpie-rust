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
    let h = home.to_string_lossy();
    let mut s = String::from("com.wnzai.magpie-rust");
    for b in h.bytes() {
        if b.is_ascii_alphanumeric() {
            s.push('-');
            s.push(b as char);
        }
    }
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
        "[Unit]\nDescription=Magpie-Rust gateway\n\n[Service]\nType=simple\nExecStart={} serve --home {}\nRestart=always\nRestartSec=2\nEnvironment=PATH=/home/%u/.bun/bin:/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin\n\n[Install]\nWantedBy=default.target\n",
        exe.display(),
        home_dir().display()
    )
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
            let exe = executable().map_err(|e| e.to_string())?;
            fs::create_dir_all(file.parent().unwrap()).map_err(|e| e.to_string())?;
            fs::create_dir_all(&logs).map_err(|e| e.to_string())?;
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
            let registered = file.exists();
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
        assert!(unit(Path::new("/bin/magpie-rust")).contains("Restart=on-failure"));
    }
}
