//! Each slot owns one routable process. Removing it stops admission immediately.
//! Calls retain the old process until the last response body drops, at which
//! point the writer closes and the process owner performs graceful shutdown.
use super::{Registration, Result, Runtime, worker};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, ChildStdout},
    sync::{mpsc, oneshot, watch},
    time::{Instant, timeout},
};

pub(super) const FAILED: &str = "provider worker failed";
const GRACE: Duration = Duration::from_secs(2);

struct SupervisorConfig {
    idle_timeout: Duration,
    max_rss_mb: u32,
    start_timeout: Duration,
}

impl Default for SupervisorConfig {
    fn default() -> Self {
        Self {
            idle_timeout: Duration::from_secs(300),
            max_rss_mb: 256,
            start_timeout: Duration::from_secs(20),
        }
    }
}

impl From<&Runtime> for SupervisorConfig {
    fn from(runtime: &Runtime) -> Self {
        let mut config = Self::default();
        if let Some(seconds) = runtime.idle_timeout_secs {
            config.idle_timeout = Duration::from_secs(seconds);
        }
        if let Some(mb) = runtime.max_rss_mb {
            config.max_rss_mb = mb;
        }
        config
    }
}

#[derive(Default)]
pub(super) struct PluginSupervisor {
    slots: Mutex<HashMap<String, WorkerSlot>>,
}

struct WorkerSlot {
    options_digest: [u8; 32],
    state: Arc<Mutex<Slot>>,
}

#[derive(Default)]
enum Slot {
    #[default]
    Sleeping,
    Invalidated,
    Starting(
        watch::Receiver<Option<Result<Arc<Instance>>>>,
        tokio::task::AbortHandle,
    ),
    Running(Arc<Instance>),
}

impl Registration {
    // Worker identity and protocol discovery both depend on provider options.
    pub(super) fn worker_digest(&self) -> Result<[u8; 32]> {
        Ok(crate::share::hash_key(
            &serde_json::to_string(self).map_err(|_| FAILED)?,
        ))
    }
}

impl PluginSupervisor {
    pub(super) fn invalidate(&self, name: &str) {
        let mut slots = self.slots.lock().unwrap();
        slots.retain(|key, worker| {
            if key.split('/').next() != Some(name) {
                return true;
            }
            let slot = &worker.state;
            // Existing calls keep their Arc until their response drains.
            let previous = std::mem::replace(&mut *slot.lock().unwrap(), Slot::Invalidated);
            if let Slot::Starting(_, task) = previous {
                task.abort();
            }
            false
        });
    }

    fn slot(
        &self,
        name: &str,
        config: &SupervisorConfig,
        options_digest: [u8; 32],
    ) -> Arc<Mutex<Slot>> {
        let mut slots = self.slots.lock().unwrap();
        // Detach the whole slot (including an in-progress startup). Existing
        // requests retain their snapshot and can finish streaming.
        if slots
            .get(name)
            .is_some_and(|s| s.options_digest != options_digest)
        {
            slots.remove(name);
        }
        slots
            .entry(name.to_owned())
            .or_insert_with(|| {
                let slot = Arc::new(Mutex::new(Slot::Sleeping));
                let weak = Arc::downgrade(&slot);
                let interval = (config.idle_timeout / 4)
                    .clamp(Duration::from_millis(250), Duration::from_secs(15));
                tokio::spawn(async move {
                    loop {
                        tokio::time::sleep(interval).await;
                        let Some(slot) = weak.upgrade() else { break };
                        let mut state = slot.lock().unwrap();
                        if let Slot::Running(instance) = &*state
                            && instance.retire()
                        {
                            *state = Slot::Sleeping;
                        }
                    }
                });
                WorkerSlot {
                    options_digest,
                    state: slot,
                }
            })
            .state
            .clone()
    }

    pub(super) async fn call(
        &self,
        name: &str,
        registration: &Registration,
        method: &str,
        params: &Value,
    ) -> Result<Call> {
        let config = SupervisorConfig::from(&registration.runtime);
        let profile = super::oauth::profile(params)?;
        let digest = registration.worker_digest()?;
        let account = params["account"].as_str().unwrap_or("default").to_owned();
        let key = format!("{name}/{}", params["account"].as_str().unwrap_or(""));
        let slot = self.slot(&key, &config, digest);
        let mut waiting = {
            let mut state = slot.lock().unwrap();
            match &*state {
                Slot::Running(instance)
                    if instance.oauth_profile == profile && !instance.closed() =>
                {
                    return instance.call(method, params);
                }
                Slot::Invalidated => return Err(FAILED),
                Slot::Starting(rx, _) => rx.clone(),
                _ => {
                    let (tx, rx) = watch::channel(None);
                    let slot = slot.clone();
                    let registration = registration.clone();
                    let name = name.to_owned();
                    let profile = profile.clone();
                    // Startup belongs to the slot, not the first HTTP client.
                    let task = tokio::spawn(async move {
                        let limit = config.start_timeout;
                        let start = Instance::start(&name, registration, profile, config, account);
                        let result = timeout(limit, start)
                            .await
                            .unwrap_or(Err("Bun plugin timed out"));
                        let mut state = slot.lock().unwrap();
                        if !matches!(*state, Slot::Starting(..)) {
                            return;
                        }
                        *state = match &result {
                            Ok(instance) => Slot::Running(instance.clone()),
                            Err(_) => Slot::Sleeping,
                        };
                        tx.send_replace(Some(result));
                    });
                    *state = Slot::Starting(rx.clone(), task.abort_handle());
                    rx
                }
            }
        };
        waiting.changed().await.map_err(|_| FAILED)?;
        let instance = waiting.borrow().clone().ok_or(FAILED)??;
        if instance.oauth_profile != profile {
            return Err(super::oauth::LOGIN);
        }
        let state = slot.lock().unwrap();
        if !matches!(&*state, Slot::Running(current) if Arc::ptr_eq(current, &instance)) {
            return Err(FAILED);
        }
        instance.call(method, params)
    }
}

fn private_profile(name: &str) -> Result<PathBuf> {
    if !super::valid_name(name) {
        return Err(FAILED);
    }
    let parent = super::state_path()?.with_file_name("plugin-profiles");
    let profile = parent.join(name);
    for dir in [&parent, &profile] {
        super::private_dir(dir)?;
    }
    profile.canonicalize().map_err(|_| FAILED)
}

#[derive(Default)]
struct Pending {
    calls: HashMap<u64, Option<mpsc::Sender<Value>>>,
    idle_since: Option<Instant>,
    closed: bool,
}

struct Instance {
    config: SupervisorConfig,
    oauth_profile: Option<PathBuf>,
    pid: u32,
    next: AtomicU64,
    output: mpsc::UnboundedSender<Value>,
    // Closing this sender also wakes a writer blocked on a full stdin pipe.
    _lifetime: oneshot::Sender<()>,
    pending: Arc<Mutex<Pending>>,
}

impl Instance {
    async fn start(
        name: &str,
        registration: Registration,
        oauth_profile: Option<PathBuf>,
        config: SupervisorConfig,
        account: String,
    ) -> Result<Arc<Self>> {
        let home = match &oauth_profile {
            Some(dir) => dir.clone(),
            None => private_profile(name)?,
        };
        let nonce = crate::share::generate_caller_key().map_err(|_| FAILED)?;
        let mut worker = worker::spawn_process(
            worker::bun().await?,
            &registration.approval,
            include_str!("host_lite.mjs"),
            None,
            true,
            Some(&home),
            Some(worker::Execution::Supervised(&registration.runtime)),
        )?;
        let stdin = worker.child.stdin.take().ok_or(FAILED)?;
        let stdout = worker.child.stdout.take().ok_or(FAILED)?;
        let pid = worker.child.id().ok_or(FAILED)?;
        let (output, rx) = mpsc::unbounded_channel();
        let (lifetime, shutdown) = oneshot::channel();
        let pending = Arc::new(Mutex::new(Pending::default()));
        let oauth = oauth_profile.is_some();
        let instance = Arc::new(Self {
            config,
            oauth_profile,
            pid,
            next: AtomicU64::new(1),
            output,
            _lifetime: lifetime,
            pending: pending.clone(),
        });
        tokio::spawn(run(
            worker,
            stdin,
            stdout,
            rx,
            shutdown,
            pending,
            nonce.clone(),
        ));
        let mut init = instance.call(
            "init",
            &json!({"nonce":nonce,"account":account,"oauth":oauth,"providerOptions":registration.provider_options}),
        )?;
        if init.receive().await? != true {
            return Err(FAILED);
        }
        Ok(instance)
    }

    fn closed(&self) -> bool {
        self.pending.lock().unwrap().closed
    }

    fn retire(&self) -> bool {
        let pending = self.pending.lock().unwrap();
        pending.closed
            || (pending.calls.is_empty()
                && pending
                    .idle_since
                    .is_some_and(|t| t.elapsed() >= self.config.idle_timeout))
            || rss(self.pid)
                .is_some_and(|bytes| bytes > u64::from(self.config.max_rss_mb) * 1024 * 1024)
    }

    fn call(self: &Arc<Self>, method: &str, params: &Value) -> Result<Call> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel(2);
        {
            let mut pending = self.pending.lock().unwrap();
            if pending.closed {
                return Err(FAILED);
            }
            pending.calls.insert(id, Some(tx));
        }
        let call = Call {
            instance: self.clone(),
            id,
            rx,
        };
        call.send(method, params)?;
        Ok(call)
    }
}

/// The entry in Pending is the inflight guard, including time spent waiting
/// for downstream HTTP capacity between polls.
pub(super) struct Call {
    instance: Arc<Instance>,
    id: u64,
    rx: mpsc::Receiver<Value>,
}

impl Drop for Call {
    fn drop(&mut self) {
        let mut pending = self.instance.pending.lock().unwrap();
        pending.calls.remove(&self.id);
        if pending.calls.is_empty() {
            pending.idle_since = Some(Instant::now());
        }
        let _ = self.send("abort", &Value::Null);
    }
}

impl Call {
    fn send(&self, method: &str, params: &Value) -> Result<()> {
        self.instance
            .output
            .send(json!({"id":self.id,"method":method,"params":params}))
            .map_err(|_| FAILED)
    }

    pub(super) async fn receive(&mut self) -> Result<Value> {
        let mut frame = self.rx.recv().await.ok_or(FAILED)?;
        frame.get_mut("result").map(Value::take).ok_or(FAILED)
    }

    pub(super) async fn chunk(&mut self) -> Result<Option<Vec<u8>>> {
        self.send("credit", &Value::Null)?;
        let frame = self.receive().await?;
        if frame["done"] == true {
            return Ok(None);
        }
        let chunk = frame["chunk"].as_str().ok_or(FAILED)?;
        STANDARD.decode(chunk).map(Some).map_err(|_| FAILED)
    }
}

async fn read_frames(
    stdout: impl tokio::io::AsyncRead + Unpin,
    pending: &Mutex<Pending>,
    nonce: &str,
) {
    let mut reader = BufReader::new(stdout);
    let prefix = format!("{{\"nonce\":\"{nonce}\",\"id\":");
    let mut line = Vec::new();
    loop {
        line.clear();
        let mut limited = (&mut reader).take(super::super::LIMIT as u64 + 1024);
        if !matches!(limited.read_until(b'\n', &mut line).await, Ok(n) if n > 0) {
            break;
        }
        let oversized = !line.ends_with(b"\n");
        if oversized {
            while let Ok(buf) = reader.fill_buf().await {
                if buf.is_empty() {
                    break;
                }
                let end = buf.iter().position(|&b| b == b'\n');
                let consumed = end.map_or(buf.len(), |i| i + 1);
                reader.consume(consumed);
                if end.is_some() {
                    break;
                }
            }
        }
        // On Windows a native writer may share fd 1. Recover the authenticated
        // prefix even after a partial line, without buffering unlimited noise.
        let Some(start) = line
            .windows(prefix.len())
            .position(|w| w == prefix.as_bytes())
        else {
            continue;
        };
        let bytes = &line[start..];
        let digits = bytes[prefix.len()..]
            .split(|b| *b == b',')
            .next()
            .unwrap_or_default();
        let Ok(id) = serde_json::from_slice::<u64>(digits) else {
            continue;
        };
        let frame = if oversized {
            Value::Null
        } else {
            serde_json::from_slice(bytes).unwrap_or(Value::Null)
        };
        let mut pending = pending.lock().unwrap();
        if let Some(channel) = pending.calls.get_mut(&id)
            && let Some(tx) = channel
            && tx.try_send(frame).is_err()
        {
            // A broken sender can fail only its own call. Keep the guard
            // registered until the body drops, even when its channel closes.
            *channel = None;
        }
    }
}

async fn run(
    mut worker: worker::Spawned,
    mut stdin: ChildStdin,
    stdout: ChildStdout,
    mut rx: mpsc::UnboundedReceiver<Value>,
    shutdown: oneshot::Receiver<()>,
    pending: Arc<Mutex<Pending>>,
    nonce: String,
) {
    let writer = async {
        while let Some(frame) = rx.recv().await {
            let mut line = frame.to_string();
            line.push('\n');
            if stdin.write_all(line.as_bytes()).await.is_err() {
                return;
            }
        }
    };
    let exited = tokio::select! {
        _ = worker.child.wait() => true,
        _ = read_frames(stdout, &pending, &nonce) => false,
        _ = writer => false,
        _ = shutdown => false,
    };
    {
        let mut pending = pending.lock().unwrap();
        pending.closed = true;
        pending.calls.clear();
    }
    if exited {
        return;
    }
    let graceful = async {
        let _ = stdin
            .write_all(b"{\"id\":0,\"method\":\"shutdown\",\"params\":null}\n")
            .await;
        worker.child.wait().await
    };
    if timeout(GRACE, graceful).await.is_err() {
        #[cfg(unix)]
        worker.tree.terminate();
        if timeout(GRACE, worker.child.wait()).await.is_err() {
            drop(worker.tree);
            let _ = worker.child.kill().await;
        }
    }
}

#[cfg(target_os = "macos")]
fn rss(pid: u32) -> Option<u64> {
    let mut info = std::mem::MaybeUninit::<libc::proc_taskinfo>::uninit();
    let size = std::mem::size_of_val(&info) as i32;
    // SAFETY: proc_pidinfo receives a writable buffer of the exact task-info
    // size. Read only after the kernel reports filling the entire structure.
    unsafe {
        let read = libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTASKINFO,
            0,
            info.as_mut_ptr().cast(),
            size,
        );
        (read == size).then(|| info.assume_init().pti_resident_size)
    }
}

#[cfg(target_os = "linux")]
fn rss(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/statm")).ok()?;
    let pages: u64 = stat.split_whitespace().nth(1)?.parse().ok()?;
    // SAFETY: sysconf takes a constant selector and no pointers.
    pages.checked_mul(u64::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).ok()?)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn rss(_: u32) -> Option<u64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_registry_and_sparse_runtime_round_trip() {
        let mut row = json!({"approval":{"path":"plugin","entry":"index.mjs","sha256":"digest"},"enabled":true});
        let legacy: Registration = serde_json::from_value(row.clone()).unwrap();
        assert!(
            serde_json::to_value(&legacy)
                .unwrap()
                .get("runtime")
                .is_none()
        );
        let config = SupervisorConfig::from(&legacy.runtime);
        assert_eq!(config.idle_timeout, Duration::from_secs(300));
        assert_eq!(config.start_timeout, Duration::from_secs(20));
        assert_eq!(config.max_rss_mb, 256);
        row["runtime"] = json!({"env_allow":["TEST_TOKEN_FILE"]});
        let updated: Registration = serde_json::from_value(row.clone()).unwrap();
        assert!(!updated.runtime.inherit_path);
        assert_eq!(
            serde_json::to_value(updated).unwrap()["runtime"],
            row["runtime"]
        );
        row["runtime"]["inherit_all"] = json!(true);
        assert!(serde_json::from_value::<Registration>(row).is_err());
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn kernel_reports_process_residency() {
        assert!(rss(std::process::id()).is_some_and(|size| size > 0));
    }

    #[tokio::test]
    async fn frame_errors_and_backpressure_are_per_call() {
        let pending = Mutex::new(Pending::default());
        let register = |id| {
            let (tx, rx) = mpsc::channel(2);
            pending.lock().unwrap().calls.insert(id, Some(tx));
            rx
        };
        let mut stalled = register(1);
        let mut oversized = register(2);
        let mut healthy = register(3);
        let mut input = vec![b'x'; 6 << 20];
        input.extend_from_slice(b"\n{\"nonce\":\"n\",\"id\":null,\"error\":{}}\n");
        for _ in 0..3 {
            input.extend_from_slice(b"{\"nonce\":\"n\",\"id\":1,\"result\":1}\n");
        }
        input.extend_from_slice(b"{\"nonce\":\"n\",\"id\":2,\"result\":\"");
        input.extend(std::iter::repeat_n(b'x', 6 << 20));
        input.extend_from_slice(b"\"}\nnative-partial{\"nonce\":\"n\",\"id\":3,\"result\":42}\n");
        read_frames(input.as_slice(), &pending, "n").await;
        assert!(stalled.is_closed());
        assert_eq!(stalled.try_recv().unwrap()["result"], 1);
        assert!(oversized.try_recv().unwrap().is_null());
        assert_eq!(healthy.try_recv().unwrap()["result"], 42);
    }

    #[test]
    fn reserved_names_are_case_insensitive() {
        for name in [
            "",
            "A-B",
            "_=",
            "1A",
            "é",
            "Ld_A",
            "DYLD_A",
            "bun_config_a",
            "NODE_A",
            "SSL_CERT_FILE",
            "curl_ca_bundle",
            "DENO_A",
            "pythonpath",
            "rustflags",
            "cargo_home",
            "Path",
            "Home",
            "UserProfile",
            "xdg_config_home",
            "XDG_DATA_HOME",
            "XDG_CACHE_HOME",
            "tmpdir",
            "Temp",
            "TMP",
            "magpie_key",
        ] {
            let runtime = Runtime {
                env_allow: vec![name.into()],
                ..Default::default()
            };
            assert!(runtime.validate().is_err(), "{name}");
        }
    }
}
