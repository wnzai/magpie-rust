use super::{Approval, Result};
use serde_json::Value;
use std::{fs, path::PathBuf, process::Stdio, time::Duration};
use tokio::{
    io::AsyncWriteExt,
    process::{Child, Command},
};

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
    pub child: Child,
    temp: tempfile::TempDir,
}

pub(super) async fn start(approval: &Approval, request: Value) -> Result<Worker> {
    let bun = bun()?;
    let temp = tempfile::tempdir().map_err(|_| IO)?;
    let root = temp.path().canonicalize().map_err(|_| IO)?;
    let package = root.join("package");
    approval.check(Some(&package))?;
    let script = root.join("worker.mjs");
    let output = root.join("result.json");
    fs::write(&script, include_str!("worker.mjs")).map_err(|_| IO)?;
    fs::write(root.join("provider.mjs"), include_str!("provider.mjs")).map_err(|_| IO)?;
    let mut child = Command::new(bun)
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
        .arg(&output)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| NO_BUN)?;
    let mut stdin = child.stdin.take().ok_or(IO)?;
    stdin
        .write_all(request.to_string().as_bytes())
        .await
        .map_err(|_| IO)?;
    drop(stdin);
    Ok(Worker { child, temp })
}

async fn complete(approval: &Approval, request: Value) -> Result<Value> {
    // Plugin diagnostics never reach MCP stdio.
    let mut worker = start(approval, request).await?;
    let status = worker
        .child
        .wait()
        .await
        .map_err(|_| "cannot wait for Bun plugin")?;
    if !status.success() {
        return Err("Bun plugin failed, check entry, hooks, dependencies and arguments");
    }
    super::super::metadata(&worker.temp.path().join("result.json"))
        .ok()
        .flatten()
        .ok_or("Bun exited without a valid plugin result")
}

pub(super) async fn invoke(approval: &Approval, request: Value, timeout: u64) -> Result<Value> {
    match tokio::time::timeout(Duration::from_secs(timeout), complete(approval, request)).await {
        Ok(result) => result,
        Err(_) => Err("Bun plugin timed out"),
    }
}
