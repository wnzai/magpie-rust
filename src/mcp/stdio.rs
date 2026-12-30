use super::{MAX_FRAME, Result, error, response};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    process::Stdio,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout, Command},
    sync::{Notify, mpsc, oneshot},
};

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value>>>>>;

pub(super) struct Wire {
    output: mpsc::Sender<Value>,
    pending: Pending,
    completion: Arc<Completion>,
    // Closing this channel interrupts a writer blocked on a full subprocess pipe.
    stop: Mutex<Option<oneshot::Sender<()>>>,
}

pub(super) struct Completion {
    done: AtomicBool,
    notify: Notify,
}

// Stdio children do not inherit HOME or XDG_CONFIG_HOME. Resolve the registry
// for our own plugin host without exposing those directories to every backend.
pub(super) fn local_host(argv: &[String]) -> bool {
    let [exe, plugin, host, mcp, ..] = argv else {
        return false;
    };
    if plugin != "plugin" || host != "host" || mcp != "mcp" {
        return false;
    }
    let program = std::path::Path::new(exe);
    program.is_absolute()
        && std::env::current_exe()
            .and_then(|p| p.canonicalize())
            .is_ok_and(|this| program.canonicalize().is_ok_and(|child| child == this))
}

impl Wire {
    pub fn spawn(argv: &[String], lifetime: mpsc::Sender<()>, _hub: bool) -> Result<Self> {
        let mut command = Command::new(&argv[0]);
        #[cfg(unix)]
        if _hub {
            command.process_group(0);
        }
        command
            .args(&argv[1..])
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        for name in [
            "PATH",
            "SystemRoot",
            "WINDIR",
            "PATHEXT",
            "TMP",
            "TEMP",
            "TMPDIR",
            "LANG",
            "LC_ALL",
            "MAGPIE_RUST_HOME",
            "MAGPIE_RUST_CONFIG",
        ] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        if local_host(argv)
            && let Some(path) = crate::paths::config_path()
        {
            command.env("MAGPIE_RUST_CONFIG", path);
            // Only our own verified host needs the managed runtime location.
            if let Some(home) = std::env::var_os("MAGPIE_RUST_BUN_HOME")
                .map(std::path::PathBuf::from)
                .or_else(std::env::home_dir)
            {
                command.env("MAGPIE_RUST_BUN_HOME", home);
            }
        }
        let mut child = command.spawn().map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => "MCP executable not found",
            std::io::ErrorKind::PermissionDenied => "MCP executable refused",
            _ => "cannot start MCP subprocess",
        })?;
        let stdin = child.stdin.take().ok_or("missing MCP stdin")?;
        let stdout = child.stdout.take().ok_or("missing MCP stdout")?;
        let (output, rx) = mpsc::channel(64);
        let (stop, stopped) = oneshot::channel();
        let completion = Arc::new(Completion {
            done: AtomicBool::new(false),
            notify: Notify::new(),
        });
        let finished = completion.clone();
        let pending = Pending::default();
        let replies = pending.clone();
        let replies_to_server = output.downgrade();
        tokio::spawn(async move {
            let reason = tokio::select! {
                _=stopped=>"MCP subprocess disconnected",
                _=write(stdin,rx)=>"MCP subprocess disconnected",
                result=read(stdout,&replies,&replies_to_server)=>result.err().unwrap_or("MCP subprocess disconnected"),
                _=child.wait()=>"MCP subprocess disconnected",
            };
            for (_, reply) in replies.lock().unwrap().drain() {
                let _ = reply.send(Err(reason));
            }
            #[cfg(unix)]
            if _hub && let Some(pid) = child.id() {
                // SAFETY: this unreaped child was spawned as the leader of its own group.
                unsafe { libc::kill(-(pid as libc::pid_t), libc::SIGTERM) };
            }
            if tokio::time::timeout(Duration::from_millis(500), child.wait())
                .await
                .is_err()
            {
                #[cfg(unix)]
                if _hub && let Some(pid) = child.id() {
                    // SAFETY: the child is still unreaped and owns this process group.
                    unsafe { libc::kill(-(pid as libc::pid_t), libc::SIGKILL) };
                }
                let _ = child.kill().await;
            }
            drop(lifetime);
            finished.done.store(true, Ordering::Release);
            finished.notify.notify_waiters();
        });
        Ok(Self {
            output,
            pending,
            completion,
            stop: Mutex::new(Some(stop)),
        })
    }

    pub fn completion(&self) -> Arc<Completion> {
        self.completion.clone()
    }

    pub async fn stop_and_wait(&self) -> bool {
        if self.completion.done.load(Ordering::Acquire) {
            return true;
        }
        if let Some(stop) = self.stop.lock().unwrap().take() {
            let _ = stop.send(());
        }
        wait_for_completion(self.completion.clone()).await
    }

    pub fn closed(&self) -> bool {
        self.completion.done.load(Ordering::Acquire)
    }

    pub fn send(&self, msg: Value) -> Result<()> {
        self.output
            .try_send(msg)
            .map_err(|_| "MCP subprocess disconnected")
    }

    pub async fn exchange(&self, id: u64, msg: Value) -> Result<Value> {
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        self.send(msg)?;
        rx.await.map_err(|_| "MCP subprocess disconnected")?
    }

    pub fn cancel(&self, id: u64, msg: Value) {
        if self.pending.lock().unwrap().remove(&id).is_some() {
            let _ = self.send(msg);
        }
    }
}

impl Drop for Wire {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.lock().unwrap().take() {
            let _ = stop.send(());
        }
    }
}

pub(super) async fn wait_for_completion(completion: Arc<Completion>) -> bool {
    if completion.done.load(Ordering::Acquire) {
        return true;
    }
    let notified = completion.notify.notified();
    if completion.done.load(Ordering::Acquire) {
        return true;
    }
    tokio::time::timeout(Duration::from_secs(2), notified)
        .await
        .is_ok()
}

async fn write(mut stdin: ChildStdin, mut rx: mpsc::Receiver<Value>) -> Result<()> {
    while let Some(msg) = rx.recv().await {
        let mut bytes = serde_json::to_vec(&msg).map_err(|_| "cannot encode MCP request")?;
        bytes.push(b'\n');
        stdin
            .write_all(&bytes)
            .await
            .map_err(|_| "cannot write MCP request")?;
    }
    Ok(())
}

async fn read(
    stdout: ChildStdout,
    pending: &Pending,
    output: &mpsc::WeakSender<Value>,
) -> Result<()> {
    let mut reader = BufReader::new(stdout);
    loop {
        let mut line = Vec::new();
        let mut bounded = tokio::io::AsyncReadExt::take(&mut reader, (MAX_FRAME + 1) as u64);
        let size = bounded
            .read_until(b'\n', &mut line)
            .await
            .map_err(|_| "cannot read MCP response")?;
        if size == 0 {
            return Err("MCP subprocess disconnected");
        }
        if size > MAX_FRAME {
            return Err("oversized MCP response");
        }
        let message: Value = serde_json::from_slice(&line).map_err(|_| "invalid MCP response")?;
        if message["jsonrpc"] != "2.0" {
            return Err("invalid MCP response");
        }
        if let Some(method) = message["method"].as_str() {
            if super::valid_id(&message["id"]) {
                let id = message["id"].clone();
                let reply = if method == "ping" {
                    response(id, json!({}))
                } else {
                    error(id, -32601, "unsupported client request")
                };
                output
                    .upgrade()
                    .ok_or("MCP subprocess disconnected")?
                    .try_send(reply)
                    .map_err(|_| "MCP subprocess disconnected")?;
            }
        } else if let Some(id) = message["id"].as_u64()
            && let Some(tx) = pending.lock().unwrap().remove(&id)
        {
            let _ = tx.send(Ok(message));
        }
    }
}
