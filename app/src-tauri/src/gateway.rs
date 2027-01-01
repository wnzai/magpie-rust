//! Runs the bundled `magpie-rust` binary: `magpie-rust init` for setup and a child
//! `magpie-rust serve` process the app starts and stops.

use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct GatewayState {
    pub running: bool,
    pub address: Option<String>,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct Gateway {
    child: Mutex<Option<(Child, String)>>,
    last_error: Arc<Mutex<Option<String>>>,
}

/// Finds the `magpie-rust` executable: `$MAGPIE_RUST_BIN`, then next to this app's
/// executable (where Tauri puts the sidecar), then on `PATH`.
pub fn magpie_binary() -> PathBuf {
    if let Some(path) = std::env::var_os("MAGPIE_RUST_BIN").filter(|p| !p.is_empty()) {
        return path.into();
    }
    let name = if cfg!(windows) {
        "magpie-rust.exe"
    } else {
        "magpie-rust"
    };
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        let sidecar = dir.join(name);
        if sidecar.is_file() {
            return sidecar;
        }
    }
    PathBuf::from(name)
}

#[cfg(windows)]
pub(crate) fn command(binary: &Path) -> Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = Command::new(binary);
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

#[cfg(not(windows))]
pub(crate) fn command(binary: &Path) -> Command {
    Command::new(binary)
}

const MAX_EDITOR_STDIN_BYTES: usize = 262_144;

/// Use the CLI's registry lock and validation. Keep new keys out of process
/// arguments and never forward raw sidecar errors or malformed output.
pub fn provider_editor(
    binary: &Path,
    config: &Path,
    request: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    match request.get("action").and_then(serde_json::Value::as_str) {
        Some("create") => return create_provider(binary, config, request),
        Some("import_magpie") => return import_magpie(binary, config, request),
        Some("list") => {
            let Some(obj) = request.as_object() else {
                return Err("providerInvalid".into());
            };
            if obj.keys().any(|k| k != "action") {
                return Err("providerInvalid".into());
            }
        }
        _ => {}
    }
    provider_editor_stdin(binary, config, request)
}

fn provider_editor_stdin(
    binary: &Path,
    config: &Path,
    request: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let body = request.to_string();
    if body.len() > MAX_EDITOR_STDIN_BYTES {
        return Err("providerInvalid".into());
    }
    let mut child = command(binary)
        .env_remove("MAGPIE_RUST_HOME")
        .env("MAGPIE_RUST_CONFIG", config)
        .args(["provider", "editor"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "providerUnavailable")?;
    let write_res = match child.stdin.take() {
        Some(mut input) => input.write_all(body.as_bytes()),
        None => Err(std::io::Error::other("missing stdin")),
    };
    let output = child
        .wait_with_output()
        .map_err(|_| "providerUnavailable")?;
    let write_ok = match write_res {
        Ok(()) => true,
        Err(err) if err.kind() == std::io::ErrorKind::BrokenPipe => true,
        Err(_) => false,
    };
    if !write_ok || !output.status.success() {
        return Err("providerUnavailable".into());
    }
    let response: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|_| "providerUnavailable")?;
    if let Some(error) = response["error"].as_str() {
        return Err(error.to_owned());
    }
    Ok(response)
}

fn preset_defaults(preset: &str) -> Option<(&'static str, &'static str)> {
    match preset {
        "anthropic" => Some(("anthropic", "https://api.anthropic.com")),
        "openai" => Some(("openai-responses", "https://api.openai.com")),
        "gemini" => Some(("openai", "https://generativelanguage.googleapis.com")),
        "openrouter" => Some(("openai", "https://openrouter.ai/api")),
        "deepseek" => Some(("openai", "https://api.deepseek.com")),
        "kimi" => Some(("openai", "https://api.moonshot.cn")),
        "glm" => Some(("openai", "https://open.bigmodel.cn/api/paas")),
        "ollama" => Some(("openai", "http://127.0.0.1:11434")),
        _ => None,
    }
}

fn valid_provider_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('-')
        && !name.contains("..")
        && !matches!(name, "group" | "auto" | "plugin" | "passthrough")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn valid_env_var_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.as_bytes()[0].is_ascii_digit()
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn optional_trimmed_str<'a>(
    obj: &'a serde_json::Map<String, serde_json::Value>,
    key: &str,
) -> Result<Option<&'a str>, String> {
    match obj.get(key) {
        None | Some(serde_json::Value::Null) => Ok(None),
        Some(serde_json::Value::String(s)) => {
            let trimmed = s.trim();
            Ok((!trimmed.is_empty()).then_some(trimmed))
        }
        Some(_) => Err("providerInvalid".to_owned()),
    }
}

/// Validates a `provider_editor { action: "create" }` payload and builds the atomic stdin JSON
/// request for `magpie-rust provider editor`. Inline API keys are NEVER placed in child `argv`
/// and creation runs under a single registry lock and single atomic write.
pub fn build_create_provider_request(
    request: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let obj = request
        .as_object()
        .ok_or_else(|| "providerInvalid".to_owned())?;
    for key in obj.keys() {
        if !matches!(
            key.as_str(),
            "action"
                | "name"
                | "preset"
                | "protocol"
                | "base_url"
                | "api_key"
                | "api_key_env"
                | "models"
        ) {
            return Err("providerInvalid".into());
        }
    }
    let name = match obj.get("name") {
        Some(serde_json::Value::String(s)) => {
            let trimmed = s.trim();
            if valid_provider_name(trimmed) {
                trimmed
            } else {
                return Err("providerInvalid".into());
            }
        }
        _ => return Err("providerInvalid".into()),
    };
    let preset = optional_trimmed_str(obj, "preset")?.filter(|s| *s != "custom");
    let defaults = preset.and_then(preset_defaults);
    if preset.is_some() && defaults.is_none() {
        return Err("providerInvalid".into());
    }
    let protocol = optional_trimmed_str(obj, "protocol")?
        .or_else(|| defaults.map(|(p, _)| p))
        .unwrap_or("openai");
    if !matches!(protocol, "anthropic" | "openai" | "openai-responses") {
        return Err("providerInvalid".into());
    }
    let base_url = optional_trimmed_str(obj, "base_url")?
        .or_else(|| defaults.map(|(_, u)| u))
        .ok_or_else(|| "providerInvalid".to_owned())?;
    if !(base_url.starts_with("https://") || base_url.starts_with("http://"))
        || base_url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
    {
        return Err("providerInvalid".into());
    }
    let api_key = optional_trimmed_str(obj, "api_key")?;
    let api_key_env = optional_trimmed_str(obj, "api_key_env")?;
    if api_key.is_some() && api_key_env.is_some() {
        return Err("providerCredentials".into());
    }
    if let Some(key) = api_key
        && (key.starts_with("env:")
            || key.starts_with('$')
            || !key.bytes().all(|b| b.is_ascii_graphic()))
    {
        return Err("providerCredentials".into());
    }
    if let Some(env_name) = api_key_env
        && !valid_env_var_name(env_name)
    {
        return Err("providerCredentials".into());
    }
    let mut models = Vec::new();
    match obj.get("models") {
        None | Some(serde_json::Value::Null) => {}
        Some(serde_json::Value::Array(arr)) => {
            if arr.len() > 64 {
                return Err("providerInvalid".into());
            }
            for item in arr {
                let m = item
                    .as_str()
                    .map(str::trim)
                    .filter(|s| {
                        !s.is_empty()
                            && s.len() <= 128
                            && !s.starts_with('-')
                            && !s
                                .chars()
                                .any(|c| c.is_control() || c.is_whitespace() || c == ',')
                    })
                    .ok_or_else(|| "providerInvalid".to_owned())?;
                models.push(m.to_owned());
            }
        }
        Some(_) => return Err("providerInvalid".into()),
    }
    let mut payload = serde_json::Map::new();
    payload.insert("action".into(), serde_json::json!("create"));
    payload.insert("name".into(), serde_json::json!(name));
    if let Some(p) = preset {
        payload.insert("preset".into(), serde_json::json!(p));
    }
    payload.insert("protocol".into(), serde_json::json!(protocol));
    payload.insert("base_url".into(), serde_json::json!(base_url));
    if let Some(key) = api_key {
        payload.insert("api_key".into(), serde_json::json!(key));
    }
    if let Some(env_name) = api_key_env {
        payload.insert("api_key_env".into(), serde_json::json!(env_name));
    }
    if !models.is_empty() {
        payload.insert("models".into(), serde_json::json!(models));
    }
    Ok(serde_json::Value::Object(payload))
}

fn create_provider(
    binary: &Path,
    config: &Path,
    request: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let payload = build_create_provider_request(request)?;
    provider_editor_stdin(binary, config, &payload)
}

/// Redacts `magpie-rust import-magpie --json` output so no secrets or host paths cross IPC.
pub fn redact_import_magpie(doc: &serde_json::Value, dry_run: bool) -> serde_json::Value {
    let str_list = |key: &str| -> Vec<String> {
        doc.get(key)
            .and_then(serde_json::Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    let providers: Vec<serde_json::Value> = doc
        .get("providers")
        .and_then(serde_json::Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|p| {
                    serde_json::json!({
                        "name": p.get("name").and_then(serde_json::Value::as_str).unwrap_or(""),
                        "action": p.get("action").and_then(serde_json::Value::as_str).unwrap_or("imported"),
                        "protocol": p.get("protocol").and_then(serde_json::Value::as_str).unwrap_or("openai"),
                        "base_url": p.get("base_url").and_then(serde_json::Value::as_str).unwrap_or(""),
                        "auth": p.get("auth").and_then(serde_json::Value::as_str).unwrap_or("api-key"),
                        "models": p.get("models").and_then(serde_json::Value::as_array).cloned().unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    serde_json::json!({
        "ok": true,
        "dry_run": dry_run,
        "imported": str_list("imported"),
        "overwritten": str_list("overwritten"),
        "skipped": str_list("skipped"),
        "warnings": str_list("warnings"),
        "oauth_logins_found": doc.get("oauth_logins_found").and_then(serde_json::Value::as_u64).unwrap_or(0),
        "oauth_logins_imported": str_list("oauth_logins_imported"),
        "providers": providers,
    })
}

fn import_magpie(
    binary: &Path,
    config: &Path,
    request: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let obj = request
        .as_object()
        .ok_or_else(|| "providerInvalid".to_owned())?;
    for key in obj.keys() {
        if !matches!(key.as_str(), "action" | "dry_run") {
            return Err("providerInvalid".into());
        }
    }
    let dry_run = match obj.get("dry_run") {
        None | Some(serde_json::Value::Null) => true,
        Some(serde_json::Value::Bool(b)) => *b,
        Some(_) => return Err("providerInvalid".into()),
    };
    let mut args = vec!["import-magpie", "--json"];
    if dry_run {
        args.push("--dry-run");
    }
    let output = command(binary)
        .env_remove("MAGPIE_RUST_HOME")
        .env("MAGPIE_RUST_CONFIG", config)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|_| "providerUnavailable".to_owned())?;
    if !output.status.success() {
        let lower = String::from_utf8_lossy(&output.stderr).to_ascii_lowercase();
        if lower.contains("not found")
            || lower.contains("no such file")
            || lower.contains("cannot find")
        {
            return Err("importNotFound".into());
        }
        return Err("providerReadError".into());
    }
    let doc: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|_| "providerReadError".to_owned())?;
    Ok(redact_import_magpie(&doc, dry_run))
}

/// Runs `magpie-rust init`, overwriting earlier files. Returns the config path.
pub fn init(
    binary: &Path,
    config: &Path,
    upstream: &str,
    listen: &str,
    model: &str,
) -> Result<String, String> {
    let output = command(binary)
        .env("MAGPIE_RUST_CONFIG", config)
        .args([
            "init",
            "--force",
            "--upstream",
            upstream,
            "--listen",
            listen,
            "--model",
            model,
        ])
        .output()
        .map_err(|err| format!("cannot run {}: {err}", binary.display()))?;
    if output.status.success() {
        Ok(config.display().to_string())
    } else {
        Err(clean(&String::from_utf8_lossy(&output.stderr)))
    }
}

fn clean(stderr: &str) -> String {
    let text = stderr.trim();
    text.strip_prefix("magpie-rust: ")
        .unwrap_or(text)
        .to_owned()
}

fn probe_external_gateway(config: &Path) -> Option<String> {
    let setup = crate::config::load(config);
    if crate::config::validate_listen(&setup.listen).is_err() {
        return None;
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_millis(350)))
        .proxy(None)
        .build()
        .into();
    let mut response = agent
        .get(format!("http://{}/api/status", setup.listen))
        .call()
        .ok()?;
    let text = response.body_mut().read_to_string().ok()?;
    let data: serde_json::Value = serde_json::from_str(&text).ok()?;
    data.get("upstreams")?.as_array()?;
    data.get("pid")?.as_u64()?;
    Some(setup.listen)
}

impl Gateway {
    pub fn state(&self) -> GatewayState {
        let mut child = self.child.lock().expect("gateway lock poisoned");
        if let Some((process, _)) = child.as_mut()
            && let Ok(Some(status)) = process.try_wait()
        {
            let mut error = self.last_error.lock().expect("error lock poisoned");
            if error.is_none() {
                *error = Some(format!("magpie-rust exited with {status}"));
            }
            *child = None;
        }
        GatewayState {
            running: child.is_some(),
            address: child.as_ref().map(|(_, address)| address.clone()),
            error: self.last_error.lock().expect("error lock poisoned").clone(),
        }
    }

    /// Returns gateway state, also recognizing an already-running loopback `magpie-rust`
    /// instance started via `magpie-rust up` / `magpie-rust setup`.
    pub fn state_with_config(&self, config: &Path) -> GatewayState {
        let local = self.state();
        if local.running {
            return local;
        }
        if let Some(address) = probe_external_gateway(config) {
            return GatewayState {
                running: true,
                address: Some(address),
                error: None,
            };
        }
        local
    }

    /// Starts `magpie-rust serve` with the config file and waits for its
    /// `listening` event (or its startup error) for up to 5 s.
    pub fn start(&self, binary: &Path, config: &Path) -> GatewayState {
        if self.state().running {
            return self.state();
        }
        if let Some(address) = probe_external_gateway(config) {
            *self.last_error.lock().expect("error lock poisoned") = None;
            return GatewayState {
                running: true,
                address: Some(address),
                error: None,
            };
        }
        *self.last_error.lock().expect("error lock poisoned") = None;
        let spawned = command(binary)
            .env("MAGPIE_RUST_CONFIG", config)
            .arg("serve")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn();
        let mut process = match spawned {
            Ok(process) => process,
            Err(err) => {
                *self.last_error.lock().expect("error lock poisoned") =
                    Some(format!("cannot run {}: {err}", binary.display()));
                return self.state();
            }
        };
        let stderr = process.stderr.take().expect("piped stderr");
        let (ready, wait) = mpsc::channel();
        let last_error = Arc::clone(&self.last_error);
        // Read stderr for the whole life of the process so it never blocks on a full pipe.
        std::thread::spawn(move || {
            let mut ready = Some(ready);
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if let Ok(event) = serde_json::from_str::<serde_json::Value>(&line) {
                    if event["event"] == "listening"
                        && let Some(sender) = ready.take()
                    {
                        let _ = sender
                            .send(Ok(event["address"].as_str().unwrap_or_default().to_owned()));
                    }
                } else if let Some(sender) = ready.take() {
                    let _ = sender.send(Err(clean(&line)));
                } else if line.starts_with("magpie-rust: ") {
                    *last_error.lock().expect("error lock poisoned") = Some(clean(&line));
                }
            }
        });
        match wait.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(address)) => {
                *self.child.lock().expect("gateway lock poisoned") = Some((process, address));
            }
            Ok(Err(message)) => {
                let _ = process.kill();
                let _ = process.wait();
                *self.last_error.lock().expect("error lock poisoned") = Some(message);
            }
            Err(_) => {
                let _ = process.kill();
                let _ = process.wait();
                *self.last_error.lock().expect("error lock poisoned") =
                    Some("magpie-rust did not report a listening address within 5 s".into());
            }
        }
        self.state()
    }

    pub fn stop(&self) -> GatewayState {
        if let Some((mut process, _)) = self.child.lock().expect("gateway lock poisoned").take() {
            let _ = process.kill();
            let _ = process.wait();
        }
        *self.last_error.lock().expect("error lock poisoned") = None;
        self.state()
    }

    /// Stops either the Desktop-managed child or a CLI-managed `magpie-rust up` gateway.
    pub fn stop_with_config(&self, binary: &Path, config: &Path) -> GatewayState {
        let had_child = self.child.lock().expect("gateway lock poisoned").is_some();
        let state = self.stop();
        if !had_child && config.with_extension("pid").is_file() {
            let _ = command(binary)
                .env("MAGPIE_RUST_CONFIG", config)
                .arg("down")
                .output();
            return self.state_with_config(config);
        }
        state
    }

    /// Fetches `/api/status` from the running gateway.
    pub fn status(&self) -> Result<Option<serde_json::Value>, String> {
        let Some(address) = self.state().address else {
            return Ok(None);
        };
        Self::fetch_status(&address)
    }

    /// Fetches `/api/status` from either the Desktop-managed or CLI-managed gateway.
    pub fn status_with_config(&self, config: &Path) -> Result<Option<serde_json::Value>, String> {
        let Some(address) = self.state_with_config(config).address else {
            return Ok(None);
        };
        Self::fetch_status(&address)
    }

    /// Fetches `/api/quota` (JSON or CSV) from the running gateway.
    pub fn quota_with_config(
        &self,
        config: &Path,
        window: &str,
        format: &str,
    ) -> Result<Option<String>, String> {
        let Some(address) = self.state_with_config(config).address else {
            return Ok(None);
        };
        let win = match window {
            "today" | "7d" | "30d" | "all" => window,
            _ => "all",
        };
        let fmt = if format.eq_ignore_ascii_case("csv") {
            "csv"
        } else {
            "json"
        };
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(3)))
            .proxy(None)
            .build()
            .into();
        let mut response = agent
            .get(format!(
                "http://{address}/api/quota?window={win}&format={fmt}&offline=true"
            ))
            .call()
            .map_err(|err| format!("quota request failed: {err}"))?;
        response
            .body_mut()
            .read_to_string()
            .map(Some)
            .map_err(|err| format!("bad quota response: {err}"))
    }

    fn fetch_status(address: &str) -> Result<Option<serde_json::Value>, String> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(2)))
            .proxy(None)
            .build()
            .into();
        let mut response = agent
            .get(format!("http://{address}/api/status"))
            .call()
            .map_err(|err| format!("status request failed: {err}"))?;
        let text = response
            .body_mut()
            .read_to_string()
            .map_err(|err| format!("bad status response: {err}"))?;
        serde_json::from_str(&text)
            .map(Some)
            .map_err(|err| format!("bad status response: {err}"))
    }
}

impl Drop for Gateway {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Only expose enumerated sidecar operations to the webview.
pub fn wiring(
    binary: &Path,
    config: &Path,
    home: Option<&Path>,
    action: &str,
    client: &str,
) -> Result<serde_json::Value, String> {
    let mut cmd = command(binary);
    cmd.env("MAGPIE_RUST_CONFIG", config);
    if let Some(home) = home {
        cmd.arg("--home").arg(home);
    }
    match action {
        "connect" | "disconnect"
            if matches!(client, "claude" | "codex" | "opencode" | "gemini" | "all") =>
        {
            cmd.args([action, client, "--json"]);
        }
        "doctor" => {
            cmd.args(["doctor", "--json"]);
        }
        "clients" => {
            cmd.args(["doctor", "--clients-only", "--json"]);
        }
        _ => return Err("invalid client action".into()),
    }
    let output = cmd.output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(clean(&String::from_utf8_lossy(&output.stderr)));
    }
    serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())
}

fn add_routes(cmd: &mut Command, routes: &std::collections::BTreeMap<String, String>) {
    for key in [
        "upstream",
        "anthropic-upstream",
        "openai-upstream",
        "fallback",
    ] {
        if let Some(v) = routes.get(key).filter(|s| !s.trim().is_empty()) {
            cmd.arg(format!("--{key}={}", v.trim()));
        }
    }
}

pub fn diagnose(
    binary: &Path,
    config: &Path,
    routes: &std::collections::BTreeMap<String, String>,
) -> Result<serde_json::Value, String> {
    let mut cmd = command(binary);
    cmd.env("MAGPIE_RUST_CONFIG", config)
        .arg("doctor")
        .arg("--preview")
        .arg("--json");
    add_routes(&mut cmd, routes);
    let output = cmd.output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(clean(&String::from_utf8_lossy(&output.stderr)));
    }
    serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())
}

pub fn configure(
    binary: &Path,
    config: &Path,
    routes: &std::collections::BTreeMap<String, String>,
) -> Result<(), String> {
    if !config.is_file() {
        let setup = crate::config::load(config);
        let upstream = routes
            .get("upstream")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(setup.upstream.as_str());
        if !upstream.is_empty() {
            init(binary, config, upstream, &setup.listen, &setup.model)?;
        }
    }
    let mut cmd = command(binary);
    cmd.env("MAGPIE_RUST_CONFIG", config).arg("configure");
    add_routes(&mut cmd, routes);
    let output = cmd.output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(clean(&String::from_utf8_lossy(&output.stderr)));
    }
    Ok(())
}

/// Checks for stable updates via the bundled sidecar (uses 24 h cache when `!manual`).
pub fn check_update(
    binary: &Path,
    config: &Path,
    manual: bool,
) -> Result<serde_json::Value, String> {
    let mut cmd = command(binary);
    cmd.env("MAGPIE_RUST_CONFIG", config)
        .args(["update", "--json", "--surface", "desktop"]);
    if !manual {
        cmd.arg("--cached");
    }
    let output = cmd.output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(clean(&String::from_utf8_lossy(&output.stderr)));
    }
    serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())
}

/// Persists Desktop update preferences (skip, dismiss, clear-skip, auto on/off).
pub fn set_update_pref(
    binary: &Path,
    config: &Path,
    action: &str,
    version: Option<&str>,
    enabled: Option<bool>,
) -> Result<serde_json::Value, String> {
    let mut cmd = command(binary);
    cmd.env("MAGPIE_RUST_CONFIG", config)
        .args(["update", "--json", "--surface", "desktop"]);
    match action {
        "skip" => {
            let ver = version.ok_or_else(|| "missing version to skip".to_owned())?;
            cmd.args(["--skip", ver]);
        }
        "dismiss" => {
            let ver = version.ok_or_else(|| "missing version to dismiss".to_owned())?;
            cmd.args(["--dismiss", ver]);
        }
        "clear_skip" => {
            cmd.arg("--clear-skip");
        }
        "set_auto" => {
            let on = enabled.ok_or_else(|| "missing auto enabled flag".to_owned())?;
            cmd.args(["--auto", if on { "on" } else { "off" }]);
        }
        _ => return Err("invalid update preference action".into()),
    }
    let output = cmd.output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(clean(&String::from_utf8_lossy(&output.stderr)));
    }
    serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())
}

/// Validates and binds an allowlisted Agent (`claude`/`codex`/`opencode`/`gemini`) to a
/// direct provider/model target, a `group/<name>` routing group, or `passthrough`.
/// Delegates to `magpie-rust <agent> <target>` so the CLI's lossless config writers are reused.
pub fn validate_bind_agent(agent: &str, target: &str) -> Result<(), String> {
    if !matches!(agent, "claude" | "codex" | "opencode" | "gemini") {
        return Err("invalid agent name".into());
    }
    if target.is_empty()
        || target.len() > 160
        || target.starts_with('-')
        || target.contains("..")
        || target.chars().any(char::is_whitespace)
    {
        return Err("invalid agent target".into());
    }
    if target == "passthrough" {
        return Ok(());
    }

    let is_seg1 = |s: &str| {
        !s.is_empty()
            && s != "."
            && !s.starts_with('-')
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    };
    let is_seg2 = |s: &str| {
        !s.is_empty()
            && s != "."
            && !s.starts_with('-')
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
    };
    if let Some(group_name) = target.strip_prefix("group/") {
        if !is_seg1(group_name) {
            return Err("invalid group target".into());
        }
        return Ok(());
    }
    if let Some(id) = target.strip_prefix("plugin/") {
        let (base, slot) = id
            .split_once('@')
            .map_or((id, None), |(base, slot)| (base, Some(slot)));
        let mut parts = base.splitn(3, '/');
        let name = parts.next().unwrap_or_default();
        let provider = parts.next().unwrap_or_default();
        let safe = |s: &str| is_seg1(s) && !matches!(s, "__proto__" | "constructor" | "prototype");
        if agent == "gemini"
            || !safe(name)
            || name.len() > 24
            || name.contains('.')
            || !safe(provider)
            || parts.next().is_none_or(|m| !m.split('/').all(is_seg2))
            || slot.is_some_and(|s| {
                !s.split_once('#')
                    .map_or_else(|| safe(s), |(p, key)| p == provider && safe(key))
            })
        {
            return Err("invalid plugin target".into());
        }
        return Ok(());
    }
    match target.split_once('/') {
        Some((prov, model)) if is_seg1(prov) && model.split('/').all(is_seg2) => Ok(()),
        None if is_seg1(target) => Ok(()),
        _ => Err("invalid agent target".into()),
    }
}

pub fn bind_agent(
    binary: &Path,
    config: &Path,
    home: Option<&Path>,
    agent: &str,
    target: &str,
) -> Result<serde_json::Value, String> {
    validate_bind_agent(agent, target)?;
    let mut cmd = command(binary);
    cmd.env("MAGPIE_RUST_CONFIG", config);
    if let Some(home) = home {
        cmd.arg("--home").arg(home);
    }
    cmd.args([agent, target]);
    let output = cmd.output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(clean(&String::from_utf8_lossy(&output.stderr)));
    }
    Ok(serde_json::json!({ "ok": true, "agent": agent, "target": target }))
}

/// Validates and opens an official Magpie-Rust GitHub Release page in the OS browser.
pub fn open_release_url(url: &str) -> Result<(), String> {
    const PREFIX: &str = "https://github.com/wnzai/magpie-rust/releases";
    if !url.starts_with(PREFIX) || url.contains(char::is_whitespace) {
        return Err("refusing to open non-official release URL".into());
    }
    #[cfg(target_os = "macos")]
    let status = Command::new("open").arg(url).status();
    #[cfg(windows)]
    let status = command(Path::new("cmd"))
        .args(["/c", "start", "", url])
        .status();
    #[cfg(all(unix, not(target_os = "macos")))]
    let status = Command::new("xdg-open").arg(url).status();
    match status {
        Ok(s) if s.success() => Ok(()),
        Ok(s) => Err(format!("could not open browser (exit {s})")),
        Err(e) => Err(format!("could not open browser: {e}")),
    }
}

#[cfg(test)]
mod bind_agent_tests {
    use super::{build_create_provider_request, redact_import_magpie, validate_bind_agent};
    use serde_json::json;

    #[test]
    fn validates_create_provider_presets_and_builds_atomic_stdin_payload() {
        let secret = "sk-test-never-in-argv-999";
        let payload = build_create_provider_request(&json!({
            "action": "create",
            "preset": "deepseek",
            "name": "deepseek",
            "api_key": secret,
            "models": ["deepseek-v4"]
        }))
        .unwrap();
        assert_eq!(payload["action"], "create");
        assert_eq!(payload["name"], "deepseek");
        assert_eq!(payload["protocol"], "openai");
        assert_eq!(payload["base_url"], "https://api.deepseek.com");
        assert_eq!(payload["api_key"], secret);
        assert_eq!(payload["models"], json!(["deepseek-v4"]));

        let env_payload = build_create_provider_request(&json!({
            "action": "create",
            "preset": "openai",
            "name": "openai",
            "api_key_env": "OPENAI_API_KEY"
        }))
        .unwrap();
        assert!(env_payload.get("api_key").is_none());
        assert_eq!(env_payload["api_key_env"], "OPENAI_API_KEY");

        assert!(
            build_create_provider_request(&json!({
                "action": "create",
                "name": "--evil",
                "preset": "openai"
            }))
            .is_err()
        );
        assert!(
            build_create_provider_request(&json!({
                "action": "create",
                "name": "bad",
                "base_url": "file:///etc/passwd"
            }))
            .is_err()
        );
        assert!(
            build_create_provider_request(&json!({
                "action": "create",
                "name": "both-keys",
                "preset": "openai",
                "api_key": "sk-1",
                "api_key_env": "OPENAI_API_KEY"
            }))
            .is_err()
        );
        assert!(
            build_create_provider_request(&json!({
                "action": "create",
                "name": "env-in-inline",
                "preset": "openai",
                "api_key": "env:OPENAI_API_KEY"
            }))
            .is_err()
        );
        // Reject wrong JSON types and >64 models instead of silently dropping/truncating.
        assert_eq!(
            build_create_provider_request(&json!({
                "action": "create",
                "name": "bad-key-type",
                "preset": "openai",
                "api_key": 123
            }))
            .unwrap_err(),
            "providerInvalid"
        );
        assert_eq!(
            build_create_provider_request(&json!({
                "action": "create",
                "name": "bad-env-type",
                "preset": "openai",
                "api_key_env": true
            }))
            .unwrap_err(),
            "providerInvalid"
        );
        assert_eq!(
            build_create_provider_request(&json!({
                "action": "create",
                "name": "bad-models-type",
                "preset": "openai",
                "models": "gpt-5.5"
            }))
            .unwrap_err(),
            "providerInvalid"
        );
        assert_eq!(
            build_create_provider_request(&json!({
                "action": "create",
                "name": "bad-models-item",
                "preset": "openai",
                "models": ["gpt-5.5", 42]
            }))
            .unwrap_err(),
            "providerInvalid"
        );
        let too_many: Vec<String> = (0..65).map(|i| format!("model-{i}")).collect();
        assert_eq!(
            build_create_provider_request(&json!({
                "action": "create",
                "name": "too-many-models",
                "preset": "openai",
                "models": too_many
            }))
            .unwrap_err(),
            "providerInvalid"
        );
        assert_eq!(
            build_create_provider_request(&json!({
                "action": "create",
                "name": "unknown-field",
                "preset": "openai",
                "extra": "nope"
            }))
            .unwrap_err(),
            "providerInvalid"
        );
    }

    #[test]
    fn redacts_import_magpie_payload() {
        let redacted = redact_import_magpie(
            &json!({
                "imported": ["anthropic"],
                "overwritten": [],
                "skipped": [],
                "warnings": [],
                "oauth_logins_found": 1,
                "oauth_logins_imported": ["codex"],
                "providers": [{
                    "name": "anthropic",
                    "action": "imported",
                    "protocol": "anthropic",
                    "base_url": "https://api.anthropic.com",
                    "auth": "api-key",
                    "models": ["claude-opus-5-5"],
                    "api_key": "sk-SECRET-NEVER-PASS"
                }]
            }),
            true,
        );
        let serialized = redacted.to_string();
        assert!(!serialized.contains("sk-SECRET-NEVER-PASS"));
        assert_eq!(redacted["dry_run"], true);
        assert_eq!(redacted["providers"][0]["name"], "anthropic");
    }

    #[test]
    fn validates_agent_allowlist_and_target_patterns() {
        for agent in ["claude", "codex", "opencode", "gemini"] {
            assert!(validate_bind_agent(agent, "group/opus-pool").is_ok());
            assert!(validate_bind_agent(agent, "openai/gpt-5.5").is_ok());
            assert!(validate_bind_agent(agent, "anthropic/claude-opus-5-5").is_ok());
            assert!(validate_bind_agent(agent, "ollama/qwen3:32b").is_ok());
            assert!(validate_bind_agent(agent, "deepseek").is_ok());
            assert!(validate_bind_agent(agent, "passthrough").is_ok());
        }
        assert!(validate_bind_agent("cursor", "group/opus-pool").is_err());
        assert!(validate_bind_agent("../claude", "group/opus-pool").is_err());
        assert!(validate_bind_agent("claude", "--help").is_err());
        assert!(validate_bind_agent("claude", "group/../evil").is_err());
        assert!(validate_bind_agent("claude", "group/a/b").is_err());
        assert!(validate_bind_agent("claude", "openai/gpt 5").is_err());
        assert!(validate_bind_agent("claude", "").is_err());
    }
}
