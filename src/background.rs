//! The child watches its own lease. Never signal an OS process by a saved PID.
use crate::{Command, clients, setup};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{self, Read, Seek, SeekFrom, Write},
    net::SocketAddr,
    path::{Path, PathBuf},
    process::{Command as Process, ExitStatus, Stdio},
    time::Duration,
};

fn extract_startup_error(text: &str) -> Option<String> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('{'))
        .filter(|line| !line.eq_ignore_ascii_case("For more information, try '--help'."))
        .collect();
    if lines.is_empty() {
        return None;
    }
    if let Some(pos) = lines.iter().rposition(|line| line.starts_with("error:")) {
        let mut parts = vec![lines[pos]];
        for next in &lines[pos + 1..] {
            if next.starts_with("Usage:") {
                break;
            }
            parts.push(next);
            if parts.len() >= 3 {
                break;
            }
        }
        return Some(parts.join(" "));
    }
    lines.last().map(|line| {
        line.strip_prefix("magpie-rust: ")
            .unwrap_or(line)
            .to_owned()
    })
}

fn read_startup_error(log_path: &std::path::Path, start_offset: u64) -> Option<String> {
    let mut file = fs::File::open(log_path).ok()?;
    file.seek(SeekFrom::Start(start_offset)).ok()?;
    let mut buf = Vec::new();
    file.take(16 * 1024).read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    extract_startup_error(&text)
}

const LEASE: &str = "MAGPIE_RUST_BACKGROUND_LEASE";
const MAX_TRANSIENT_LEASE_READ_ERRORS: u8 = 4;

fn open_lock(path: &std::path::Path) -> io::Result<fs::File> {
    fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
}

/// Atomically writes an ephemeral runtime lease file (`.pid`, `.listen`, `.version`)
/// without stalling on `sync_all()` — OS `.running` flock already validates liveness
/// across crashes. Retries transient Windows sharing errors on replace.
fn write_lease_file(path: &Path, data: &[u8]) -> io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let mut tmp =
        tempfile::NamedTempFile::new_in(dir).map_err(|e| crate::paths::strip_temp_path(&e))?;
    tmp.write_all(data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = tmp
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o600));
    }
    #[cfg(windows)]
    {
        let mut tmp = tmp;
        let mut attempt = 0usize;
        loop {
            match tmp.persist(path) {
                Ok(_) => return Ok(()),
                Err(e) => {
                    let err = crate::paths::strip_temp_path(&e.error);
                    let transient = err.kind() == io::ErrorKind::PermissionDenied
                        || matches!(err.raw_os_error(), Some(5 | 32));
                    let readonly = fs::metadata(path).is_ok_and(|m| m.permissions().readonly());
                    if attempt < 15 && transient && !readonly {
                        tmp = e.file;
                        let delay_ms = (((attempt + 1) as u64) * 5).min(20);
                        std::thread::sleep(Duration::from_millis(delay_ms));
                        attempt += 1;
                        continue;
                    }
                    return Err(err);
                }
            }
        }
    }
    #[cfg(not(windows))]
    {
        tmp.persist(path)
            .map(|_| ())
            .map_err(|e| crate::paths::strip_temp_path(&e.error))
    }
}

pub fn running_lock() -> io::Result<Option<fs::File>> {
    let Some(path) = env::var_os(LEASE) else {
        return Ok(None);
    };
    let file = open_lock(&PathBuf::from(path).with_extension("running"))?;
    fs2::FileExt::try_lock_exclusive(&file)?;
    Ok(Some(file))
}

/// Writes the managed daemon's own PID lease file after `running_lock()` and
/// `TcpListener::bind()` succeed, before starting `axum::serve` and
/// `background::shutdown()`. Eliminates the parent-write vs `lease_watcher`
/// startup race where a slow parent `sync_all()` caused the child to exit cleanly.
pub fn claim_lease() -> io::Result<()> {
    let Some(path) = env::var_os(LEASE) else {
        return Ok(());
    };
    let path = PathBuf::from(path);
    write_lease_file(&path, std::process::id().to_string().as_bytes())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LeaseCheck {
    Active,
    Released,
    TransientError,
}

fn check_lease_state(read_result: io::Result<String>, expected_pid: &str) -> LeaseCheck {
    match read_result {
        Ok(content) if content.trim() == expected_pid => LeaseCheck::Active,
        Ok(_) => LeaseCheck::Released,
        Err(err) if err.kind() == io::ErrorKind::NotFound => LeaseCheck::Released,
        Err(_) => LeaseCheck::TransientError,
    }
}

fn format_startup_failure_detail(
    log_path: &Path,
    log_error: Option<String>,
    child_exit: Option<ExitStatus>,
    probe_addr: SocketAddr,
    saw_healthz_200: bool,
) -> String {
    if let Some(msg) = log_error {
        return format!("{msg} (log: {})", log_path.display());
    }
    let cause = match child_exit {
        Some(status) => match status.code() {
            Some(code) => format!("child exited early with code {code}"),
            None => format!("child exited early ({status})"),
        },
        None => format!(
            "timed out waiting for readiness on http://{probe_addr}; healthz_ok={saw_healthz_200}"
        ),
    };
    format!(
        "gateway failed to start ({cause}). Check {} or run `magpie-rust doctor`.",
        log_path.display()
    )
}

pub const CLI_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedGatewayInfo {
    pub pid: u32,
    pub daemon_version: Option<String>,
    pub version_mismatch: bool,
}

fn listen_path(pid_path: &std::path::Path) -> PathBuf {
    pid_path.with_extension("listen")
}

fn version_path(pid_path: &std::path::Path) -> PathBuf {
    pid_path.with_extension("version")
}

fn normalize_version(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    let ver = trimmed.strip_prefix('v').unwrap_or(trimmed);
    (!ver.is_empty()).then_some(ver)
}

fn read_lease_version(pid_path: &std::path::Path) -> Option<String> {
    let raw = fs::read_to_string(version_path(pid_path)).ok()?;
    normalize_version(&raw).map(str::to_owned)
}

fn status_version(data: &Value) -> Option<String> {
    data.get("version")
        .and_then(Value::as_str)
        .and_then(normalize_version)
        .map(str::to_owned)
}

/// Returns true when the running daemon's version does not match the CLI version.
/// A missing version (`None`, e.g. a legacy lease or status response without a
/// version field) is treated as unknown/older and therefore a mismatch.
pub fn is_version_mismatch(daemon_version: Option<&str>, cli_version: &str) -> bool {
    let cli = normalize_version(cli_version).unwrap_or(cli_version);
    daemon_version.and_then(normalize_version) != Some(cli)
}

pub fn format_version_mismatch_warning(daemon_version: Option<&str>, cli_version: &str) -> String {
    let cli = normalize_version(cli_version).unwrap_or(cli_version);
    match daemon_version.and_then(normalize_version) {
        Some(ver) => format!(
            "Running gateway is v{ver}, but CLI is v{cli}. Restart with `magpie-rust down && magpie-rust up`."
        ),
        None => format!(
            "Running gateway version is unknown (older release), but CLI is v{cli}. Restart with `magpie-rust down && magpie-rust up`."
        ),
    }
}

fn resolve_running_daemon_version(
    pid_path: &std::path::Path,
    status_data: Option<&Value>,
) -> Option<String> {
    let file_pid = fs::read_to_string(pid_path)
        .ok()
        .and_then(|p| p.trim().parse::<u32>().ok());
    let is_managed = is_running_lock_held(pid_path)
        && match (file_pid, status_data.and_then(|d| d["pid"].as_u64())) {
            (Some(managed), Some(live)) => u64::from(managed) == live,
            (Some(_), None) => true,
            _ => false,
        };
    if is_managed {
        read_lease_version(pid_path).or_else(|| status_data.and_then(status_version))
    } else {
        status_data.and_then(status_version)
    }
}

fn is_running_lock_held(pid_path: &std::path::Path) -> bool {
    let running_path = pid_path.with_extension("running");
    let Ok(file) = fs::File::options().write(true).open(&running_path) else {
        return false;
    };
    fs2::FileExt::try_lock_exclusive(&file).is_err()
}

/// Returns the listen address of the currently running managed gateway for this
/// config home, if its `.pid` lease exists and its `.running` lock is held.
pub fn active_managed_listen() -> Option<SocketAddr> {
    let pid_path = setup::config_path()?.with_extension("pid");
    if !pid_path.exists() || !is_running_lock_held(&pid_path) {
        return None;
    }
    fs::read_to_string(listen_path(&pid_path))
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// Returns PID and version metadata for the gateway managed by this home if it
/// is currently serving `addr` (verified via PID file + `/api/status` PID match,
/// or `/healthz` + active `.running` lease lock when local status requires a key).
pub async fn managed_gateway_info(
    addr: SocketAddr,
    share_enabled: bool,
) -> Option<ManagedGatewayInfo> {
    let pid_path = setup::config_path()?.with_extension("pid");
    let managed_pid: u32 = fs::read_to_string(&pid_path).ok()?.trim().parse().ok()?;
    let probe_addr = if addr.ip().is_unspecified() {
        SocketAddr::from(([127, 0, 0, 1], addr.port()))
    } else {
        addr
    };
    if !probe_addr.ip().is_loopback() && !share_enabled {
        return None;
    }
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(500))
        .build()
        .ok()?;
    let status_resp = http
        .get(format!("http://{probe_addr}/api/status"))
        .send()
        .await
        .ok()?;
    if status_resp.status().is_success() {
        let data: Value = serde_json::from_slice(&status_resp.bytes().await.ok()?).ok()?;
        data["upstreams"].as_array()?;
        if data["pid"].as_u64() != Some(u64::from(managed_pid)) {
            return None;
        }
        let daemon_version = resolve_running_daemon_version(&pid_path, Some(&data));
        let version_mismatch = is_version_mismatch(daemon_version.as_deref(), CLI_VERSION);
        return Some(ManagedGatewayInfo {
            pid: managed_pid,
            daemon_version,
            version_mismatch,
        });
    }
    if status_resp.status() == reqwest::StatusCode::UNAUTHORIZED {
        let health_resp = http
            .get(format!("http://{probe_addr}/healthz"))
            .send()
            .await
            .ok()?;
        let health_ok = health_resp.status().is_success()
            && health_resp
                .text()
                .await
                .is_ok_and(|body| body.trim() == "ok");
        if health_ok && is_running_lock_held(&pid_path) {
            let daemon_version = read_lease_version(&pid_path);
            let version_mismatch = is_version_mismatch(daemon_version.as_deref(), CLI_VERSION);
            return Some(ManagedGatewayInfo {
                pid: managed_pid,
                daemon_version,
                version_mismatch,
            });
        }
    }
    None
}

async fn termination_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sigterm) => {
                sigterm.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => {}
        () = terminate => {}
    }
}

pub async fn shutdown() {
    let Some(path) = env::var_os(LEASE) else {
        termination_signal().await;
        return;
    };
    let pid = std::process::id().to_string();
    let lease_watcher = async {
        let mut transient_errors = 0u8;
        loop {
            tokio::time::sleep(Duration::from_millis(250)).await;
            match check_lease_state(fs::read_to_string(&path), &pid) {
                LeaseCheck::Active => transient_errors = 0,
                LeaseCheck::Released => return,
                LeaseCheck::TransientError => {
                    transient_errors = transient_errors.saturating_add(1);
                    if transient_errors >= MAX_TRANSIENT_LEASE_READ_ERRORS {
                        return;
                    }
                }
            }
        }
    };
    tokio::select! {
        () = lease_watcher => {}
        () = termination_signal() => {}
    }
}

// Redirecting the child's standard streams does not exclude other inheritable
// handles from CreateProcess. A spare writer keeps Command::output waiting
// for EOF until the gateway exits. This short-lived CLI never needs to pass
// its original pipes to a child, and console handles need no modification.
#[cfg(windows)]
fn isolate_pipes() -> io::Result<()> {
    use windows_sys::Win32::{
        Foundation::{HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation},
        Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType},
        System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
    };
    for stream in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: the CLI owns its standard handles throughout spawn. We only
        // clear the inheritance bit, without closing or replacing the handles.
        unsafe {
            let handle = GetStdHandle(stream);
            if !handle.is_null()
                && handle != INVALID_HANDLE_VALUE
                && GetFileType(handle) == FILE_TYPE_PIPE
                && SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) == 0
            {
                return Err(io::Error::last_os_error());
            }
        }
    }
    Ok(())
}

pub fn run(cmd: Command, home: Option<PathBuf>) -> Result<(), Box<dyn std::error::Error>> {
    let reg_for_share = if matches!(cmd, Command::Status { .. } | Command::Up { .. }) {
        Some(crate::registry::load()?)
    } else {
        None
    };
    let share_enabled = reg_for_share.as_ref().is_some_and(|r| r.share.enabled);
    let path = setup::config_path()
        .ok_or("missing config path")?
        .with_extension("pid");
    fs::create_dir_all(path.parent().unwrap())?;
    let lock = open_lock(&path.with_extension("lock"))?;
    fs2::FileExt::try_lock_exclusive(&lock)?;
    let pid = fs::read_to_string(&path)
        .ok()
        .and_then(|p| p.parse::<u32>().ok());
    if matches!(cmd, Command::Down) {
        let Some(id) = pid else {
            println!("No managed gateway");
            return Ok(());
        };
        let file = open_lock(&path.with_extension("running"))?;
        fs::remove_file(&path)?;
        let _ = fs::remove_file(listen_path(&path));
        let _ = fs::remove_file(version_path(&path));
        for _ in 0..50 {
            if fs2::FileExt::try_lock_exclusive(&file).is_ok() {
                println!("Released gateway PID {id}");
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        return Err(
            "shutdown requested, still draining. Wait a moment and check `magpie-rust status`."
                .into(),
        );
    }
    let listen_override = match &cmd {
        Command::Up { listen } => *listen,
        _ => None,
    };
    let managed_listen = active_managed_listen();
    let addr: SocketAddr = if let Some(listen) = listen_override {
        listen
    } else if let Some(active) = managed_listen {
        active
    } else {
        env::var("MAGPIE_RUST_LISTEN")
            .ok()
            .or_else(|| {
                reg_for_share
                    .as_ref()
                    .filter(|r| r.share.enabled)
                    .and_then(|r| r.share.listen.clone())
            })
            .unwrap_or_else(|| "127.0.0.1:8787".into())
            .parse()?
    };
    let probe_addr = if addr.ip().is_unspecified() {
        SocketAddr::from(([127, 0, 0, 1], addr.port()))
    } else {
        addr
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let _guard = rt.enter();
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_millis(500))
        .build()?;
    let inspect = || {
        rt.block_on(async {
            if !probe_addr.ip().is_loopback() && !share_enabled {
                return None;
            }
            let response = http
                .get(format!("http://{probe_addr}/api/status"))
                .send()
                .await
                .ok()?
                .error_for_status()
                .ok()?;
            let data: Value = serde_json::from_slice(&response.bytes().await.ok()?).ok()?;
            data["pid"].as_u64()?;
            data["upstreams"].as_array()?;
            Some(data)
        })
    };
    let status = inspect();
    match cmd {
        Command::Status { json, .. } => {
            let managed_fallback = if status.is_none() {
                rt.block_on(managed_gateway_info(addr, share_enabled))
            } else {
                None
            };
            let running = status.is_some() || managed_fallback.is_some();
            let (daemon_version, version_mismatch) = if let Some(ref s) = status {
                let ver = resolve_running_daemon_version(&path, Some(s));
                let mismatch = is_version_mismatch(ver.as_deref(), CLI_VERSION);
                (ver, mismatch)
            } else if let Some(ref info) = managed_fallback {
                (info.daemon_version.clone(), info.version_mismatch)
            } else {
                (None, false)
            };
            let mut data = status.unwrap_or_else(|| {
                let pid_val = managed_fallback
                    .as_ref()
                    .map_or(Value::Null, |info| json!(info.pid));
                json!({"pid":pid_val,"upstreams":[],"failover_count":0,"recent_requests":[],"cooldowns":[]})
            });
            if !running && let Some(reg) = &reg_for_share {
                data["providers"] = json!(crate::status::status_providers(reg));
            }
            data["running"] = json!(running);
            data["listen"] = json!(addr);
            data["cli_version"] = json!(CLI_VERSION);
            data["daemon_version"] = json!(daemon_version);
            data["version_mismatch"] = json!(version_mismatch);
            let mut client_report = clients::report(home, None, true, false)?;
            data["clients"] = client_report["clients"].take();
            if let Some(mismatches) = client_report
                .get("client_port_mismatches")
                .filter(|v| v.as_object().is_some_and(|m| !m.is_empty()))
            {
                data["client_port_mismatches"] = mismatches.clone();
            }
            if json {
                println!("{data}")
            } else {
                if running {
                    let active_suffix = data["current_provider"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(|p| format!("  ·  serving: {p}"))
                        .unwrap_or_default();
                    println!(
                        "✓ Running  http://{}  (PID {}){active_suffix}",
                        addr,
                        data["pid"].as_u64().unwrap_or(0)
                    );
                    if version_mismatch {
                        println!(
                            "⚠ {}",
                            format_version_mismatch_warning(daemon_version.as_deref(), CLI_VERSION)
                        );
                    }
                } else {
                    println!("✗ Stopped  http://{}", addr);
                }
                println!("\nUpstreams:");
                match data["upstreams"].as_array() {
                    Some(list) if !list.is_empty() => {
                        for u in list {
                            let url = u["url"].as_str().unwrap_or("(unknown)");
                            if u["reachable"] == true {
                                let ms = u["connect_ms"]
                                    .as_f64()
                                    .map(|v| format!(" ({v:.1} ms)"))
                                    .unwrap_or_default();
                                println!("  ✓ {url}{ms}");
                            } else if u["reachable"] == false {
                                let err = u["error"].as_str().unwrap_or("unreachable");
                                println!("  ✗ {url} ({err})");
                            } else {
                                println!("  · {url} (checking)");
                            }
                        }
                    }
                    _ => println!("  (none)"),
                }
                if let Some(providers) = data["providers"].as_array()
                    && !providers.is_empty()
                {
                    let current_prov = data["current_provider"].as_str();
                    let by_provider = data["usage_ledger"]["by_provider"].as_object();
                    let cooldowns_arr = data["cooldowns"].as_array();
                    let rate_limits_arr = data["rate_limits"].as_array();
                    println!("\nProviders:");
                    for provider in providers {
                        let name = provider["name"].as_str().unwrap_or("—");
                        let proto = provider["protocol"].as_str().unwrap_or("—");
                        let auth = provider["auth"].as_str().unwrap_or("api-key");
                        let enabled = provider["enabled"].as_bool().unwrap_or(true);
                        let url = provider["base_url"].as_str().unwrap_or("—");
                        let is_active = current_prov == Some(name);
                        let active_cd = cooldowns_arr.and_then(|list| {
                            list.iter().find(|cd| cd["provider"].as_str() == Some(name))
                        });
                        let icon = if !enabled {
                            "·"
                        } else if active_cd.is_some()
                            || provider["oauth"]["status"].as_str() == Some("expired")
                            || provider["api_key_configured"] == false
                        {
                            "!"
                        } else {
                            "✓"
                        };
                        let mut tags = Vec::new();
                        if is_active {
                            tags.push("serving".to_owned());
                        }
                        if !enabled {
                            tags.push("disabled".to_owned());
                        } else if let Some(cd) = active_cd {
                            let rem = cd["remaining_seconds"].as_u64().unwrap_or(0);
                            tags.push(format!(
                                "429 cooldown {} left",
                                crate::observability::format_countdown(rem)
                            ));
                        }
                        if auth == "oauth" {
                            let oa = &provider["oauth"];
                            let kind = oa["provider"].as_str().unwrap_or("oauth");
                            let st = oa["status"].as_str().unwrap_or("unknown");
                            let exp =
                                crate::oauth::format_expires_in(oa["expires_in_seconds"].as_i64());
                            let health = oa["refresh_health"]["state"].as_str().unwrap_or("ready");
                            let src = oa["import_source"]
                                .as_str()
                                .map(|s| format!(" src:{s}"))
                                .unwrap_or_default();
                            let err_suffix = oa["refresh_health"]["last_error_code"]
                                .as_str()
                                .map(|c| format!(" ({c})"))
                                .unwrap_or_default();
                            tags.push(format!(
                                "oauth:{kind}{src} {st} exp {exp} refresh:{health}{err_suffix}"
                            ));
                        } else if provider["api_key_configured"] == false {
                            tags.push("no key".to_owned());
                        }
                        let tag_str = if tags.is_empty() {
                            String::new()
                        } else {
                            format!("  [{}]", tags.join(" · "))
                        };
                        println!("  {icon} {name} · {proto} · {url}{tag_str}");
                        if let Some(u) = by_provider.and_then(|m| m.get(name)) {
                            let bucket: crate::ledger::Bucket =
                                serde_json::from_value(u.clone()).unwrap_or_default();
                            if bucket.requests > 0 {
                                println!(
                                    "      tokens: in {} / out {} / cache rd {} wr {} / total {}  ·  cost {}  ·  {} ok / {} err ({}×429)",
                                    crate::observability::format_tokens_short(bucket.input_tokens),
                                    crate::observability::format_tokens_short(bucket.output_tokens),
                                    crate::observability::format_tokens_short(
                                        bucket.cache_read_tokens
                                    ),
                                    crate::observability::format_tokens_short(
                                        bucket.cache_write_tokens
                                    ),
                                    crate::observability::format_tokens_short(
                                        bucket.total_tokens()
                                    ),
                                    bucket.display_cost(),
                                    bucket.success,
                                    bucket.errors,
                                    bucket.status_429,
                                );
                            }
                        }
                        if let Some(rls) = rate_limits_arr {
                            let matches: Vec<String> = rls
                                .iter()
                                .filter(|w| w["provider"].as_str() == Some(name))
                                .map(|w| {
                                    let win = w["window"].as_str().unwrap_or("window");
                                    let rem_part = match (
                                        w["remaining"].as_f64(),
                                        w["limit"].as_f64(),
                                        w["unit"].as_str(),
                                    ) {
                                        (Some(r), Some(l), Some("%")) => {
                                            format!("{r:.1}/{l:.0}% left")
                                        }
                                        (Some(r), Some(l), _) => format!(
                                            "{}/{l:.0} left",
                                            crate::observability::format_tokens_short(
                                                r.max(0.0) as u64
                                            )
                                        ),
                                        (Some(r), None, _) => format!("{r:.0} left"),
                                        _ => w["used_percent"]
                                            .as_f64()
                                            .map(|p| format!("{p:.1}% used"))
                                            .unwrap_or_default(),
                                    };
                                    let reset = w["reset_in_seconds"]
                                        .as_u64()
                                        .map(|s| {
                                            format!(
                                                " resets {}",
                                                crate::observability::format_countdown(s)
                                            )
                                        })
                                        .unwrap_or_default();
                                    format!("{win}: {rem_part}{reset}")
                                })
                                .collect();
                            if !matches.is_empty() {
                                println!("      rate limits: {}", matches.join(" · "));
                            }
                        }
                    }
                }
                if let Some(alerts) = data["alerts"].as_array()
                    && !alerts.is_empty()
                {
                    println!("\nAlerts:");
                    for alert in alerts {
                        if let Some(msg) = alert["message"].as_str() {
                            println!("  ! {msg}");
                        }
                    }
                }
                if let Some(cooldowns) = data["cooldowns"].as_array()
                    && !cooldowns.is_empty()
                {
                    println!("\nCooldowns:");
                    for cd in cooldowns {
                        let key = cd["key"].as_str().unwrap_or("(unknown)");
                        let rem = cd["remaining_seconds"].as_u64().unwrap_or(0);
                        let reason = cd["reason"].as_str().unwrap_or("http_429");
                        let grp = cd["group"]
                            .as_str()
                            .map(|g| format!(" [group/{g}]"))
                            .unwrap_or_default();
                        println!(
                            "  ! {key}{grp}  {reason} cooldown ({} remaining)",
                            crate::observability::format_countdown(rem)
                        );
                    }
                }
                if let Some(tasks) = data["tasks"].as_array()
                    && !tasks.is_empty()
                {
                    println!("\nTask Budgets:");
                    for task in tasks {
                        let id = task["id"].as_str().unwrap_or("—");
                        let req_u = task["requests"]["used"].as_u64().unwrap_or(0);
                        let req_l = task["requests"]["limit"].as_u64().unwrap_or(0);
                        let req_p = task["requests_used_percent"].as_f64().unwrap_or(0.0);
                        let bytes_u = task["input_bytes"]["used"].as_u64().unwrap_or(0);
                        let bytes_l = task["input_bytes"]["limit"].as_u64().unwrap_or(0);
                        let tot_tok = task["total_tokens"].as_u64().unwrap_or(0);
                        let cost_usd = task["cost_usd"].as_f64().unwrap_or(0.0);
                        println!(
                            "  {id:<20} req {req_u}/{req_l} ({req_p:.0}%) · in_bytes {bytes_u}/{bytes_l} · tokens {} · cost {}",
                            crate::observability::format_tokens_short(tot_tok),
                            crate::pricing::format_usd(cost_usd),
                        );
                    }
                }
                println!(
                    "\nTraffic:\n  Failovers: {}  ·  Recent requests: {}",
                    data["failover_count"].as_u64().unwrap_or(0),
                    data["recent_requests"].as_array().map_or(0, Vec::len),
                );
                if let Some(failovers) = data["failovers"].as_array()
                    && !failovers.is_empty()
                {
                    println!("  Recent failovers:");
                    for ev in failovers.iter().rev().take(3) {
                        let from = ev["provider_from"]
                            .as_str()
                            .or_else(|| ev["from"].as_str())
                            .unwrap_or("—");
                        let to = ev["provider_to"]
                            .as_str()
                            .or_else(|| ev["to"].as_str())
                            .unwrap_or("—");
                        let reason = ev["reason"].as_str().unwrap_or("failover");
                        let grp = ev["group"]
                            .as_str()
                            .map(|g| format!(" [group/{g}]"))
                            .unwrap_or_default();
                        println!("    → {from} -> {to}{grp} ({reason})");
                    }
                }
                if let Some(recent) = data["recent_requests"].as_array() {
                    let blocked: Vec<&Value> =
                        recent.iter().filter(|r| r["blocked"] == true).collect();
                    if !blocked.is_empty() {
                        let mut counts: std::collections::BTreeMap<&str, usize> =
                            std::collections::BTreeMap::new();
                        for r in &blocked {
                            let reason = r["reason"].as_str().unwrap_or("blocked");
                            *counts.entry(reason).or_default() += 1;
                        }
                        let summary: Vec<String> = counts
                            .into_iter()
                            .map(|(k, v)| format!("{k}×{v}"))
                            .collect();
                        println!("  Blocked: {} ({})", blocked.len(), summary.join(", "));
                    }
                }
                if let Some(today) = data.get("usage_windows").and_then(|w| w.get("today")) {
                    let req = today["requests"].as_u64().unwrap_or(0);
                    let bucket: crate::ledger::Bucket =
                        serde_json::from_value(today.clone()).unwrap_or_default();
                    let saved = today["cache_saved_usd"].as_f64().unwrap_or(0.0);
                    let hit = today["cache_hit_rate_pct"].as_f64().unwrap_or(0.0);
                    println!(
                        "  Today: {} client requests · {} upstream attempts · estimated cost {}  ·  cache {:.1}% (saved {})",
                        bucket.client_requests(),
                        req,
                        bucket.display_cost(),
                        hit,
                        crate::pricing::format_usd(saved),
                    );
                }
                if running {
                    println!(
                        "  Costs are estimates for reference only and may differ from actual billing."
                    );
                }
                let priv_enabled = data["privacy"]["enabled"]
                    .as_bool()
                    .unwrap_or_else(|| crate::registry::load().is_ok_and(|r| r.privacy_enabled));
                let priv_redacted = data["privacy"]["redacted_count"].as_u64().unwrap_or(0);
                let priv_restored = data["privacy"]["restored_count"].as_u64().unwrap_or(0);
                if priv_enabled {
                    if running {
                        println!(
                            "\nPrivacy:\n  ✓ Enabled  ({priv_redacted} redacted, {priv_restored} restored this session)"
                        );
                    } else {
                        println!("\nPrivacy:\n  ✓ Enabled  (start gateway with `magpie-rust up`)");
                    }
                } else {
                    println!("\nPrivacy:\n  · Disabled  (enable with `magpie-rust privacy on`)");
                }
                if share_enabled {
                    let keys = reg_for_share.as_ref().map_or(0, |r| r.caller_keys.len());
                    println!("\nLAN Sharing:\n  ✓ Enabled  (listen: {addr}, {keys} caller key(s))");
                }
                println!("\nClients:");
                let mismatches = data
                    .get("client_port_mismatches")
                    .and_then(Value::as_object);
                if let Some(clients) = data["clients"].as_object() {
                    for name in ["claude", "codex", "opencode", "gemini"] {
                        if let Some(active) = clients.get(name).and_then(Value::as_bool) {
                            if active {
                                println!("  ✓ {name:<9} connected");
                            } else if let Some(wired) =
                                mismatches.and_then(|m| m.get(name)).and_then(Value::as_str)
                            {
                                println!(
                                    "  ! {name:<9} points to http://{wired} (gateway is on http://{addr})"
                                );
                            } else {
                                println!("  ✗ {name:<9} not connected");
                            }
                        }
                    }
                }
                if mismatches.is_some_and(|m| !m.is_empty()) {
                    println!(
                        "  Hint: re-bind mismatched client(s) to http://{addr} (e.g. `MAGPIE_RUST_LISTEN={addr} magpie-rust claude <provider/model>`) or restart the gateway on their port."
                    );
                }
            }
        }
        Command::Up { listen } => {
            if (!addr.ip().is_loopback() && !share_enabled) || addr.port() == 0 {
                return Err(
                    "up requires a fixed loopback listen address (or enable LAN sharing with `magpie-rust share on --listen 0.0.0.0:8787`)."
                        .into(),
                );
            }
            if let Some(data) = status {
                println!("Already running http://{addr} PID {}", data["pid"]);
                let daemon_ver = resolve_running_daemon_version(&path, Some(&data));
                if is_version_mismatch(daemon_ver.as_deref(), CLI_VERSION) {
                    println!(
                        "⚠ {}",
                        format_version_mismatch_warning(daemon_ver.as_deref(), CLI_VERSION)
                    );
                }
                return Ok(());
            }
            if let Some(info) = rt.block_on(managed_gateway_info(addr, share_enabled)) {
                println!("Already running http://{addr} PID {}", info.pid);
                if info.version_mismatch {
                    println!(
                        "⚠ {}",
                        format_version_mismatch_warning(
                            info.daemon_version.as_deref(),
                            CLI_VERSION
                        )
                    );
                }
                return Ok(());
            }
            if path.exists() {
                if is_running_lock_held(&path) {
                    let detail = managed_listen.map_or_else(
                        || {
                            "existing gateway lease found. Run `magpie-rust down` before restarting with `magpie-rust up`.".to_owned()
                        },
                        |active| {
                            format!(
                                "existing gateway lease found (running on http://{active}). Run `magpie-rust down` before restarting with `magpie-rust up`."
                            )
                        },
                    );
                    return Err(detail.into());
                }
                // Previous gateway died abruptly (e.g. SIGKILL / crash) and released its OS
                // `.running` lock, leaving a stale `.pid` lease behind. Clean it up so `up` recovers.
                let _ = fs::remove_file(&path);
                let _ = fs::remove_file(listen_path(&path));
                let _ = fs::remove_file(version_path(&path));
                let _ = fs::remove_file(path.with_extension("running"));
            }
            let log_path = path.with_extension("log");
            let log = fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&log_path)?;
            let log_start = log.metadata().map(|m| m.len()).unwrap_or(0);
            if let Err(e) = write_lease_file(&listen_path(&path), addr.to_string().as_bytes()) {
                return Err(e.into());
            }
            if let Err(e) = write_lease_file(&version_path(&path), CLI_VERSION.as_bytes()) {
                let _ = fs::remove_file(listen_path(&path));
                return Err(e.into());
            }
            let mut child = Process::new(env::current_exe()?);
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                child.process_group(0);
            }
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                isolate_pipes()?;
                child.creation_flags(0x08000000); // CREATE_NO_WINDOW
            }
            child.arg("serve");
            if let Some(listen_addr) = listen {
                child.arg("--listen").arg(listen_addr.to_string());
            }
            let mut child = match child
                .env(LEASE, &path)
                .stdin(Stdio::null())
                .stdout(log.try_clone()?)
                .stderr(log)
                .spawn()
            {
                Ok(child) => child,
                Err(e) => {
                    let _ = fs::remove_file(listen_path(&path));
                    let _ = fs::remove_file(version_path(&path));
                    return Err(e.into());
                }
            };
            let id = child.id();
            let pid_str = id.to_string();
            let probe_http = reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_millis(200))
                .timeout(Duration::from_millis(500))
                .build()?;
            let require_local = reg_for_share
                .as_ref()
                .is_some_and(|r| r.share.require_key_local);
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            let mut child_exit: Option<ExitStatus> = None;
            let mut saw_healthz_200 = false;
            while std::time::Instant::now() < deadline {
                if let Some(status) = child.try_wait()? {
                    child_exit = Some(status);
                    break;
                }
                let health_ok = rt
                    .block_on(
                        probe_http
                            .get(format!("http://{probe_addr}/healthz"))
                            .send(),
                    )
                    .is_ok_and(|r| r.status() == 200);
                if health_ok {
                    saw_healthz_200 = true;
                    let lease_ready = fs::read_to_string(&path)
                        .ok()
                        .is_some_and(|s| s.trim() == pid_str);
                    if lease_ready && (require_local || inspect().is_some_and(|s| s["pid"] == id)) {
                        println!("Running http://{addr} PID {id}");
                        return Ok(());
                    }
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            let _ = fs::remove_file(&path);
            let _ = fs::remove_file(listen_path(&path));
            let _ = fs::remove_file(version_path(&path));
            if child_exit.is_none() {
                let _ = child.kill();
                let _ = child.wait();
            }
            let detail = format_startup_failure_detail(
                &log_path,
                read_startup_error(&log_path, log_start),
                child_exit,
                probe_addr,
                saw_healthz_200,
            );
            return Err(io::Error::other(detail).into());
        }
        _ => unreachable!(),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        LeaseCheck, check_lease_state, extract_startup_error, format_startup_failure_detail,
        format_version_mismatch_warning, is_version_mismatch,
    };
    use std::{io, net::SocketAddr, path::Path};

    #[test]
    fn extract_startup_error_surfaces_clap_error_instead_of_help_hint() {
        let log = "\nerror: invalid value 'bogus' for '--shared-idempotency'\n  [possible values: true, false, 1, 0, yes, no]\n\nFor more information, try '--help'.\n";
        let extracted = extract_startup_error(log).unwrap();
        assert!(extracted.contains("invalid value 'bogus'"), "{extracted}");
        assert!(extracted.contains("--shared-idempotency"), "{extracted}");
        assert!(!extracted.contains("For more information"), "{extracted}");
    }

    #[test]
    fn extract_startup_error_preserves_runtime_error_and_skips_json() {
        let log = "{\"event\":\"starting\"}\nmagpie-rust: 127.0.0.1:8787 is already in use\n";
        assert_eq!(
            extract_startup_error(log).as_deref(),
            Some("127.0.0.1:8787 is already in use")
        );
    }

    #[test]
    fn check_lease_state_distinguishes_active_released_and_transient_errors() {
        assert_eq!(
            check_lease_state(Ok("12345\n".into()), "12345"),
            LeaseCheck::Active
        );
        assert_eq!(
            check_lease_state(Ok("99999".into()), "12345"),
            LeaseCheck::Released
        );
        assert_eq!(
            check_lease_state(Err(io::Error::from(io::ErrorKind::NotFound)), "12345"),
            LeaseCheck::Released
        );
        assert_eq!(
            check_lease_state(
                Err(io::Error::from(io::ErrorKind::PermissionDenied)),
                "12345"
            ),
            LeaseCheck::TransientError
        );
    }

    #[test]
    fn format_startup_failure_detail_includes_sanitized_cause_when_log_empty() {
        let log_path = Path::new("/tmp/magpie-rust.log");
        let addr: SocketAddr = "127.0.0.1:18787".parse().unwrap();

        let from_log = format_startup_failure_detail(
            log_path,
            Some("127.0.0.1:18787 is already in use".into()),
            None,
            addr,
            false,
        );
        assert_eq!(
            from_log,
            "127.0.0.1:18787 is already in use (log: /tmp/magpie-rust.log)"
        );

        let timeout_detail = format_startup_failure_detail(log_path, None, None, addr, false);
        assert!(
            timeout_detail.contains("gateway failed to start"),
            "{timeout_detail}"
        );
        assert!(
            timeout_detail.contains(
                "timed out waiting for readiness on http://127.0.0.1:18787; healthz_ok=false"
            ),
            "{timeout_detail}"
        );
        assert!(
            timeout_detail.contains("/tmp/magpie-rust.log"),
            "{timeout_detail}"
        );
    }

    #[test]
    fn version_mismatch_handles_missing_same_and_different_versions() {
        assert!(is_version_mismatch(None, "0.12.7"));
        assert!(is_version_mismatch(Some(""), "0.12.7"));
        assert!(!is_version_mismatch(Some("0.12.7"), "0.12.7"));
        assert!(!is_version_mismatch(Some("v0.12.7"), "0.12.7"));
        assert!(is_version_mismatch(Some("0.12.6"), "0.12.7"));

        let old_msg = format_version_mismatch_warning(Some("0.12.6"), "0.12.7");
        assert!(old_msg.contains("v0.12.6") && old_msg.contains("v0.12.7"));
        assert!(old_msg.contains("magpie-rust down && magpie-rust up"));

        let unknown_msg = format_version_mismatch_warning(None, "0.12.7");
        assert!(unknown_msg.contains("unknown (older release)") && unknown_msg.contains("v0.12.7"));
        assert!(unknown_msg.contains("magpie-rust down && magpie-rust up"));
    }
}
