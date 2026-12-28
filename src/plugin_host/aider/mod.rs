//! A static adapter for a reviewed version of the original Aider package.
//! Never interpret agent JavaScript or accept configuration paths from a package.
mod yaml;
use super::{source, state_path};
use crate::paths;
use clap::{Args, Subcommand};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::{ErrorKind, Read},
    net::SocketAddr,
    path::{Path, PathBuf},
};

const PIN: &str = "0aa0a4a494f34d02cf8039fa44555beb099ccf1cdaae4e3193510d5e6d21ca69";
const INSTALL: &str =
    "install the reviewed package with magpie-rust plugin add @magpie-community/agent-aider@0.1.1";
const IO: &str = "cannot safely access the Aider configuration or recovery record";
const LIMIT: u64 = 512 * 1024;
const KEY: &str = "magpie-rust-local";

#[derive(Subcommand)]
pub(crate) enum Agent {
    /// Use the static adapter for @magpie-community/agent-aider 0.1.1.
    #[command(subcommand)]
    Aider(Action),
}

#[derive(Subcommand)]
pub(crate) enum Action {
    /// Check the installed digest and show the intended changes without writing.
    Preview(Target),
    /// Apply the reviewed settings to the home configuration.
    Connect(Target),
    /// Check the local binding without launching Aider or contacting a provider.
    Status,
    /// Restore managed settings, even after the package has been removed.
    Disconnect,
}

#[derive(Args)]
pub(crate) struct Target {
    /// Gateway model, e.g. demo/alpha.
    #[arg(long)]
    model: String,
    /// Loopback gateway, e.g. 127.0.0.1:8787.
    #[arg(long)]
    listen: Option<SocketAddr>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Recovery {
    original: Option<String>,
    applied: String,
}

fn read(path: &Path, limit: u64, private: bool) -> Result<Option<String>, String> {
    let meta = match path.symlink_metadata() {
        Ok(m) => m,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        _ => return Err(IO.into()),
    };
    if !meta.is_file() || meta.len() > limit {
        return Err(IO.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1
            || meta.uid() != unsafe { libc::geteuid() }
            || (private && meta.mode() & 0o077 != 0)
        {
            return Err(IO.into());
        }
    }
    #[cfg(not(unix))]
    let _ = private;
    let mut data = String::new();
    fs::File::open(path)
        .map_err(|_| IO)?
        .take(limit + 1)
        .read_to_string(&mut data)
        .map_err(|_| IO)?;
    if data.len() as u64 > limit {
        return Err(IO.into());
    }
    Ok(Some(data))
}

pub(super) fn supported(report: &Value) -> bool {
    report["review_only"] == true
        && report["sha256"] == PIN
        && report["review_files"]["agent"] == "./aider.agent.js"
}

fn verify() -> Result<(), String> {
    let store = state_path()?.with_file_name("plugin-packages");
    if !store.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        return Err(INSTALL.into());
    }
    let report = source::inspect_report(&store.join(PIN), false).map_err(|_| INSTALL)?;
    if !supported(&report) {
        return Err(INSTALL.into());
    }
    Ok(())
}

// Keep state keyed to the client home, even if XDG_CONFIG_HOME later changes.
fn lock(home: &Path) -> Result<fs::File, String> {
    let path = home.join(".magpie-rust-aider.lock");
    let mut options = fs::OpenOptions::new();
    options.create(true).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    if path.symlink_metadata().is_ok_and(|m| !m.is_file()) {
        return Err(IO.into());
    }
    let file = options.open(path).map_err(|_| IO)?;
    fs2::FileExt::lock_exclusive(&file).map_err(|_| IO)?;
    Ok(file)
}

fn write_config(path: &Path, before: &Option<String>, after: Option<&str>) -> Result<(), String> {
    if read(path, LIMIT, false)? != *before {
        return Err("Aider settings changed during the operation; retry".into());
    }
    match after {
        Some(data) => paths::write_atomic(path, data.as_bytes(), before.is_none(), Some(0o600)),
        None => fs::remove_file(path),
    }
    .map_err(|_| "could not update Aider settings".into())
}

fn execute(action: Action, home: &Path) -> Result<Value, String> {
    if !home.is_absolute() || !home.is_dir() {
        return Err("expected an existing absolute home directory".into());
    }
    if let Action::Preview(t) | Action::Connect(t) = &action {
        verify()?;
        if !super::super::qualified(&t.model) {
            return Err("expected a provider/model name".into());
        }
        if crate::registry::load()
            .map_err(|_| "cannot read the gateway registry")?
            .share
            .require_key_local
            || std::env::var("MAGPIE_RUST_REQUIRE_KEY_LOCAL")
                .is_ok_and(|s| !matches!(crate::parse_bool_flag(&s), Ok(false)))
        {
            return Err(
                "this adapter requires a loopback gateway without mandatory caller keys".into(),
            );
        }
    }
    apply(action, home)
}

fn apply(action: Action, home: &Path) -> Result<Value, String> {
    let path = home.join(".aider.conf.yml");
    let backup = home.join(".magpie-rust-aider.restore.json");
    let preview = matches!(action, Action::Preview(_));
    let _lock = matches!(action, Action::Connect(_) | Action::Disconnect)
        .then(|| lock(home))
        .transpose()?;
    let current = read(&path, LIMIT, false)?;
    let saved = read(&backup, LIMIT * 14, true)?
        .map(|text| serde_json::from_str::<Recovery>(&text).map_err(|_| IO))
        .transpose()?;
    let text = current.as_deref().unwrap_or_default();
    match action {
        Action::Status => {
            let state = match saved {
                None => "unmanaged",
                Some(ref r) if current == r.original => "restore_pending",
                Some(ref r)
                    if yaml::restore(
                        r.original.as_deref().unwrap_or_default(),
                        &r.applied,
                        text,
                    )
                    .is_ok() =>
                {
                    "configured"
                }
                Some(_) => "conflict",
            };
            Ok(json!({"state":state,"agent":"aider"}))
        }
        Action::Disconnect => {
            let Some(r) = saved else {
                return Ok(json!({"state":"unmanaged"}));
            };
            if current != r.original {
                let restored =
                    yaml::restore(r.original.as_deref().unwrap_or_default(), &r.applied, text)?;
                let after = if restored.is_empty() && r.original.is_none() {
                    None
                } else {
                    Some(restored.as_str())
                };
                write_config(&path, &current, after)?;
            }
            fs::remove_file(backup).map_err(
                |_| "settings restored; run disconnect again to remove the recovery record",
            )?;
            Ok(json!({"state":"disconnected","restart":"Restart Aider"}))
        }
        Action::Preview(target) | Action::Connect(target) => {
            let addr = if let Some(explicit) = target.listen {
                explicit
            } else {
                let configured = std::env::var("MAGPIE_RUST_LISTEN")
                    .unwrap_or_else(|_| "127.0.0.1:8787".into())
                    .parse()
                    .map_err(|_| "invalid MAGPIE_RUST_LISTEN")?;
                crate::clients::resolve_listen(None, configured, true)?
            };
            if !addr.ip().is_loopback() || addr.port() == 0 {
                return Err("Aider requires a loopback gateway with a nonzero port".into());
            }
            let base = format!("http://{addr}/v1");
            let model = format!("openai/{}", target.model);
            let applied = yaml::edit(text, &model, &base, KEY)?;
            // Refuse any edit we cannot reverse before touching the home file.
            if yaml::restore(text, &applied, &applied)? != text {
                return Err("Aider settings cannot be restored exactly".into());
            }
            if applied.len() as u64 > LIMIT {
                return Err(IO.into());
            }
            if let Some(r) = saved {
                if applied != text
                    || yaml::restore(r.original.as_deref().unwrap_or_default(), &r.applied, text)
                        .is_err()
                {
                    return Err("Aider already has a binding; disconnect before changing it".into());
                }
                return Ok(json!({"state":"configured","changed":false}));
            }
            if applied == text {
                return Err(
                    "equivalent settings already exist outside Magpie-Rust; refusing to claim them"
                        .into(),
                );
            }
            if !preview {
                let r = Recovery {
                    original: current.clone(),
                    applied,
                };
                let data = serde_json::to_vec(&r).map_err(|_| IO)?;
                paths::write_atomic(&backup, &data, true, Some(0o600)).map_err(|_| IO)?;
                if let Err(e) = write_config(&path, &current, Some(&r.applied)) {
                    fs::remove_file(backup)
                        .map_err(|_| "write failed; run disconnect to recover")?;
                    return Err(e);
                }
            }
            Ok(
                json!({"state":if preview{"preview"}else{"configured"},"model":model,"openai-api-base":base,"openai-api-key":"[redacted]","show-model-warnings":false,"restart":"Restart Aider after connecting"}),
            )
        }
    }
}

pub(crate) fn run(Agent::Aider(action): Agent, home: Option<PathBuf>) -> Result<(), String> {
    let home = home.or_else(std::env::home_dir).ok_or("set --home")?;
    let report = execute(action, &home)?;
    println!("{report}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn target() -> Target {
        Target {
            model: "demo/alpha".into(),
            listen: Some("127.0.0.1:9876".parse().unwrap()),
        }
    }
    #[test]
    fn preview_connect_repeat_and_remove() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let path = h.join(".aider.conf.yml");
        let run = |a| apply(a, h).unwrap();
        assert_eq!(run(Action::Preview(target()))["state"], "preview");
        assert_eq!(fs::read_dir(h).unwrap().count(), 0);
        assert_eq!(run(Action::Connect(target()))["state"], "configured");
        let first = fs::read(&path).unwrap();
        assert_eq!(run(Action::Connect(target()))["changed"], false);
        assert_eq!(first, fs::read(&path).unwrap());
        assert_eq!(run(Action::Status)["state"], "configured");
        assert_eq!(run(Action::Disconnect)["state"], "disconnected");
        assert!(!path.exists());
        assert_eq!(run(Action::Disconnect)["state"], "unmanaged");
    }
    #[test]
    fn unrelated_changes_survive_but_managed_drift_stops_restore() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        let path = h.join(".aider.conf.yml");
        let backup = h.join(".magpie-rust-aider.restore.json");
        let input = "# user\nopenai-api-key: FAKE_ORIGINAL\npretty: false\n";
        fs::write(&path, input).unwrap();
        let preview = apply(Action::Preview(target()), h).unwrap();
        assert!(!preview.to_string().contains("FAKE_ORIGINAL"));
        assert_eq!(fs::read_to_string(&path).unwrap(), input);
        apply(Action::Connect(target()), h).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(fs::metadata(&backup).unwrap().mode() & 0o777, 0o600);
        }
        let wired = fs::read_to_string(&path).unwrap();
        let drift = wired.replace(KEY, "FAKE_HAND_EDIT");
        assert_ne!(wired, drift);
        fs::write(&path, &drift).unwrap();
        assert_eq!(apply(Action::Status, h).unwrap()["state"], "conflict");
        assert!(apply(Action::Disconnect, h).is_err());
        assert!(backup.is_file());
        assert_eq!(fs::read_to_string(&path).unwrap(), drift);
        fs::write(&path, format!("{wired}auto-commits: false\n")).unwrap();
        apply(Action::Disconnect, h).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!("{input}auto-commits: false\n")
        );
        assert!(!backup.exists());
    }
    #[test]
    fn refuses_nonlocal_routes_and_preserves_unowned_settings() {
        let h = tempfile::tempdir().unwrap();
        let path = h.path().join(".aider.conf.yml");
        fs::write(&path, "pretty: true\n").unwrap();
        for addr in ["127.0.0.1:0", "192.0.2.2:80"] {
            let mut arg = target();
            arg.listen = Some(addr.parse().unwrap());
            assert!(apply(Action::Connect(arg), h.path()).is_err());
        }
        assert!(apply(Action::Disconnect, h.path()).is_ok());
        assert_eq!(fs::read_to_string(path).unwrap(), "pretty: true\n");
    }
}
