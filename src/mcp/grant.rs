//! Private renewal state beside mcp.json. The approved registry and the caller's
//! environment remain the sources of service identity and initial authorization.
use super::{Result, config::Target};
use reqwest::header::HeaderValue;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::Read,
    path::PathBuf,
    time::Duration,
};

const STORAGE: &str = "cannot safely access MCP OAuth credentials";
const LIMIT: usize = 128 * 1024;

#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Grant {
    pub access_token: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
}

impl Grant {
    pub fn header(&self) -> Result<HeaderValue> {
        if self.access_token.is_empty() || self.refresh_token.as_ref().is_some_and(String::is_empty)
        {
            return Err(STORAGE);
        }
        let mut value = HeaderValue::from_str(&format!("Bearer {}", self.access_token))
            .map_err(|_| "invalid MCP OAuth access token")?;
        value.set_sensitive(true);
        Ok(value)
    }
}

pub(super) struct Store {
    file: PathBuf,
    seed: String,
}

impl Store {
    pub fn new(target: &Target, key: &str) -> Result<Self> {
        let seed = std::env::var(key).map_err(|_| "missing MCP OAuth refresh token")?;
        if seed.is_empty() {
            return Err("empty MCP OAuth refresh token");
        }
        // Bind to the endpoint, issuer, client and environment references. A new
        // externally supplied grant gets a new namespace even with identical env names.
        let mut hash = Sha256::new();
        hash.update(serde_json::to_vec(target).map_err(|_| STORAGE)?);
        hash.update([0]);
        hash.update(seed.as_bytes());
        let file = crate::paths::config_path()
            .ok_or(STORAGE)?
            .with_file_name(format!("mcp-oauth-{:x}.json", hash.finalize()));
        Ok(Self { file, seed })
    }

    pub async fn lease(&self) -> Result<File> {
        let path = self.file.clone();
        let file = tokio::task::spawn_blocking(move || {
            let key = path.file_name().and_then(|s| s.to_str()).ok_or(STORAGE)?;
            crate::registry::open_renewal_lock(&path, key).map_err(|_| STORAGE)
        })
        .await
        .map_err(|_| STORAGE)??;
        loop {
            match fs2::FileExt::try_lock_exclusive(&file) {
                Ok(()) => return Ok(file),
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.raw_os_error() == fs2::lock_contended_error().raw_os_error() =>
                {
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
                Err(_) => return Err(STORAGE),
            }
        }
    }

    pub fn read(&self) -> Result<Option<Grant>> {
        match self.file.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Ok(meta) if meta.is_file() => {}
            _ => return Err(STORAGE),
        }
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let file = options.open(&self.file).map_err(|_| STORAGE)?;
        let meta = file.metadata().map_err(|_| STORAGE)?;
        if !meta.is_file() || meta.len() > LIMIT as u64 {
            return Err(STORAGE);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            // SAFETY: geteuid takes no arguments or pointers.
            if meta.uid() != unsafe { libc::geteuid() }
                || meta.mode() & 0o077 != 0
                || meta.nlink() != 1
            {
                return Err(STORAGE);
            }
        }
        let mut bytes = Vec::new();
        file.take((LIMIT + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|_| STORAGE)?;
        if bytes.len() > LIMIT {
            return Err(STORAGE);
        }
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| STORAGE)
    }

    // The original refresh grant belongs to the external environment. Only
    // persist a replacement when the provider has actually rotated it.
    pub fn next(&self, access: &str, refresh: &str) -> Grant {
        Grant {
            access_token: access.to_owned(),
            refresh_token: (refresh != self.seed).then(|| refresh.to_owned()),
        }
    }

    pub fn refresh<'a>(&'a self, current: Option<&'a Grant>) -> &'a str {
        current
            .and_then(|grant| grant.refresh_token.as_deref())
            .unwrap_or(&self.seed)
    }

    // Called with the service lease held. Do not merge stale network results
    // into a concurrently replaced grant or rewrite the approved MCP registry.
    pub fn save(&self, before: Option<&Grant>, next: &Grant) -> Result<()> {
        let bytes = serde_json::to_vec(next).map_err(|_| STORAGE)?;
        if bytes.len() > LIMIT || self.read()?.as_ref() != before {
            return Err(STORAGE);
        }
        crate::paths::write_atomic(&self.file, &bytes, before.is_none(), Some(0o600))
            .map_err(|_| STORAGE)
    }
}
