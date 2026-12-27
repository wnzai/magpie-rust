use super::{Approval, Result};
use serde_json::Value;
use std::{fs, path::PathBuf, process::Stdio, time::Duration};
use tokio::process::{Child, Command};

const IO: &str = "cannot prepare local plugin worker";
const NO_BUN: &str = "Bun unavailable, install Bun separately and put it on PATH";

pub(super) fn bun() -> Result<PathBuf> {
    let path = std::env::var_os("PATH").ok_or(NO_BUN)?;
    std::env::split_paths(&path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(if cfg!(windows) { "bun.exe" } else { "bun" }))
        .find(|file| file.is_file())
        .ok_or(NO_BUN)
}

pub(super) struct Worker {
    child: Child,
    _temp: tempfile::TempDir,
    output: PathBuf,
}

pub(super) fn start(approval: &Approval, request: Value) -> Result<Worker> {
    let bun = bun()?;
    let temp = tempfile::tempdir().map_err(|_| IO)?;
    let root = temp.path().canonicalize().map_err(|_| IO)?;
    let package = root.join("package");
    approval.check(Some(&package))?;
    let script = root.join("worker.mjs");
    let input = root.join("request.json");
    let output = root.join("result.json");
    fs::write(&script, include_str!("worker.mjs")).map_err(|_| IO)?;
    fs::write(&input, request.to_string()).map_err(|_| IO)?;

    // A plugin can write arbitrary logs to stdout/stderr. Neither stream is a protocol.
    let child = Command::new(bun)
        .env_clear()
        .env("HOME", &root)
        .env("USERPROFILE", &root)
        .env("TMPDIR", &root)
        .env("TEMP", &root)
        .env("TMP", &root)
        .env("XDG_CONFIG_HOME", &root)
        .current_dir(&root)
        .args(["run", "--no-install", "--no-env-file"])
        .arg(script)
        .arg(package.join(&approval.entry))
        .arg(input)
        .arg(&output)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| NO_BUN)?;
    Ok(Worker {
        child,
        _temp: temp,
        output,
    })
}

impl Worker {
    pub async fn stop(&mut self) {
        let _ = self.child.start_kill();
        let _ = self.child.wait().await;
    }

    pub async fn finish(&mut self, timeout: u64) -> Result<Value> {
        let status =
            match tokio::time::timeout(Duration::from_secs(timeout), self.child.wait()).await {
                Ok(status) => status.map_err(|_| "cannot wait for Bun plugin")?,
                Err(_) => {
                    self.stop().await;
                    return Err("Bun plugin timed out");
                }
            };
        if !status.success() {
            return Err("Bun plugin failed, check entry, hooks, dependencies and arguments");
        }
        super::super::metadata(&self.output)
            .ok()
            .flatten()
            .ok_or("Bun exited without a valid plugin result")
    }
}
