use super::{Approval, Result};
use serde_json::Value;
use std::{
    fs,
    path::PathBuf,
    process::{ExitStatus, Stdio},
    time::Duration,
};
use tokio::{
    io::AsyncWriteExt,
    process::{ChildStdin, ChildStdout, Command},
    sync::oneshot,
    task::JoinHandle,
    time::{Instant, timeout_at},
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
    cancel: Option<oneshot::Sender<()>>,
    done: JoinHandle<Result<(ExitStatus, tempfile::TempDir)>>,
}

impl Worker {
    pub async fn wait(&mut self) -> Result<(ExitStatus, tempfile::TempDir)> {
        let result = (&mut self.done).await;
        self.cancel = None;
        result.map_err(|_| "cannot wait for Bun plugin")?
    }

    pub async fn stop(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            let _ = cancel.send(());
            let _ = self.wait().await;
        }
    }
}

pub(super) fn spawn(approval: &Approval) -> Result<(Worker, ChildStdin)> {
    let (worker, stdin, _) = spawn_script(approval, include_str!("worker.mjs"), None, false)?;
    Ok((worker, stdin))
}

pub(super) fn spawn_script(
    approval: &Approval,
    program: &str,
    input: Option<&str>,
    stream: bool,
) -> Result<(Worker, ChildStdin, Option<ChildStdout>)> {
    let bun = bun()?;
    let temp = tempfile::tempdir().map_err(|_| IO)?;
    let root = temp.path().canonicalize().map_err(|_| IO)?;
    let package = root.join("package");
    approval.check(Some(&package))?;
    let script = root.join("worker.mjs");
    let output = root.join("result.json");
    fs::write(&script, program).map_err(|_| IO)?;
    let mut command = Command::new(bun);
    command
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
        .arg(package.join(&approval.entry));
    if let Some(input) = input {
        let path = root.join("request.json");
        fs::write(&path, input).map_err(|_| IO)?;
        command.arg(path);
    } else {
        fs::write(root.join("provider.mjs"), include_str!("provider.mjs")).map_err(|_| IO)?;
    }
    let mut child = command
        .arg(&output)
        .stdin(Stdio::piped())
        .stdout(if stream {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| NO_BUN)?;
    let stdin = child.stdin.take().ok_or(IO)?;
    let stdout = child.stdout.take();
    // Keep ownership of the process and snapshot even if the HTTP request
    // or its response body is dropped. Closing the sender also cancels.
    let (cancel, cancelled) = oneshot::channel();
    let done = tokio::spawn(async move {
        let status = tokio::select! {
            status = child.wait() => status,
            _ = cancelled => {
                let _ = child.start_kill();
                child.wait().await
            }
        }
        .map_err(|_| "cannot wait for Bun plugin")?;
        Ok((status, temp))
    });
    Ok((
        Worker {
            cancel: Some(cancel),
            done,
        },
        stdin,
        stdout,
    ))
}

pub(super) async fn invoke_script(
    approval: &Approval,
    program: &str,
    input: &str,
    timeout: u64,
) -> Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(timeout);
    let (mut worker, _, _) = spawn_script(approval, program, Some(input), false)?;
    finish(&mut worker, deadline).await
}

pub(super) async fn start(
    approval: &Approval,
    request: Value,
    deadline: Instant,
) -> Result<Worker> {
    let (mut worker, mut stdin) = spawn(approval)?;
    send(&mut worker, &mut stdin, request, deadline).await?;
    Ok(worker)
}

pub(super) async fn send(
    worker: &mut Worker,
    stdin: &mut ChildStdin,
    request: Value,
    deadline: Instant,
) -> Result<()> {
    match timeout_at(deadline, stdin.write_all(request.to_string().as_bytes())).await {
        Ok(Ok(())) => Ok(()),
        result => {
            worker.stop().await;
            Err(if result.is_err() {
                "Bun plugin timed out"
            } else {
                IO
            })
        }
    }
}

pub(super) async fn invoke(approval: &Approval, request: Value, timeout: u64) -> Result<Value> {
    let deadline = Instant::now() + Duration::from_secs(timeout);
    let mut worker = start(approval, request, deadline).await?;
    finish(&mut worker, deadline).await
}

pub(super) async fn finish(worker: &mut Worker, deadline: Instant) -> Result<Value> {
    let (status, temp) = match timeout_at(deadline, worker.wait()).await {
        Ok(result) => result?,
        Err(_) => {
            // Reap before the next request or a timeout reply.
            worker.stop().await;
            return Err("Bun plugin timed out");
        }
    };
    if !status.success() {
        return Err("Bun plugin failed, check entry, hooks, dependencies and arguments");
    }
    super::super::metadata(&temp.path().join("result.json"))
        .ok()
        .flatten()
        .ok_or("Bun exited without a valid plugin result")
}
