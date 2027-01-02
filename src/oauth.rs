//! Pure-Rust OAuth subscription credential storage, CLI import, JWT inspection,
//! and lock-serialized automatic token refresh (zero browser runtime dependencies).
//!
//! Security & privacy invariants:
//! - Credentials live only inside `magpie.json` (written atomically with mode `0600`).
//! - `access_token`, `refresh_token`, `id_token`, `account_id`, emails, and org
//!   domains are NEVER printed to stdout, stderr, logs, `/api/status`, or `--json`.
//! - Concurrent refreshes for the same grant share a flight and file lease
//!   with double-checked locking so only a single token refresh request is issued.

use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use axum::http::HeaderValue;
use clap::{Args, Subcommand, ValueEnum};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    registry::{self, AuthMode, Protocol, Provider},
    upstream_url,
};

pub const CODEX_DEFAULT_BASE_URL: &str = "https://chatgpt.com/backend-api/codex";
pub const CODEX_DEFAULT_TOKEN_URL: &str = "https://auth.openai.com/oauth/token";
pub const CODEX_DEFAULT_CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";

pub const CLAUDE_DEFAULT_BASE_URL: &str = "https://api.anthropic.com";
pub const CLAUDE_DEFAULT_TOKEN_URL: &str = "https://console.anthropic.com/v1/oauth/token";
pub const CLAUDE_OAUTH_BETA_HEADER: &str = "oauth-2025-04-20";

pub const GEMINI_DEFAULT_BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta/openai";
pub const GEMINI_DEFAULT_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";

/// Proactive refresh window before JWT expiry (seconds).
pub const REFRESH_LEEWAY_SECS: u64 = 120;

pub const REFRESH_TIMEOUT: Duration = Duration::from_secs(15);

/// Maximum bytes accepted from an OAuth token refresh endpoint (256 KiB).
/// Prevents unbounded memory allocation or >1 MiB body DoS on refresh.
pub const MAX_REFRESH_RESPONSE_BYTES: usize = 256 * 1024;

/// Maximum bytes read when importing a local CLI OAuth credential JSON file (4 MiB).
pub const MAX_CREDENTIAL_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// Credential-scoped backoff after a permanent OAuth refresh rejection (`invalid_grant`,
/// `401`, `403`, etc.) so hybrid failover does not re-hammer a dead token endpoint on
/// every sequential request. Cleared immediately on `auth import` or `force` refresh.
const PERMANENT_REFRESH_BACKOFF: Duration = Duration::from_secs(30);

/// Cover requests already routed when a failed flight ends, before the
/// gateway can cool the subscription. Manual refresh still bypasses backoff.
const TRANSIENT_REFRESH_BACKOFF: Duration = Duration::from_secs(1);

/// Grace window right after a successful refresh so short-lived or clock-skewed tokens
/// (`expires_in < REFRESH_LEEWAY_SECS`) do not trigger a tight proactive refresh loop.
const RECENT_REFRESH_GRACE: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum OAuthProviderKind {
    Codex,
    Claude,
    Gemini,
}

impl OAuthProviderKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Gemini => "gemini",
        }
    }

    pub fn default_provider_name(self) -> &'static str {
        match self {
            Self::Codex => "codex-oauth",
            Self::Claude => "claude-oauth",
            Self::Gemini => "gemini-oauth",
        }
    }

    pub fn default_protocol(self) -> Protocol {
        match self {
            Self::Codex => Protocol::OpenaiResponses,
            Self::Claude => Protocol::Anthropic,
            Self::Gemini => Protocol::Openai,
        }
    }

    pub fn default_base_url(self) -> &'static str {
        match self {
            Self::Codex => CODEX_DEFAULT_BASE_URL,
            Self::Claude => CLAUDE_DEFAULT_BASE_URL,
            Self::Gemini => GEMINI_DEFAULT_BASE_URL,
        }
    }

    pub fn default_token_url(self) -> &'static str {
        match self {
            Self::Codex => CODEX_DEFAULT_TOKEN_URL,
            Self::Claude => CLAUDE_DEFAULT_TOKEN_URL,
            Self::Gemini => GEMINI_DEFAULT_TOKEN_URL,
        }
    }

    pub fn default_models(self) -> Vec<String> {
        match self {
            Self::Codex => vec![
                "gpt-5.6-luna".to_owned(),
                "gpt-6-luna".to_owned(),
                "gpt-5.3-codex".to_owned(),
                "gpt-5.2-codex".to_owned(),
                "gpt-5.1-codex-max".to_owned(),
                "gpt-5.1-codex".to_owned(),
                "gpt-5.1-codex-mini".to_owned(),
                "gpt-5.2".to_owned(),
            ],
            Self::Claude => vec![
                "claude-opus-4-6".to_owned(),
                "claude-sonnet-4-6".to_owned(),
                "claude-haiku-4-5".to_owned(),
            ],
            Self::Gemini => vec!["gemini-2.5-pro".to_owned(), "gemini-2.5-flash".to_owned()],
        }
    }

    pub fn relogin_hint(self) -> &'static str {
        match self {
            Self::Codex => "Run `codex login` and then `magpie-rust auth import codex`.",
            Self::Claude => {
                "Run `claude` to sign in again and then `magpie-rust auth import claude`."
            }
            Self::Gemini => {
                "Run `gemini` to sign in again and then `magpie-rust auth import gemini`."
            }
        }
    }
}

/// Persisted OAuth subscription credentials on a `Provider` (stored inside 0600 `magpie.json`).
/// Never serialized into public views, logs, or status responses.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OAuthConfig {
    pub provider: OAuthProviderKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub access_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_unix_s: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    /// Redacted canonical import source (`codex`, `claude`, `gemini`, `magpie`).
    /// Never stores local filesystem paths, usernames, or emails.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import_source: Option<String>,
    /// Preserves unknown/unrelated JSON fields on `providers.<name>.oauth` across refreshes.
    /// Never included in `public_json()` or logs.
    #[serde(flatten, default, skip_serializing_if = "BTreeMap::is_empty")]
    pub extra: BTreeMap<String, Value>,
}

impl OAuthConfig {
    // An account (especially a team workspace) can have independent logins.
    // Only share rotations within the same OAuth client and refresh grant.
    // The digest changes on rotation. Waiters re-read under the old lease
    // and must acquire the new lease before exchanging the next generation.
    pub(crate) fn refresh_owner(&self, name: &str) -> String {
        use sha2::{Digest, Sha256};
        let Some(token) = self
            .refresh_token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return format!("manual:{name}");
        };
        let mut digest = Sha256::new();
        for field in [
            self.provider.as_str(),
            self.effective_token_url(),
            self.effective_client_id().unwrap_or_default(),
            self.client_secret.as_deref().unwrap_or_default(),
            token,
        ] {
            digest.update((field.len() as u64).to_be_bytes());
            digest.update(field.as_bytes());
        }
        format!("grant:{:x}", digest.finalize())
    }

    fn apply_rotation(&mut self, updated: &Self) {
        self.access_token.clone_from(&updated.access_token);
        self.refresh_token.clone_from(&updated.refresh_token);
        self.expires_at_unix_s = updated.expires_at_unix_s;
        if updated.id_token.is_some() {
            self.id_token.clone_from(&updated.id_token);
        }
        if updated.account_id.is_some() {
            self.account_id.clone_from(&updated.account_id);
        }
        if updated.plan.is_some() {
            self.plan.clone_from(&updated.plan);
        }
    }

    pub fn has_credentials(&self) -> bool {
        self.access_token
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
            || self
                .refresh_token
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
    }

    pub fn has_refresh_token(&self) -> bool {
        self.refresh_token
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
    }

    pub fn effective_access_token(&self) -> Option<&str> {
        self.access_token
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    pub fn effective_account_id(&self) -> Option<String> {
        if let Some(id) = self
            .account_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(id.to_owned());
        }
        self.access_token
            .as_deref()
            .and_then(extract_jwt_chatgpt_account_id)
            .or_else(|| {
                self.id_token
                    .as_deref()
                    .and_then(extract_jwt_chatgpt_account_id)
            })
    }

    pub fn effective_token_url(&self) -> &str {
        self.token_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.provider.default_token_url())
    }

    pub fn effective_client_id(&self) -> Option<&str> {
        self.client_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or(match self.provider {
                OAuthProviderKind::Codex => Some(CODEX_DEFAULT_CLIENT_ID),
                OAuthProviderKind::Claude | OAuthProviderKind::Gemini => None,
            })
    }

    pub fn effective_expires_at(&self) -> Option<u64> {
        self.expires_at_unix_s
            .or_else(|| self.access_token.as_deref().and_then(extract_jwt_exp))
    }

    /// Signed seconds remaining until expiry (negative when already expired).
    pub fn expires_in_seconds(&self, now_s: u64) -> Option<i64> {
        let exp = self.effective_expires_at()?;
        let exp_i = i64::try_from(exp).unwrap_or(i64::MAX);
        let now_i = i64::try_from(now_s).unwrap_or(i64::MAX);
        Some(exp_i.saturating_sub(now_i))
    }

    pub fn is_expired(&self, now_s: u64) -> bool {
        self.effective_expires_at().is_some_and(|exp| now_s >= exp)
    }

    pub fn needs_refresh(&self, now_s: u64) -> bool {
        if !self.has_refresh_token() {
            return false;
        }
        if self.effective_access_token().is_none() {
            return true;
        }
        self.effective_expires_at()
            .is_some_and(|exp| now_s.saturating_add(REFRESH_LEEWAY_SECS) >= exp)
    }

    pub fn status_label(&self, now_s: u64) -> &'static str {
        if !self.has_credentials() {
            "missing"
        } else if self.effective_access_token().is_none() {
            "refresh_required"
        } else if self.is_expired(now_s) {
            "expired"
        } else if self.needs_refresh(now_s) {
            "expiring_soon"
        } else {
            "valid"
        }
    }

    /// Strictly redacted public JSON metadata (ZERO tokens, ZERO account_id, ZERO emails).
    pub fn public_json(&self) -> Value {
        self.public_json_at(now_unix_s())
    }

    pub fn public_json_at(&self, now_s: u64) -> Value {
        let exp = self.effective_expires_at();
        let expires_in = self.expires_in_seconds(now_s);
        let source = sanitize_import_source(self.import_source.as_deref());
        json!({
            "provider": self.provider.as_str(),
            "configured": self.has_credentials(),
            "status": self.status_label(now_s),
            "has_access_token": self.effective_access_token().is_some(),
            "has_refresh_token": self.has_refresh_token(),
            "account_id_configured": self.effective_account_id().is_some(),
            "expires_at_unix_s": exp,
            "expires_in_seconds": expires_in,
            "expired": self.is_expired(now_s),
            "plan": self.plan,
            "import_source": source,
        })
    }
}

pub fn sanitize_import_source(raw: Option<&str>) -> Option<String> {
    match raw?.trim().to_ascii_lowercase().as_str() {
        "codex" => Some("codex".to_owned()),
        "claude" => Some("claude".to_owned()),
        "gemini" => Some("gemini".to_owned()),
        "magpie" => Some("magpie".to_owned()),
        _ => None,
    }
}

pub fn now_unix_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Pure-Rust Base64URL decoder (RFC 4648 §5, with or without `=` padding).
pub fn base64url_decode(input: &str) -> Option<Vec<u8>> {
    let bytes = input.trim().as_bytes();
    let mut vals = Vec::with_capacity(bytes.len());
    for &b in bytes {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        };
        vals.push(v);
    }
    let mut out = Vec::with_capacity((vals.len() * 3) / 4);
    let mut i = 0;
    while i + 4 <= vals.len() {
        let n = ((vals[i] as u32) << 18)
            | ((vals[i + 1] as u32) << 12)
            | ((vals[i + 2] as u32) << 6)
            | (vals[i + 3] as u32);
        out.push(((n >> 16) & 0xff) as u8);
        out.push(((n >> 8) & 0xff) as u8);
        out.push((n & 0xff) as u8);
        i += 4;
    }
    let rem = vals.len() - i;
    if rem == 1 {
        return None;
    } else if rem == 2 {
        let n = ((vals[i] as u32) << 18) | ((vals[i + 1] as u32) << 12);
        out.push(((n >> 16) & 0xff) as u8);
    } else if rem == 3 {
        let n =
            ((vals[i] as u32) << 18) | ((vals[i + 1] as u32) << 12) | ((vals[i + 2] as u32) << 6);
        out.push(((n >> 16) & 0xff) as u8);
        out.push(((n >> 8) & 0xff) as u8);
    }
    Some(out)
}

/// Decodes the payload JSON of a JWT without verifying signature (metadata extraction only).
pub fn decode_jwt_payload(jwt: &str) -> Option<Value> {
    let mut parts = jwt.trim().split('.');
    let _header = parts.next()?;
    let payload = parts.next()?;
    let _sig = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let decoded = base64url_decode(payload)?;
    serde_json::from_slice(&decoded).ok()
}

pub fn extract_jwt_exp(jwt: &str) -> Option<u64> {
    decode_jwt_payload(jwt)?
        .get("exp")
        .and_then(parse_epoch_secs)
}

pub fn extract_jwt_chatgpt_account_id(jwt: &str) -> Option<String> {
    let payload = decode_jwt_payload(jwt)?;
    payload
        .get("https://api.openai.com/auth")
        .and_then(|v| v.get("chatgpt_account_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn sanitize_plan_label(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim().to_ascii_lowercase();
    if s.is_empty()
        || s.len() > 24
        || s.contains('@')
        || s.contains('.')
        || !s
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b' '))
    {
        return None;
    }
    Some(s)
}

pub fn extract_jwt_plan(jwt: &str) -> Option<String> {
    let payload = decode_jwt_payload(jwt)?;
    let raw = payload
        .get("https://api.openai.com/auth")
        .and_then(|v| v.get("chatgpt_plan_type"))
        .and_then(Value::as_str);
    sanitize_plan_label(raw)
}

fn normalize_epoch_secs(raw: u64) -> u64 {
    // Millisecond timestamps (e.g. Claude `expiresAt`, Gemini `expiry_date`) > 10^11.
    if raw > 100_000_000_000 {
        raw / 1000
    } else {
        raw
    }
}

fn parse_positive_number(val: &Value) -> Option<u64> {
    match val {
        Value::Number(n) => {
            if let Some(u) = n.as_u64() {
                (u > 0).then_some(u)
            } else if let Some(f) = n.as_f64() {
                if f.is_finite() && f >= 1.0 && f <= (u64::MAX as f64) {
                    Some(f.trunc() as u64)
                } else {
                    None
                }
            } else {
                None
            }
        }
        Value::String(s) => {
            let trimmed = s.trim();
            if let Ok(u) = trimmed.parse::<u64>() {
                (u > 0).then_some(u)
            } else if let Ok(f) = trimmed.parse::<f64>() {
                if f.is_finite() && f >= 1.0 && f <= (u64::MAX as f64) {
                    Some(f.trunc() as u64)
                } else {
                    None
                }
            } else {
                None
            }
        }
        _ => None,
    }
}

fn parse_epoch_secs(val: &Value) -> Option<u64> {
    parse_positive_number(val).map(normalize_epoch_secs)
}

fn parse_duration_secs(val: &Value) -> Option<u64> {
    parse_positive_number(val)
}

fn non_empty_str<'a>(obj: &'a serde_json::Map<String, Value>, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| {
        obj.get(*k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    })
}

fn normalize_codex_base_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().trim_end_matches('/');
    let stripped = trimmed.strip_suffix("/responses").unwrap_or(trimmed);
    let url = upstream_url(stripped)?;
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

fn validate_token_url(raw: &str) -> Result<String, String> {
    let url = Url::parse(raw.trim()).map_err(|e| format!("invalid OAuth token URL: {e}"))?;
    let is_https = url.scheme() == "https";
    let is_local_http = url.scheme() == "http"
        && url.host_str().is_some_and(|h| {
            let clean = h.trim_start_matches('[').trim_end_matches(']');
            clean.eq_ignore_ascii_case("localhost")
                || clean
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
        });
    if !is_https && !is_local_http {
        return Err("OAuth token URL must use https:// (or loopback http:// in tests)".into());
    }
    Ok(url.as_str().to_owned())
}

/// Parses OpenAI Codex CLI `~/.codex/auth.json` into an `OAuthConfig`.
pub fn parse_codex_auth_value(root: &Value) -> Result<OAuthConfig, String> {
    let obj = root
        .as_object()
        .ok_or_else(|| "invalid Codex auth.json: expected JSON object".to_owned())?;
    let tokens = obj.get("tokens").and_then(Value::as_object).unwrap_or(obj);

    let access_token = non_empty_str(tokens, &["access_token", "accessToken"]).map(str::to_owned);
    let refresh_token =
        non_empty_str(tokens, &["refresh_token", "refreshToken"]).map(str::to_owned);
    let id_token = non_empty_str(tokens, &["id_token", "idToken"]).map(str::to_owned);
    if access_token.is_none() && refresh_token.is_none() {
        return Err(
            "Codex auth.json contains neither access_token nor refresh_token (run `codex login` first)"
                .into(),
        );
    }

    let account_id = non_empty_str(tokens, &["account_id", "accountId"])
        .map(str::to_owned)
        .or_else(|| {
            access_token
                .as_deref()
                .and_then(extract_jwt_chatgpt_account_id)
        })
        .or_else(|| id_token.as_deref().and_then(extract_jwt_chatgpt_account_id));

    let prov = tokens
        .get("oauth_provenance")
        .and_then(Value::as_object)
        .or_else(|| obj.get("oauth_provenance").and_then(Value::as_object));
    let client_id = prov
        .and_then(|p| non_empty_str(p, &["client_id", "clientId"]))
        .or_else(|| non_empty_str(tokens, &["client_id", "clientId"]))
        .map(str::to_owned)
        .or_else(|| Some(CODEX_DEFAULT_CLIENT_ID.to_owned()));

    let token_url = prov
        .and_then(|p| non_empty_str(p, &["issuer"]))
        .and_then(|issuer| {
            let candidate = format!("{}/oauth/token", issuer.trim_end_matches('/'));
            validate_token_url(&candidate).ok()
        })
        .unwrap_or_else(|| CODEX_DEFAULT_TOKEN_URL.to_owned());

    let expires_at_unix_s = tokens
        .get("expires_at")
        .or_else(|| tokens.get("expiresAt"))
        .and_then(parse_epoch_secs)
        .or_else(|| access_token.as_deref().and_then(extract_jwt_exp));

    let plan = access_token
        .as_deref()
        .and_then(extract_jwt_plan)
        .or_else(|| id_token.as_deref().and_then(extract_jwt_plan));

    Ok(OAuthConfig {
        provider: OAuthProviderKind::Codex,
        access_token,
        refresh_token,
        id_token,
        account_id,
        client_id,
        client_secret: None,
        token_url: Some(token_url),
        expires_at_unix_s,
        plan,
        import_source: Some("codex".to_owned()),
        extra: BTreeMap::new(),
    })
}

/// Parses Claude Code `~/.claude/.credentials.json` into an `OAuthConfig`.
pub fn parse_claude_credentials_value(root: &Value) -> Result<OAuthConfig, String> {
    let obj = root
        .as_object()
        .ok_or_else(|| "invalid Claude credentials JSON: expected JSON object".to_owned())?;
    let creds = obj
        .get("claudeAiOauth")
        .or_else(|| obj.get("claude_ai_oauth"))
        .or_else(|| obj.get("oauth"))
        .and_then(Value::as_object)
        .unwrap_or(obj);

    let access_token = non_empty_str(creds, &["accessToken", "access_token"]).map(str::to_owned);
    let refresh_token = non_empty_str(creds, &["refreshToken", "refresh_token"]).map(str::to_owned);
    if access_token.is_none() && refresh_token.is_none() {
        return Err("Claude credentials file contains neither accessToken nor refreshToken".into());
    }

    let expires_at_unix_s = creds
        .get("expiresAt")
        .or_else(|| creds.get("expires_at"))
        .and_then(parse_epoch_secs)
        .or_else(|| access_token.as_deref().and_then(extract_jwt_exp));

    let client_id = non_empty_str(creds, &["clientId", "client_id"]).map(str::to_owned);
    let plan = sanitize_plan_label(non_empty_str(
        creds,
        &["subscriptionType", "subscription_type", "plan"],
    ));

    Ok(OAuthConfig {
        provider: OAuthProviderKind::Claude,
        access_token,
        refresh_token,
        id_token: None,
        account_id: None,
        client_id,
        client_secret: None,
        token_url: Some(CLAUDE_DEFAULT_TOKEN_URL.to_owned()),
        expires_at_unix_s,
        plan,
        import_source: Some("claude".to_owned()),
        extra: BTreeMap::new(),
    })
}

/// Parses Gemini CLI `~/.gemini/oauth_creds.json` into an `OAuthConfig`.
pub fn parse_gemini_oauth_value(root: &Value) -> Result<OAuthConfig, String> {
    let obj = root
        .as_object()
        .ok_or_else(|| "invalid Gemini oauth_creds.json: expected JSON object".to_owned())?;
    let creds = obj
        .get("credentials")
        .or_else(|| obj.get("tokens"))
        .and_then(Value::as_object)
        .unwrap_or(obj);

    let access_token = non_empty_str(creds, &["access_token", "accessToken"]).map(str::to_owned);
    let refresh_token = non_empty_str(creds, &["refresh_token", "refreshToken"]).map(str::to_owned);
    let id_token = non_empty_str(creds, &["id_token", "idToken"]).map(str::to_owned);
    if access_token.is_none() && refresh_token.is_none() {
        return Err(
            "Gemini oauth_creds.json contains neither access_token nor refresh_token".into(),
        );
    }

    let expires_at_unix_s = creds
        .get("expiry_date")
        .or_else(|| creds.get("expiryDate"))
        .or_else(|| creds.get("expires_at"))
        .or_else(|| creds.get("expiresAt"))
        .and_then(parse_epoch_secs)
        .or_else(|| access_token.as_deref().and_then(extract_jwt_exp));

    let client_id = non_empty_str(creds, &["client_id", "clientId"]).map(str::to_owned);
    let client_secret = non_empty_str(creds, &["client_secret", "clientSecret"]).map(str::to_owned);

    Ok(OAuthConfig {
        provider: OAuthProviderKind::Gemini,
        access_token,
        refresh_token,
        id_token,
        account_id: None,
        client_id,
        client_secret,
        token_url: Some(GEMINI_DEFAULT_TOKEN_URL.to_owned()),
        expires_at_unix_s,
        plan: None,
        import_source: Some("gemini".to_owned()),
        extra: BTreeMap::new(),
    })
}

/// Builds a `Provider` from an `OAuthConfig` with safe defaults.
pub fn provider_from_oauth(
    name: String,
    mut oauth: OAuthConfig,
    base_url_override: Option<&str>,
    token_url_override: Option<&str>,
) -> Result<Provider, String> {
    registry::validate_name("provider", &name)?;
    if let Some(tok_url) = token_url_override {
        oauth.token_url = Some(validate_token_url(tok_url)?);
    }
    let kind = oauth.provider;
    let base_url = match base_url_override {
        Some(raw) if kind == OAuthProviderKind::Codex => normalize_codex_base_url(raw)?,
        Some(raw) => upstream_url(raw)?.as_str().trim_end_matches('/').to_owned(),
        None => kind.default_base_url().to_owned(),
    };
    Ok(Provider {
        name,
        protocol: kind.default_protocol(),
        base_url,
        auth: AuthMode::Oauth,
        api_key: None,
        api_keys: Vec::new(),
        api_key_env: None,
        oauth: Some(oauth),
        model_caps: Default::default(),
        models: kind.default_models(),
        priority: 50,
        weight: 1,
        enabled: true,
        quota_limit: None,
        quota_reset: None,
        magpie_user_agent: false,
        user_agent: None,
        quota_groups: Vec::new(),
        privacy: crate::registry::ProviderPrivacy::Inherit,
    })
}

/// Parses original Magpie `~/.config/magpie/logins.json` into OAuth `Provider`s.
///
/// Privacy invariant: provider names are ALWAYS synthesized as `<kind>-oauth` /
/// `<kind>-oauth-<N>` and NEVER derived from `id` or `user` (which often hold
/// email addresses or company domains).
pub fn parse_magpie_logins(text: &str) -> Result<(Vec<Provider>, Vec<String>), String> {
    let root: Value =
        serde_json::from_str(text).map_err(|e| format!("invalid logins.json: {e}"))?;
    let list = match &root {
        Value::Array(arr) => arr.as_slice(),
        Value::Object(map) => map
            .get("logins")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .ok_or_else(|| {
                "logins.json must be an array or an object with a 'logins' array".to_owned()
            })?,
        _ => {
            return Err("logins.json must be an array or an object with a 'logins' array".into());
        }
    };

    let mut providers = Vec::new();
    let mut warnings = Vec::new();
    let mut kind_counts: HashMap<OAuthProviderKind, usize> = HashMap::new();

    for (idx, item) in list.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            warnings.push(format!("login entry #{}: skipped non-object", idx + 1));
            continue;
        };
        let auth_val = obj.get("auth").unwrap_or(item);
        let agent_hint =
            non_empty_str(obj, &["agent", "provider", "type"]).map(str::to_ascii_lowercase);
        let kind = match agent_hint.as_deref() {
            Some("codex" | "openai" | "chatgpt") => OAuthProviderKind::Codex,
            Some("claude" | "anthropic" | "claude-code") => OAuthProviderKind::Claude,
            Some("gemini" | "google" | "gemini-cli") => OAuthProviderKind::Gemini,
            Some(other) => {
                warnings.push(format!(
                    "login entry #{}: unsupported agent '{other}' skipped",
                    idx + 1
                ));
                continue;
            }
            None => {
                if auth_val.get("claudeAiOauth").is_some()
                    || auth_val.get("claude_ai_oauth").is_some()
                {
                    OAuthProviderKind::Claude
                } else if auth_val.get("expiry_date").is_some() {
                    OAuthProviderKind::Gemini
                } else {
                    OAuthProviderKind::Codex
                }
            }
        };

        let mut oauth = match kind {
            OAuthProviderKind::Codex => match parse_codex_auth_value(auth_val) {
                Ok(cfg) => cfg,
                Err(err) => {
                    warnings.push(format!("login entry #{} skipped: {err}", idx + 1));
                    continue;
                }
            },
            OAuthProviderKind::Claude => match parse_claude_credentials_value(auth_val) {
                Ok(cfg) => cfg,
                Err(err) => {
                    warnings.push(format!("login entry #{} skipped: {err}", idx + 1));
                    continue;
                }
            },
            OAuthProviderKind::Gemini => match parse_gemini_oauth_value(auth_val) {
                Ok(cfg) => cfg,
                Err(err) => {
                    warnings.push(format!("login entry #{} skipped: {err}", idx + 1));
                    continue;
                }
            },
        };

        if oauth.plan.is_none() {
            oauth.plan = sanitize_plan_label(non_empty_str(obj, &["plan"]));
        }
        oauth.import_source = Some("magpie".to_owned());

        let count = kind_counts.entry(kind).or_insert(0);
        *count += 1;
        let name = if *count == 1 {
            kind.default_provider_name().to_owned()
        } else {
            format!("{}-{}", kind.default_provider_name(), *count)
        };
        let provider = provider_from_oauth(name, oauth, None, None)?;
        providers.push(provider);
    }

    Ok((providers, warnings))
}

fn resolve_home_dir(home: Option<&Path>) -> Option<PathBuf> {
    if let Some(h) = home {
        return Some(h.to_path_buf());
    }
    std::env::var_os("HOME")
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|s| !s.is_empty()))
        .map(PathBuf::from)
}

pub fn default_credential_path(source: AuthImportSource, home: Option<&Path>) -> Option<PathBuf> {
    let base = resolve_home_dir(home)?;
    match source {
        AuthImportSource::Codex => Some(base.join(".codex").join("auth.json")),
        AuthImportSource::Claude => Some(base.join(".claude").join(".credentials.json")),
        AuthImportSource::Gemini => Some(base.join(".gemini").join("oauth_creds.json")),
        AuthImportSource::Magpie => {
            if home.is_some() {
                return Some(base.join(".config").join("magpie").join("logins.json"));
            }
            std::env::var_os("XDG_CONFIG_HOME")
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .or_else(|| Some(base.join(".config")))
                .map(|cfg| cfg.join("magpie").join("logins.json"))
        }
    }
}

/// Adapts a `/v1/responses` JSON payload for ChatGPT's `/backend-api/codex/responses` endpoint.
///
/// ChatGPT's Codex backend requires:
/// - `store: false`
/// - `stream: true`
/// - non-empty `instructions` string
/// - `input` as an array of items (string inputs are normalized to a user message item)
/// - no `max_output_tokens`, `max_tokens`, `temperature`, or `top_p` fields
///
/// Returns `(adapted_bytes, client_wanted_stream)`.
pub fn adapt_codex_responses_body(body: &[u8]) -> Option<(Vec<u8>, bool)> {
    let mut doc: Value = serde_json::from_slice(body).ok()?;
    let obj = doc.as_object_mut()?;
    let client_streaming = obj.get("stream").and_then(Value::as_bool).unwrap_or(false);

    obj.insert("store".to_owned(), Value::Bool(false));
    obj.insert("stream".to_owned(), Value::Bool(true));

    for unsupported in [
        "max_output_tokens",
        "max_tokens",
        "temperature",
        "top_p",
        "previous_response_id",
        "conversation",
    ] {
        obj.remove(unsupported);
    }

    // Normalize string `input` to standard Responses message item array.
    let mut extracted_system = Vec::new();
    if let Some(input_val) = obj.get_mut("input") {
        match input_val {
            Value::String(text) => {
                let content = std::mem::take(text);
                *input_val = json!([{
                    "type": "message",
                    "role": "user",
                    "content": [{"type": "input_text", "text": content}]
                }]);
            }
            Value::Array(items) => {
                // Move top-level system messages into `instructions` if needed, and normalize string content.
                let mut filtered = Vec::with_capacity(items.len());
                for mut item in std::mem::take(items) {
                    if let Some(map) = item.as_object_mut() {
                        let role = map.get("role").and_then(Value::as_str).unwrap_or_default();
                        if role == "system" {
                            if let Some(s) = map.get("content").and_then(Value::as_str) {
                                if !s.trim().is_empty() {
                                    extracted_system.push(s.to_owned());
                                }
                                continue;
                            }
                            if let Some(arr) = map.get("content").and_then(Value::as_array) {
                                let joined: Vec<&str> = arr
                                    .iter()
                                    .filter_map(|part| part.get("text").and_then(Value::as_str))
                                    .collect();
                                if !joined.is_empty() {
                                    extracted_system.push(joined.join("\n"));
                                }
                                continue;
                            }
                        }
                        if let Some(content_str) = map
                            .get("content")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                        {
                            let content_type = if role == "assistant" {
                                "output_text"
                            } else {
                                "input_text"
                            };
                            map.insert(
                                "content".to_owned(),
                                json!([{"type": content_type, "text": content_str}]),
                            );
                        }
                    }
                    filtered.push(item);
                }
                *items = filtered;
            }
            _ => {}
        }
    }

    let existing_instructions = obj
        .get("instructions")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let final_instructions = match (existing_instructions, extracted_system.is_empty()) {
        (Some(inst), true) => inst,
        (Some(inst), false) => format!("{inst}\n\n{}", extracted_system.join("\n\n")),
        (None, false) => extracted_system.join("\n\n"),
        (None, true) => "You are a helpful assistant.".to_owned(),
    };
    obj.insert("instructions".to_owned(), Value::String(final_instructions));

    serde_json::to_vec(&doc).ok().map(|b| (b, client_streaming))
}

/// Extracts the final Responses JSON object from a raw Responses SSE byte buffer.
///
/// Requires an explicit terminal Responses SSE event (`response.completed`,
/// `response.incomplete`, or `response.failed`); truncated streams without a
/// terminal event return `None` instead of fabricating `"completed"`.
pub fn extract_completed_response_from_sse(raw: &[u8]) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(raw).ok()?;
    let normalized = text.replace("\r\n", "\n");
    let mut completed: Option<Value> = None;

    for block in normalized.split("\n\n") {
        let mut data_lines = Vec::new();
        for line in block.lines() {
            if let Some(rest) = line.strip_prefix("data:") {
                data_lines.push(rest.strip_prefix(' ').unwrap_or(rest));
            }
        }
        if data_lines.is_empty() {
            continue;
        }
        let payload = data_lines.join("\n");
        let trimmed = payload.trim();
        if trimmed.is_empty() || trimmed == "[DONE]" {
            continue;
        }
        let Ok(ev) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        if matches!(
            ev["type"].as_str(),
            Some("response.completed" | "response.incomplete" | "response.failed")
        ) && ev["response"].is_object()
        {
            completed = Some(ev["response"].clone());
        }
    }

    completed.and_then(|final_resp| serde_json::to_vec(&final_resp).ok())
}

// ---------- Concurrent-safe Pure-Rust OAuth Token Refresh Manager ----------

/// Per-provider OAuth refresh telemetry (strictly redacted: no tokens, no raw bodies).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OAuthRefreshHealth {
    pub success_count: u64,
    pub failure_count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_refresh_unix_ms: Option<u128>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_refresh_ok: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_http_status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error_code: Option<String>,
}

impl OAuthRefreshHealth {
    pub fn state_label(&self, cfg: &OAuthConfig, now_s: u64) -> &'static str {
        if !cfg.has_credentials() {
            return "missing";
        }
        if self.last_refresh_ok == Some(false) {
            if !cfg.has_refresh_token()
                || matches!(self.last_http_status, Some(401 | 403))
                || matches!(
                    self.last_error_code.as_deref(),
                    Some(
                        "invalid_grant"
                            | "invalid_token"
                            | "expired_token"
                            | "revoked_token"
                            | "unauthorized_client"
                            | "invalid_client"
                            | "access_denied"
                            | "no_refresh_token"
                            | "http_400"
                            | "http_401"
                            | "http_403"
                    )
                )
            {
                return "relogin_required";
            }
            return "degraded";
        }
        if cfg.is_expired(now_s) && !cfg.has_refresh_token() {
            return "relogin_required";
        }
        if cfg.is_expired(now_s) || cfg.needs_refresh(now_s) {
            return "expiring_soon";
        }
        if self.success_count > 0 {
            return "healthy";
        }
        if cfg.has_refresh_token() {
            "ready"
        } else {
            "manual"
        }
    }

    pub fn to_json(&self, cfg: &OAuthConfig, now_s: u64) -> Value {
        json!({
            "state": self.state_label(cfg, now_s),
            "success_count": self.success_count,
            "failure_count": self.failure_count,
            "last_refresh_unix_ms": self.last_refresh_unix_ms,
            "last_refresh_ok": self.last_refresh_ok,
            "last_error_code": self.last_error_code,
        })
    }
}

fn is_permanent_error_code(http_status: Option<u16>, code: Option<&str>) -> bool {
    matches!(http_status, Some(401 | 403))
        || matches!(
            code,
            Some(
                "invalid_grant"
                    | "invalid_token"
                    | "expired_token"
                    | "revoked_token"
                    | "unauthorized_client"
                    | "invalid_client"
                    | "access_denied"
                    | "no_refresh_token"
                    | "http_400"
                    | "http_401"
                    | "http_403"
            )
        )
}

fn is_permanent_refresh_error(err: &str) -> bool {
    let status = parse_refresh_http_status(err);
    let code = classify_refresh_error_code(err);
    is_permanent_error_code(status, Some(code.as_str()))
}

fn parse_refresh_http_status(err: &str) -> Option<u16> {
    let rest = err.split("OAuth token refresh rejected (HTTP ").nth(1)?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse::<u16>().ok()
}

fn classify_refresh_error_code(err: &str) -> String {
    if err.contains("no refresh_token") {
        return "no_refresh_token".to_owned();
    }
    if err.contains("exceeded maximum allowed size") {
        return "response_too_large".to_owned();
    }
    if err.contains("invalid JSON")
        || err.contains("missing access_token")
        || err.contains("malformed access_token")
        || err.contains("non-object JSON")
    {
        return "invalid_response".to_owned();
    }
    if err.contains("network/timeout") {
        return "timeout".to_owned();
    }
    if err.contains("could not be read") {
        return "read_error".to_owned();
    }
    if let Some(rest) = err.split("OAuth token refresh rejected (HTTP ").nth(1) {
        if let Some((_, after_paren)) = rest.split_once('(')
            && let Some((code, _)) = after_paren.split_once(')')
            && !code.is_empty()
            && code.len() <= 40
            && code
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return code.to_owned();
        }
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if !digits.is_empty() {
            return format!("http_{digits}");
        }
    }
    "refresh_failed".to_owned()
}

fn scrub_oauth_secrets(mut msg: String, cfg: &OAuthConfig) -> String {
    for secret in [
        cfg.access_token.as_deref(),
        cfg.refresh_token.as_deref(),
        cfg.id_token.as_deref(),
        cfg.client_secret.as_deref(),
        cfg.account_id.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        let s = secret.trim();
        if s.len() >= 4 && msg.contains(s) {
            msg = msg.replace(s, "[REDACTED]");
        }
    }
    msg
}

fn sanitize_oauth_error_code(raw: &str, cfg: &OAuthConfig) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 40
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if [
        "sk-", "rt-", "ya29", "eyj", "acct-", "ghp_", "gho_", "bearer",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix))
    {
        return None;
    }
    for secret in [
        cfg.access_token.as_deref(),
        cfg.refresh_token.as_deref(),
        cfg.id_token.as_deref(),
        cfg.client_secret.as_deref(),
        cfg.account_id.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        let s = secret.trim();
        if s.len() >= 4 && (trimmed.contains(s) || s.contains(trimmed)) {
            return None;
        }
    }
    Some(trimmed.to_owned())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CredentialSig {
    provider: OAuthProviderKind,
    account_id: Option<String>,
    expires_at: Option<u64>,
    id_token: Option<String>,
    client_secret: Option<String>,
    access_token: Option<String>,
    refresh_token: Option<String>,
    token_url: Option<String>,
    client_id: Option<String>,
}

impl CredentialSig {
    fn from_cfg(cfg: &OAuthConfig) -> Self {
        Self {
            provider: cfg.provider,
            account_id: cfg.account_id.clone(),
            expires_at: cfg.expires_at_unix_s,
            id_token: cfg.id_token.clone(),
            client_secret: cfg.client_secret.clone(),
            access_token: cfg.access_token.clone(),
            refresh_token: cfg.refresh_token.clone(),
            token_url: cfg.token_url.clone(),
            client_id: cfg.client_id.clone(),
        }
    }

    fn matches(&self, cfg: &OAuthConfig) -> bool {
        self.provider == cfg.provider
            && self.account_id == cfg.account_id
            && self.expires_at == cfg.expires_at_unix_s
            && self.id_token == cfg.id_token
            && self.client_secret == cfg.client_secret
            && self.access_token == cfg.access_token
            && self.refresh_token == cfg.refresh_token
            && self.token_url == cfg.token_url
            && self.client_id == cfg.client_id
    }
}

/// Immutable, precomputed hot-path snapshot of an OAuth provider's credentials.
/// Avoids per-request string clones, JWT decoding, and `HeaderValue` parsing.
#[derive(Debug, Clone)]
pub struct CachedOAuthEntry {
    pub config: OAuthConfig,
    pub effective_expires_at: Option<u64>,
    pub auth_header: Option<HeaderValue>,
    pub account_id_header: Option<HeaderValue>,
    refreshed_at: Option<Instant>,
    current_sig: CredentialSig,
    persisted_registry_sig: CredentialSig,
    known_registry_sigs: Vec<CredentialSig>,
}

impl CachedOAuthEntry {
    pub fn from_config(config: OAuthConfig) -> Self {
        let sig = CredentialSig::from_cfg(&config);
        Self::build(config, None, sig.clone(), vec![sig])
    }

    fn from_refreshed(
        config: OAuthConfig,
        prev_entry: &CachedOAuthEntry,
        refreshed_from: &OAuthConfig,
    ) -> Self {
        let mut known = prev_entry.known_registry_sigs.clone();
        let from_sig = CredentialSig::from_cfg(refreshed_from);
        if !known.contains(&from_sig) {
            if known.len() >= 4 {
                known.remove(0);
            }
            known.push(from_sig);
        }
        let new_sig = CredentialSig::from_cfg(&config);
        if !known.contains(&new_sig) {
            if known.len() >= 4 {
                known.remove(0);
            }
            known.push(new_sig);
        }
        Self::build(
            config,
            Some(Instant::now()),
            prev_entry.persisted_registry_sig.clone(),
            known,
        )
    }

    fn with_persisted_registry_sig(&self, persisted_registry_sig: CredentialSig) -> Self {
        let mut next = self.clone();
        if next.persisted_registry_sig != persisted_registry_sig
            && !next
                .known_registry_sigs
                .contains(&next.persisted_registry_sig)
        {
            if next.known_registry_sigs.len() >= 4 {
                next.known_registry_sigs.remove(0);
            }
            next.known_registry_sigs
                .push(next.persisted_registry_sig.clone());
        }
        next.persisted_registry_sig = persisted_registry_sig;
        next
    }

    fn build(
        config: OAuthConfig,
        refreshed_at: Option<Instant>,
        persisted_registry_sig: CredentialSig,
        known_registry_sigs: Vec<CredentialSig>,
    ) -> Self {
        let effective_expires_at = config.effective_expires_at();
        let auth_header = config
            .effective_access_token()
            .and_then(|tok| HeaderValue::from_str(&format!("Bearer {tok}")).ok());
        let account_id_header = if config.provider == OAuthProviderKind::Codex {
            config
                .effective_account_id()
                .and_then(|id| HeaderValue::from_str(&id).ok())
        } else {
            None
        };
        let current_sig = CredentialSig::from_cfg(&config);
        Self {
            config,
            effective_expires_at,
            auth_header,
            account_id_header,
            refreshed_at,
            current_sig,
            persisted_registry_sig,
            known_registry_sigs,
        }
    }

    fn matches_or_supersedes(&self, from_registry: &OAuthConfig) -> bool {
        self.current_sig.matches(from_registry)
            || self.persisted_registry_sig.matches(from_registry)
            || self
                .known_registry_sigs
                .iter()
                .any(|sig| sig.matches(from_registry))
    }

    pub fn is_expired(&self, now_s: u64) -> bool {
        self.effective_expires_at.is_some_and(|exp| now_s >= exp)
    }

    pub fn needs_proactive_refresh(&self, now_s: u64) -> bool {
        if !self.config.has_refresh_token() {
            return false;
        }
        if self.config.effective_access_token().is_none() {
            return true;
        }
        if self
            .refreshed_at
            .is_some_and(|t| t.elapsed() < RECENT_REFRESH_GRACE)
            && !self.is_expired(now_s)
        {
            return false;
        }
        self.effective_expires_at
            .is_some_and(|exp| now_s.saturating_add(REFRESH_LEEWAY_SECS) >= exp)
    }
}

type RefreshOutcome = Result<(), String>;

struct InFlightRefresh {
    rx: tokio::sync::watch::Receiver<Option<RefreshOutcome>>,
}

struct InFlightGuard<'a> {
    map: &'a Mutex<HashMap<String, Arc<InFlightRefresh>>>,
    owner: String,
    slot: Arc<InFlightRefresh>,
    disarmed: bool,
}

impl<'a> InFlightGuard<'a> {
    fn new(
        map: &'a Mutex<HashMap<String, Arc<InFlightRefresh>>>,
        owner: String,
        slot: Arc<InFlightRefresh>,
    ) -> Self {
        Self {
            map,
            owner,
            slot,
            disarmed: false,
        }
    }

    fn finish(mut self) {
        self.remove_slot();
        self.disarmed = true;
    }

    fn remove_slot(&self) {
        let mut guard = self.map.lock().expect("oauth in_flight poisoned");
        if guard
            .get(&self.owner)
            .is_some_and(|existing| Arc::ptr_eq(existing, &self.slot))
        {
            guard.remove(&self.owner);
        }
    }
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        if !self.disarmed {
            self.remove_slot();
        }
    }
}

struct RefreshFailureBackoff {
    error: String,
    until: Instant,
}

/// Manages hot-path cached OAuth credentials, refresh health telemetry, and
/// true singleflight coalesced token refreshes (coalescing both successes and failures).
pub struct OAuthManager {
    cache: RwLock<HashMap<String, Arc<CachedOAuthEntry>>>,
    in_flight: Mutex<HashMap<String, Arc<InFlightRefresh>>>,
    failure_backoff: Mutex<HashMap<String, RefreshFailureBackoff>>,
    health: Mutex<HashMap<String, OAuthRefreshHealth>>,
    registry_path: Option<PathBuf>,
}

impl OAuthManager {
    pub fn new(registry_path: Option<PathBuf>) -> Self {
        Self {
            cache: RwLock::new(HashMap::new()),
            in_flight: Mutex::new(HashMap::new()),
            failure_backoff: Mutex::new(HashMap::new()),
            health: Mutex::new(HashMap::new()),
            registry_path,
        }
    }

    /// Hot-path OAuth lookup: shared read lock + `Arc::clone` with zero allocations,
    /// zero JWT decoding, and zero `HeaderValue` parsing once cached.
    /// Automatically detects external `magpie.json` re-imports and resets stale failure state.
    pub fn current_entry(
        &self,
        provider_name: &str,
        from_registry: &OAuthConfig,
    ) -> Arc<CachedOAuthEntry> {
        {
            let guard = self.cache.read().expect("oauth cache poisoned");
            if let Some(cached) = guard.get(provider_name)
                && cached.matches_or_supersedes(from_registry)
            {
                return Arc::clone(cached);
            }
        }
        let mut guard = self.cache.write().expect("oauth cache poisoned");
        let replaced_external = if let Some(cached) = guard.get(provider_name) {
            if cached.matches_or_supersedes(from_registry) {
                return Arc::clone(cached);
            }
            true
        } else {
            false
        };
        let entry = Arc::new(CachedOAuthEntry::from_config(from_registry.clone()));
        guard.insert(provider_name.to_owned(), Arc::clone(&entry));
        drop(guard);
        if replaced_external {
            let mut hmap = self.health.lock().expect("oauth health poisoned");
            if let Some(h) = hmap.get_mut(provider_name)
                && h.last_refresh_ok == Some(false)
            {
                h.last_refresh_ok = None;
                h.last_http_status = None;
                h.last_error_code = None;
            }
        }
        entry
    }

    /// Returns the freshest known OAuth config for `provider_name`, preferring
    /// an in-memory refreshed copy unless `from_registry` was externally updated.
    #[cfg(test)]
    pub fn current_config(&self, provider_name: &str, from_registry: &OAuthConfig) -> OAuthConfig {
        self.current_entry(provider_name, from_registry)
            .config
            .clone()
    }

    /// Returns the strictly redacted public JSON for an OAuth provider merged with
    /// live in-memory expiry and refresh health telemetry.
    pub fn public_json_for(&self, provider_name: &str, from_registry: &OAuthConfig) -> Value {
        let now_s = now_unix_s();
        let entry = self.current_entry(provider_name, from_registry);
        let health = self
            .health
            .lock()
            .expect("oauth health poisoned")
            .get(provider_name)
            .cloned()
            .unwrap_or_default();
        let mut out = entry.config.public_json_at(now_s);
        out["refresh_health"] = health.to_json(&entry.config, now_s);
        out
    }

    fn record_refresh_result(&self, provider_name: &str, result: &Result<OAuthConfig, String>) {
        let now_ms = crate::share::now_unix_ms();
        let mut map = self.health.lock().expect("oauth health poisoned");
        let entry = map.entry(provider_name.to_owned()).or_default();
        entry.last_refresh_unix_ms = Some(now_ms);
        match result {
            Ok(_) => {
                entry.success_count = entry.success_count.saturating_add(1);
                entry.last_refresh_ok = Some(true);
                entry.last_http_status = None;
                entry.last_error_code = None;
            }
            Err(err) => {
                entry.failure_count = entry.failure_count.saturating_add(1);
                entry.last_refresh_ok = Some(false);
                entry.last_http_status = parse_refresh_http_status(err);
                entry.last_error_code = Some(classify_refresh_error_code(err));
            }
        }
    }

    /// Ensures a valid precomputed OAuth entry before forwarding, refreshing proactively if
    /// near expiry or missing an access token. Returns `(entry, did_refresh)`.
    pub async fn ensure_fresh_entry_with_status(
        &self,
        client: &reqwest::Client,
        provider_name: &str,
        current_entry: &Arc<CachedOAuthEntry>,
        timeout: Duration,
    ) -> Result<(Arc<CachedOAuthEntry>, bool), String> {
        let now_s = now_unix_s();
        if !current_entry.needs_proactive_refresh(now_s) {
            return Ok((Arc::clone(current_entry), false));
        }
        let stale_token = current_entry.config.access_token.clone();
        let refreshed = self
            .refresh_entry_inner(
                client,
                provider_name,
                &current_entry.config,
                stale_token.as_deref(),
                false,
                timeout,
            )
            .await?;
        Ok((refreshed, true))
    }

    /// Ensures a valid access token before forwarding, refreshing proactively if
    /// near expiry or missing an access token. Returns `(config, did_refresh)`.
    #[allow(dead_code)]
    pub async fn ensure_fresh_with_status(
        &self,
        client: &reqwest::Client,
        provider_name: &str,
        from_registry: &OAuthConfig,
        timeout: Duration,
    ) -> Result<(OAuthConfig, bool), String> {
        let entry = self.current_entry(provider_name, from_registry);
        let (fresh, did_refresh) = self
            .ensure_fresh_entry_with_status(client, provider_name, &entry, timeout)
            .await?;
        Ok((fresh.config.clone(), did_refresh))
    }

    /// Ensures a valid access token before forwarding, refreshing proactively if
    /// near expiry or missing an access token. Coalesces concurrent refreshes per grant.
    #[allow(dead_code)]
    pub async fn ensure_fresh_with_timeout(
        &self,
        client: &reqwest::Client,
        provider_name: &str,
        from_registry: &OAuthConfig,
        timeout: Duration,
    ) -> Result<OAuthConfig, String> {
        self.ensure_fresh_with_status(client, provider_name, from_registry, timeout)
            .await
            .map(|(cfg, _)| cfg)
    }

    /// Refreshes the OAuth token for `provider_name` via singleflight coalescing,
    /// returning a precomputed `Arc<CachedOAuthEntry>`.
    pub async fn refresh_entry_with_timeout(
        &self,
        client: &reqwest::Client,
        provider_name: &str,
        fallback_cfg: &OAuthConfig,
        failed_access_token: Option<&str>,
        force: bool,
        timeout: Duration,
    ) -> Result<Arc<CachedOAuthEntry>, String> {
        self.refresh_entry_inner(
            client,
            provider_name,
            fallback_cfg,
            failed_access_token,
            force,
            timeout,
        )
        .await
    }

    /// Refreshes the OAuth token for `provider_name` via singleflight coalescing.
    ///
    /// Concurrent callers joining an in-flight refresh share the exact same outcome
    /// (both success and failure) without issuing redundant token endpoint requests.
    pub async fn refresh_provider_with_timeout(
        &self,
        client: &reqwest::Client,
        provider_name: &str,
        fallback_cfg: &OAuthConfig,
        failed_access_token: Option<&str>,
        force: bool,
        timeout: Duration,
    ) -> Result<OAuthConfig, String> {
        self.refresh_entry_inner(
            client,
            provider_name,
            fallback_cfg,
            failed_access_token,
            force,
            timeout,
        )
        .await
        .map(|entry| entry.config.clone())
    }

    fn is_entry_usable_for(
        entry: &CachedOAuthEntry,
        failed_access_token: Option<&str>,
        now_s: u64,
    ) -> bool {
        if entry.config.effective_access_token().is_none() {
            return false;
        }
        match failed_access_token {
            Some(failed) => {
                entry.config.effective_access_token() != Some(failed) && !entry.is_expired(now_s)
            }
            None => !entry.needs_proactive_refresh(now_s),
        }
    }

    async fn renewal_lock(
        &self,
        name: &str,
        deadline: tokio::time::Instant,
    ) -> Result<Option<(fs::File, String)>, String> {
        let Some(path) = self.registry_path.clone() else {
            return Ok(None);
        };
        const LOCK: &str =
            "Cannot coordinate subscription renewal. Check configuration directory permissions.";
        const BUSY: &str = "Subscription renewal is busy. Retry after the active refresh finishes.";
        loop {
            if tokio::time::Instant::now() >= deadline {
                return Err(BUSY.into());
            }
            let name = name.to_owned();
            let registry = path.clone();
            let lease = tokio::time::timeout_at(
                deadline,
                tokio::task::spawn_blocking(move || {
                    registry::try_subscription_lease(&registry, &name)
                }),
            )
            .await
            .map_err(|_| BUSY)?
            .map_err(|_| LOCK)?
            .map_err(|e| {
                crate::paths::storage_full_message(&e, Some(&path))
                    .unwrap_or_else(|| LOCK.to_owned())
            })?;
            if lease.is_some() {
                return Ok(lease);
            }
            tokio::time::sleep_until(
                deadline.min(tokio::time::Instant::now() + Duration::from_millis(25)),
            )
            .await;
        }
    }

    async fn refresh_entry_inner(
        &self,
        client: &reqwest::Client,
        provider_name: &str,
        fallback_cfg: &OAuthConfig,
        failed_access_token: Option<&str>,
        force: bool,
        timeout: Duration,
    ) -> Result<Arc<CachedOAuthEntry>, String> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let current = self.current_entry(provider_name, fallback_cfg);
            let now_s = now_unix_s();
            if !force && Self::is_entry_usable_for(&current, failed_access_token, now_s) {
                return Ok(current);
            }
            let owner = current.config.refresh_owner(provider_name);
            if !force && let Some(err) = self.active_refresh_backoff(&owner) {
                return Err(err);
            }
            // Atomically either join an existing singleflight refresh or register as leader.
            enum Role {
                Join(tokio::sync::watch::Receiver<Option<RefreshOutcome>>),
                Lead(
                    tokio::sync::watch::Sender<Option<RefreshOutcome>>,
                    Arc<InFlightRefresh>,
                ),
            }

            let role = {
                let mut map = self.in_flight.lock().expect("oauth in_flight poisoned");
                // Re-check cache after acquiring in_flight mutex in case a leader just finished.
                let latest = self.current_entry(provider_name, fallback_cfg);
                if !Arc::ptr_eq(&latest, &current) {
                    if Self::is_entry_usable_for(&latest, failed_access_token, now_unix_s()) {
                        return Ok(latest);
                    }
                    // A rotation may have changed the owner while we waited.
                    continue;
                }
                if !force && let Some(cached_err) = self.active_refresh_backoff(&owner) {
                    return Err(cached_err);
                }
                if let Some(existing) = map.get(&owner) {
                    Role::Join(existing.rx.clone())
                } else {
                    let (tx, rx) = tokio::sync::watch::channel(None);
                    let slot = Arc::new(InFlightRefresh { rx });
                    map.insert(owner.clone(), Arc::clone(&slot));
                    Role::Lead(tx, slot)
                }
            };

            match role {
                Role::Join(mut rx) => {
                    let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                    if remaining.is_zero() {
                        return Err(format!(
                            "OAuth token refresh request failed (network/timeout). {}",
                            current.config.provider.relogin_hint()
                        ));
                    }
                    match tokio::time::timeout(remaining, rx.wait_for(|v| v.is_some())).await {
                        Ok(Ok(guard)) => {
                            if let Some(res) = guard.as_ref() {
                                res.clone()?;
                                // A flight publishes each alias separately. Never return the
                                // leader's client settings or metadata to another provider.
                                let latest = self.current_entry(provider_name, fallback_cfg);
                                if !Arc::ptr_eq(&latest, &current)
                                    && Self::is_entry_usable_for(
                                        &latest,
                                        failed_access_token,
                                        now_unix_s(),
                                    )
                                {
                                    return Ok(latest);
                                }
                            }
                            continue;
                        }
                        // Leader was cancelled/dropped before publishing; loop and retry.
                        Ok(Err(_)) => continue,
                        Err(_) => {
                            return Err(format!(
                                "OAuth token refresh request failed (network/timeout). {}",
                                current.config.provider.relogin_hint()
                            ));
                        }
                    }
                }
                Role::Lead(tx, slot) => {
                    let guard = InFlightGuard::new(&self.in_flight, owner.clone(), slot);

                    let coordinated = async {
                        let lease = self.renewal_lock(provider_name, deadline).await?;
                        let latest = tokio::time::timeout_at(
                            deadline,
                            self.check_disk_before_refresh(provider_name, &current),
                        )
                        .await
                        .map_err(|_| "Timed out reading subscription state".to_owned())??;
                        Ok::<_, String>((lease, latest))
                    }
                    .await;
                    let (lease, (latest_entry, aliases)) = match coordinated {
                        Ok(pair) => pair,
                        Err(err) => {
                            guard.finish();
                            let _ = tx.send(Some(Err(err.clone())));
                            return Err(err);
                        }
                    };
                    let now_s = now_unix_s();
                    // Even a manual refresh coalesces with a concurrent winner.
                    // A later, independent manual request still forces renewal.
                    if (!force || !Arc::ptr_eq(&latest_entry, &current))
                        && Self::is_entry_usable_for(&latest_entry, failed_access_token, now_s)
                    {
                        self.cache
                            .write()
                            .expect("oauth cache poisoned")
                            .insert(provider_name.to_owned(), Arc::clone(&latest_entry));
                        guard.finish();
                        let _ = tx.send(Some(Ok(())));
                        return Ok(latest_entry);
                    }

                    if !Arc::ptr_eq(&latest_entry, &current) {
                        self.cache
                            .write()
                            .expect("oauth cache poisoned")
                            .insert(provider_name.to_owned(), Arc::clone(&latest_entry));
                        if latest_entry.config.refresh_owner(provider_name) != owner {
                            continue;
                        }
                    }

                    // A concurrent import may have switched the disk grant between
                    // opening the lease and the locked re-read. Read-only recovery
                    // deliberately coordinates on the last *persisted* generation.
                    if let Some((_, locked)) = &lease
                        && aliases[provider_name].refresh_owner(provider_name) != *locked
                    {
                        continue;
                    }

                    let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
                    let res = if remaining.is_zero() {
                        Err(format!(
                            "OAuth token refresh request failed (network/timeout). {}",
                            latest_entry.config.provider.relogin_hint()
                        ))
                    } else {
                        execute_token_refresh_with_timeout(client, &latest_entry.config, remaining)
                            .await
                    };
                    self.record_refresh_result(provider_name, &res);

                    match res {
                        Ok(refreshed_cfg) => {
                            self.failure_backoff
                                .lock()
                                .expect("oauth backoff poisoned")
                                .remove(&owner);
                            let mut persisted = false;
                            let mut targets = aliases;
                            if let Some(path) = self.registry_path.clone() {
                                let updated = refreshed_cfg.clone();
                                let snapshot = targets.clone();
                                let result = tokio::task::spawn_blocking(move || {
                                    // Cancellation must not release the lease mid-commit.
                                    persist_refreshed_oauth_checked(
                                        &path, snapshot, &updated, lease,
                                    )
                                })
                                .await
                                .map_err(|_| "Subscription persistence task failed".to_owned())
                                .and_then(|r| r);
                                match result {
                                    Ok(saved) => {
                                        targets = saved;
                                        persisted = true;
                                    }
                                    Err(err) => crate::paths::write_stderr_line(json!({
                                        "event": "oauth_persist_warning", "provider": provider_name, "message": err,
                                    })),
                                }
                            }
                            let new_entry = self.publish_rotation(
                                provider_name,
                                &latest_entry,
                                refreshed_cfg,
                                targets,
                                persisted,
                            );
                            guard.finish();
                            let _ = tx.send(Some(Ok(())));
                            return Ok(new_entry);
                        }
                        Err(err) => {
                            // Publish before releasing the slot. A late caller checks
                            // this again under the flight mutex before becoming leader.
                            let delay = if is_permanent_refresh_error(&err) {
                                PERMANENT_REFRESH_BACKOFF
                            } else {
                                TRANSIENT_REFRESH_BACKOFF
                            };
                            {
                                let mut failures =
                                    self.failure_backoff.lock().expect("oauth backoff poisoned");
                                let now = Instant::now();
                                // Rotation and re-import can retire a grant without another lookup.
                                failures.retain(|_, record| record.until > now);
                                failures.insert(
                                    owner,
                                    RefreshFailureBackoff {
                                        error: err.clone(),
                                        until: now + delay,
                                    },
                                );
                            }
                            guard.finish();
                            let _ = tx.send(Some(Err(err.clone())));
                            return Err(err);
                        }
                    }
                }
            }
        }
    }

    fn active_refresh_backoff(&self, owner: &str) -> Option<String> {
        let map = self.failure_backoff.lock().expect("oauth backoff poisoned");
        map.get(owner)
            .filter(|entry| entry.until > Instant::now())
            .map(|entry| entry.error.clone())
    }

    fn publish_rotation(
        &self,
        name: &str,
        previous: &CachedOAuthEntry,
        updated: OAuthConfig,
        mut aliases: HashMap<String, OAuthConfig>,
        persisted: bool,
    ) -> Arc<CachedOAuthEntry> {
        let mut cache = self.cache.write().expect("oauth cache poisoned");
        if self.registry_path.is_none() {
            // Include aliases first seen while the exchange was in flight.
            let owner = previous.config.refresh_owner(name);
            aliases.extend(
                cache
                    .iter()
                    .filter(|(name, entry)| entry.config.refresh_owner(name) == owner)
                    .map(|(name, entry)| (name.clone(), entry.config.clone())),
            );
        }
        let mut result = Arc::new(CachedOAuthEntry::from_refreshed(
            updated.clone(),
            previous,
            &previous.config,
        ));
        for (alias, mut cfg) in aliases {
            let prior = cache
                .get(&alias)
                .cloned()
                .unwrap_or_else(|| Arc::new(CachedOAuthEntry::from_config(cfg.clone())));
            if !prior.matches_or_supersedes(&cfg) {
                continue;
            }
            cfg.apply_rotation(&updated);
            let mut entry = CachedOAuthEntry::from_refreshed(cfg, &prior, &prior.config);
            if persisted {
                entry = entry.with_persisted_registry_sig(entry.current_sig.clone());
            }
            let entry = Arc::new(entry);
            if alias == name {
                result = Arc::clone(&entry);
            }
            cache.insert(alias, entry);
        }
        result
    }

    async fn check_disk_before_refresh(
        &self,
        provider_name: &str,
        current: &Arc<CachedOAuthEntry>,
    ) -> Result<(Arc<CachedOAuthEntry>, HashMap<String, OAuthConfig>), String> {
        let Some(path) = self.registry_path.clone() else {
            return Ok((Arc::clone(current), HashMap::new()));
        };
        let name = provider_name.to_owned();
        let (disk_cfg, aliases) = tokio::task::spawn_blocking(move || {
            let reg = registry::load_from_path(&path).ok()?;
            let cfg = reg
                .providers
                .get(&name)
                .filter(|p| p.auth == AuthMode::Oauth)?
                .oauth
                .clone()?;
            let owner = cfg.refresh_owner(&name);
            let aliases = reg
                .providers
                .into_iter()
                .filter(|(_, p)| p.auth == AuthMode::Oauth)
                .filter_map(|(name, p)| {
                    let oauth = p.oauth?;
                    (oauth.refresh_owner(&name) == owner).then_some((name, oauth))
                })
                .collect();
            Some((cfg, aliases))
        })
        .await
        .ok()
        .flatten()
        .ok_or("Cannot confirm the saved subscription. Check auth status before retrying.")?;
        if !current.matches_or_supersedes(&disk_cfg) {
            let sig = CredentialSig::from_cfg(&disk_cfg);
            let adopted = CachedOAuthEntry::from_refreshed(disk_cfg, current, &current.config)
                .with_persisted_registry_sig(sig);
            return Ok((Arc::new(adopted), aliases));
        }
        Ok((Arc::clone(current), aliases))
    }
}

/// Only explicitly selected accounts are checked. No background model calls.
/// Schedule from completion so slow services cannot build up missed ticks.
pub(super) async fn renew_idle(
    state: Arc<crate::Gateway>,
    mut stop: tokio::sync::oneshot::Receiver<()>,
) {
    let mut retry = HashMap::<String, Instant>::new();
    loop {
        let store = Arc::clone(&state.registry);
        let Ok(reg) = tokio::task::spawn_blocking(move || store.snapshot()).await else {
            return;
        };
        for name in &state.config.renew_idle {
            if stop.try_recv() != Err(tokio::sync::oneshot::error::TryRecvError::Empty) {
                return;
            }
            if retry.get(name).is_some_and(|at| Instant::now() < *at) {
                continue;
            }
            let Some(cfg) = reg
                .providers
                .get(name)
                .filter(|p| p.enabled && p.auth == AuthMode::Oauth)
                .and_then(|p| p.oauth.as_ref())
            else {
                continue;
            };
            let entry = state.oauth.current_entry(name, cfg);
            if !entry.needs_proactive_refresh(now_unix_s()) || entry.effective_expires_at.is_none()
            {
                continue;
            }
            let Some(path) = state.oauth.registry_path.clone() else {
                return;
            };
            if !matches!(
                tokio::task::spawn_blocking(move || crate::paths::preflight_atomic_write(&path))
                    .await,
                Ok(Ok(_))
            ) {
                retry.insert(name.clone(), Instant::now() + Duration::from_secs(300));
                crate::paths::write_stderr_line(
                    json!({"event":"oauth_idle_skipped","provider":name,"reason":"registry_not_writable"}),
                );
                continue;
            }
            if let Err(err) = state
                .oauth
                .ensure_fresh_entry_with_status(&state.client, name, &entry, REFRESH_TIMEOUT)
                .await
            {
                let delay = if is_permanent_refresh_error(&err) {
                    3600
                } else {
                    300
                };
                retry.insert(name.clone(), Instant::now() + Duration::from_secs(delay));
                crate::paths::write_stderr_line(
                    json!({"event":"oauth_idle_failed","provider":name,"retry_seconds":delay}),
                );
            }
        }
        tokio::select! {
            _=&mut stop=>return,
            _=tokio::time::sleep(Duration::from_secs(60))=>{}
        }
    }
}

/// Performs a pure-Rust OAuth 2.0 `refresh_token` exchange against `cfg.effective_token_url()`.
/// Enforces strict timeout and response body size cap; never includes token values in errors.
pub async fn execute_token_refresh_with_timeout(
    client: &reqwest::Client,
    cfg: &OAuthConfig,
    timeout: Duration,
) -> Result<OAuthConfig, String> {
    execute_token_refresh_inner(client, cfg, timeout)
        .await
        .map_err(|err| scrub_oauth_secrets(err, cfg))
}

async fn execute_token_refresh_inner(
    client: &reqwest::Client,
    cfg: &OAuthConfig,
    timeout: Duration,
) -> Result<OAuthConfig, String> {
    let refresh_token = cfg
        .refresh_token
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            format!(
                "no refresh_token stored for {} OAuth provider. {}",
                cfg.provider.as_str(),
                cfg.provider.relogin_hint()
            )
        })?;
    let token_url = validate_token_url(cfg.effective_token_url())?;

    let req = match cfg.provider {
        OAuthProviderKind::Codex => {
            let mut body = serde_json::Map::new();
            body.insert("grant_type".to_owned(), json!("refresh_token"));
            body.insert("refresh_token".to_owned(), json!(refresh_token));
            body.insert("scope".to_owned(), json!("openid profile email"));
            if let Some(cid) = cfg.effective_client_id() {
                body.insert("client_id".to_owned(), json!(cid));
            }
            client
                .post(&token_url)
                .timeout(timeout)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .header(reqwest::header::ACCEPT, "application/json")
                .body(Value::Object(body).to_string())
        }
        OAuthProviderKind::Claude => {
            let mut body = serde_json::Map::new();
            body.insert("grant_type".to_owned(), json!("refresh_token"));
            body.insert("refresh_token".to_owned(), json!(refresh_token));
            if let Some(cid) = cfg.effective_client_id() {
                body.insert("client_id".to_owned(), json!(cid));
            }
            client
                .post(&token_url)
                .timeout(timeout)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .header(reqwest::header::ACCEPT, "application/json")
                .body(Value::Object(body).to_string())
        }
        OAuthProviderKind::Gemini => {
            let mut form: Vec<(&str, &str)> = vec![
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh_token),
            ];
            if let Some(cid) = cfg.effective_client_id() {
                form.push(("client_id", cid));
            }
            if let Some(secret) = cfg
                .client_secret
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                form.push(("client_secret", secret));
            }
            let encoded = encode_form_urlencoded(&form);
            client
                .post(&token_url)
                .timeout(timeout)
                .header(
                    reqwest::header::CONTENT_TYPE,
                    "application/x-www-form-urlencoded",
                )
                .header(reqwest::header::ACCEPT, "application/json")
                .body(encoded)
        }
    };

    let deadline = tokio::time::Instant::now() + timeout;
    let mut resp = match tokio::time::timeout(timeout, req.send()).await {
        Ok(Ok(r)) => r,
        Ok(Err(_)) | Err(_) => {
            return Err(format!(
                "OAuth token refresh request failed (network/timeout). {}",
                cfg.provider.relogin_hint()
            ));
        }
    };
    let status = resp.status();
    if let Some(len) = resp.content_length()
        && len as usize > MAX_REFRESH_RESPONSE_BYTES
    {
        return Err(format!(
            "OAuth token refresh response exceeded maximum allowed size ({MAX_REFRESH_RESPONSE_BYTES} bytes). {}",
            cfg.provider.relogin_hint()
        ));
    }
    let mut bytes = Vec::new();
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return Err(format!(
                "OAuth token refresh request failed (network/timeout). {}",
                cfg.provider.relogin_hint()
            ));
        }
        match tokio::time::timeout(remaining, resp.chunk()).await {
            Ok(Ok(Some(chunk))) => {
                if bytes.len().saturating_add(chunk.len()) > MAX_REFRESH_RESPONSE_BYTES {
                    return Err(format!(
                        "OAuth token refresh response exceeded maximum allowed size ({MAX_REFRESH_RESPONSE_BYTES} bytes). {}",
                        cfg.provider.relogin_hint()
                    ));
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(Ok(None)) => break,
            Ok(Err(_)) => {
                return Err(format!(
                    "OAuth token refresh response could not be read. {}",
                    cfg.provider.relogin_hint()
                ));
            }
            Err(_) => {
                return Err(format!(
                    "OAuth token refresh request failed (network/timeout). {}",
                    cfg.provider.relogin_hint()
                ));
            }
        }
    }

    if !status.is_success() {
        let code = serde_json::from_slice::<Value>(&bytes).ok().and_then(|v| {
            v.get("error")
                .and_then(Value::as_str)
                .or_else(|| {
                    v.get("error")
                        .and_then(|e| e.get("code"))
                        .and_then(Value::as_str)
                })
                .and_then(|raw| sanitize_oauth_error_code(raw, cfg))
        });
        let detail = match code {
            Some(c) => format!("HTTP {} ({c})", status.as_u16()),
            None => format!("HTTP {}", status.as_u16()),
        };
        return Err(format!(
            "OAuth token refresh rejected ({detail}). {}",
            cfg.provider.relogin_hint()
        ));
    }

    let doc: Value = serde_json::from_slice(&bytes).map_err(|_| {
        format!(
            "OAuth token refresh returned invalid JSON. {}",
            cfg.provider.relogin_hint()
        )
    })?;
    let obj = doc
        .as_object()
        .ok_or_else(|| "OAuth token refresh returned non-object JSON".to_owned())?;

    let new_access = non_empty_str(obj, &["access_token", "accessToken"])
        .map(str::to_owned)
        .ok_or_else(|| {
            format!(
                "OAuth token refresh response missing access_token. {}",
                cfg.provider.relogin_hint()
            )
        })?;
    if new_access.bytes().any(|b| b.is_ascii_control())
        || HeaderValue::from_str(&format!("Bearer {new_access}")).is_err()
    {
        return Err(format!(
            "OAuth token refresh returned malformed access_token. {}",
            cfg.provider.relogin_hint()
        ));
    }
    let new_refresh = non_empty_str(obj, &["refresh_token", "refreshToken"])
        .map(str::to_owned)
        .or_else(|| cfg.refresh_token.clone());
    let new_id_token = non_empty_str(obj, &["id_token", "idToken"])
        .map(str::to_owned)
        .or_else(|| cfg.id_token.clone());

    let now_s = now_unix_s();
    let jwt_exp = extract_jwt_exp(&new_access);
    let expires_in_exp = obj
        .get("expires_in")
        .or_else(|| obj.get("expiresIn"))
        .and_then(parse_duration_secs)
        .map(|secs| now_s.saturating_add(secs));
    let explicit_exp = obj
        .get("expires_at")
        .or_else(|| obj.get("expiresAt"))
        .or_else(|| obj.get("expiry_date"))
        .and_then(parse_epoch_secs);
    let new_expires_at = match (jwt_exp, expires_in_exp) {
        (Some(je), Some(rel)) if je <= now_s.saturating_add(REFRESH_LEEWAY_SECS) && rel > je => {
            Some(rel)
        }
        (Some(je), _) => Some(je),
        (None, Some(rel)) => Some(rel),
        (None, None) => explicit_exp.or_else(|| {
            cfg.expires_at_unix_s
                .filter(|&old| old > now_s.saturating_add(REFRESH_LEEWAY_SECS))
        }),
    };

    let new_account_id = extract_jwt_chatgpt_account_id(&new_access)
        .or_else(|| {
            new_id_token
                .as_deref()
                .and_then(extract_jwt_chatgpt_account_id)
        })
        .filter(|id| !id.bytes().any(|b| b.is_ascii_control()) && HeaderValue::from_str(id).is_ok())
        .or_else(|| cfg.account_id.clone());

    let new_plan = extract_jwt_plan(&new_access)
        .or_else(|| new_id_token.as_deref().and_then(extract_jwt_plan))
        .or_else(|| cfg.plan.clone());

    Ok(OAuthConfig {
        provider: cfg.provider,
        access_token: Some(new_access),
        refresh_token: new_refresh,
        id_token: new_id_token,
        account_id: new_account_id,
        client_id: cfg.client_id.clone(),
        client_secret: cfg.client_secret.clone(),
        token_url: cfg.token_url.clone(),
        expires_at_unix_s: new_expires_at,
        plan: new_plan,
        import_source: cfg.import_source.clone(),
        extra: cfg.extra.clone(),
    })
}

fn encode_form_urlencoded(pairs: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for (idx, (k, v)) in pairs.iter().enumerate() {
        if idx > 0 {
            out.push('&');
        }
        percent_encode_into(k, &mut out);
        out.push('=');
        percent_encode_into(v, &mut out);
    }
    out
}

fn percent_encode_into(input: &str, out: &mut String) {
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
}

/// Atomically persists refreshed OAuth tokens into `magpie.json` (mode 0600)
/// under a sibling lock file so concurrent writers cannot clobber each other.
/// Preserves all unrelated provider fields and unknown JSON fields on `oauth`.
///
/// Compare each alias with the exact pre-exchange snapshot. A re-import
/// during HTTP wins even when only expiry changed. Return only committed aliases.
fn persist_refreshed_oauth_checked(
    registry_path: &Path,
    mut aliases: HashMap<String, OAuthConfig>,
    updated: &OAuthConfig,
    lease: Option<(fs::File, String)>,
) -> Result<HashMap<String, OAuthConfig>, String> {
    registry::update_at_with_lease(
        registry_path,
        |reg| {
            aliases.retain(|name, before| {
                let Some(existing) = reg
                    .providers
                    .get_mut(name)
                    .filter(|p| p.auth == AuthMode::Oauth)
                    .and_then(|p| p.oauth.as_mut())
                else {
                    return false;
                };
                if !CredentialSig::from_cfg(before).matches(existing) {
                    return false;
                }
                existing.apply_rotation(updated);
                true
            });
            Ok((!aliases.is_empty(), aliases))
        },
        lease,
    )
}

// ---------- CLI `magpie-rust auth` Subcommands ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum AuthImportSource {
    Codex,
    Claude,
    Gemini,
    Magpie,
}

impl AuthImportSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Gemini => "gemini",
            Self::Magpie => "magpie",
        }
    }
}

#[derive(Subcommand)]
pub enum AuthCmd {
    /// Import official subscription OAuth credentials from local CLI files (0600, never echoed).
    Import(AuthImportArgs),
    /// Show configured OAuth subscription accounts and detected local CLI credential files.
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Manually refresh an OAuth subscription provider's access token in pure Rust.
    Refresh {
        /// Provider name to refresh (e.g. `codex-oauth`).
        provider: String,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Args)]
pub struct AuthImportArgs {
    /// Credential source (`codex`, `claude`, `gemini`, or `magpie`).
    #[arg(value_enum)]
    pub source: AuthImportSource,
    /// Explicit path to credential JSON (defaults to ~/.codex/auth.json, ~/.claude/.credentials.json, ~/.gemini/oauth_creds.json, or ~/.config/magpie/logins.json).
    #[arg(long)]
    pub from: Option<PathBuf>,
    /// Custom provider name (defaults to `codex-oauth`, `claude-oauth`, `gemini-oauth`).
    #[arg(long)]
    pub name: Option<String>,
    /// Override upstream base URL (for example `https://chatgpt.com/backend-api/codex`).
    #[arg(long)]
    pub base_url: Option<String>,
    /// Override OAuth token refresh endpoint URL.
    #[arg(long)]
    pub token_url: Option<String>,
    /// Preview import without writing `magpie.json`.
    #[arg(long)]
    pub dry_run: bool,
    /// Overwrite existing non-OAuth or colliding providers in `magpie.json`.
    #[arg(long)]
    pub overwrite: bool,
    /// Print redacted machine-readable JSON output.
    #[arg(long)]
    pub json: bool,
}

pub fn run_auth(cmd: AuthCmd, home: Option<PathBuf>) -> Result<(), String> {
    match cmd {
        AuthCmd::Import(args) => run_auth_import(args, home),
        AuthCmd::Status { json: as_json } => run_auth_status(as_json, home),
        AuthCmd::Refresh {
            provider,
            json: as_json,
        } => run_auth_refresh(&provider, as_json),
    }
}

fn read_credential_file(path: &Path) -> Result<String, String> {
    let resolved = crate::paths::resolve_file(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if !resolved.exists {
        return Err(format!(
            "cannot read {}: file does not exist",
            path.display()
        ));
    }
    let meta = fs::metadata(&resolved.write_path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!(
            "cannot read {}: refusing non-regular file",
            path.display()
        ));
    }
    if meta.len() > MAX_CREDENTIAL_FILE_BYTES {
        return Err(format!(
            "cannot read {}: file exceeds maximum allowed size ({MAX_CREDENTIAL_FILE_BYTES} bytes)",
            path.display()
        ));
    }
    fs::read_to_string(&resolved.write_path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))
}

fn merge_updated_oauth_provider(
    prev: &Provider,
    mut incoming: Provider,
    base_url_override: bool,
    token_url_override: bool,
) -> Provider {
    let same_oauth_kind = prev.auth == AuthMode::Oauth
        && prev
            .oauth
            .as_ref()
            .zip(incoming.oauth.as_ref())
            .is_some_and(|(a, b)| a.provider == b.provider);
    if !same_oauth_kind {
        return incoming;
    }
    // Preserve unrelated provider settings when refreshing credentials via `auth import`.
    if !base_url_override {
        incoming.base_url = prev.base_url.clone();
    }
    if !prev.models.is_empty() {
        incoming.models = prev.models.clone();
        if incoming.base_url == prev.base_url {
            incoming.model_caps = prev.model_caps.clone();
        }
    }
    incoming.magpie_user_agent = prev.magpie_user_agent;
    incoming.user_agent = prev.user_agent.clone();
    incoming.priority = prev.priority;
    incoming.weight = prev.weight;
    incoming.enabled = prev.enabled;
    incoming.quota_limit = prev.quota_limit;
    incoming.quota_reset = prev.quota_reset;
    incoming.quota_groups = prev.quota_groups.clone();
    incoming.privacy = prev.privacy;
    if let (Some(prev_oa), Some(new_oa)) = (prev.oauth.as_ref(), incoming.oauth.as_mut()) {
        if !token_url_override
            && prev_oa.token_url.is_some()
            && new_oa.token_url.as_deref() == Some(new_oa.provider.default_token_url())
        {
            new_oa.token_url = prev_oa.token_url.clone();
        }
        if new_oa.client_id.is_none() {
            new_oa.client_id = prev_oa.client_id.clone();
        }
        if new_oa.client_secret.is_none() {
            new_oa.client_secret = prev_oa.client_secret.clone();
        }
        if new_oa.extra.is_empty() && !prev_oa.extra.is_empty() {
            new_oa.extra = prev_oa.extra.clone();
        }
    }
    incoming
}

const EXTERNAL_REFRESH_WARNING: &str = "Imported credentials are a snapshot. Native clients do not share the renewal lock. Use a separate login or stop other clients refreshing this login, then re-import the latest credentials.";

fn run_auth_import(args: AuthImportArgs, home: Option<PathBuf>) -> Result<(), String> {
    let source_path = match args.from {
        Some(p) => p,
        None => default_credential_path(args.source, home.as_deref()).ok_or_else(|| {
            format!(
                "cannot locate default {} credential file; pass --from <path>",
                args.source.as_str()
            )
        })?,
    };
    let text = read_credential_file(&source_path)?;

    let (parsed, mut warnings) = match args.source {
        AuthImportSource::Magpie => {
            let (mut list, warns) = parse_magpie_logins(&text)?;
            if let Some(custom_name) = args.name.as_deref() {
                if list.len() == 1 {
                    registry::validate_name("provider", custom_name)?;
                    list[0].name = custom_name.to_owned();
                } else if list.len() > 1 {
                    return Err(
                        "--name can only be used when logins.json contains a single login entry"
                            .into(),
                    );
                }
            }
            if args.base_url.is_some() || args.token_url.is_some() {
                let mut updated = Vec::with_capacity(list.len());
                for p in list {
                    let oauth = p.oauth.expect("oauth provider");
                    updated.push(provider_from_oauth(
                        p.name,
                        oauth,
                        args.base_url.as_deref(),
                        args.token_url.as_deref(),
                    )?);
                }
                list = updated;
            }
            (list, warns)
        }
        AuthImportSource::Codex | AuthImportSource::Claude | AuthImportSource::Gemini => {
            let doc: Value = serde_json::from_str(&text)
                .map_err(|e| format!("invalid JSON in {}: {e}", source_path.display()))?;
            let oauth = match args.source {
                AuthImportSource::Codex => parse_codex_auth_value(&doc)?,
                AuthImportSource::Claude => parse_claude_credentials_value(&doc)?,
                AuthImportSource::Gemini => parse_gemini_oauth_value(&doc)?,
                AuthImportSource::Magpie => unreachable!(),
            };
            let name = args
                .name
                .unwrap_or_else(|| oauth.provider.default_provider_name().to_owned());
            let prov = provider_from_oauth(
                name,
                oauth,
                args.base_url.as_deref(),
                args.token_url.as_deref(),
            )?;
            (vec![prov], Vec::new())
        }
    };

    let now_s = now_unix_s();
    if parsed
        .iter()
        .any(|p| p.oauth.as_ref().is_some_and(OAuthConfig::has_refresh_token))
    {
        warnings.push(EXTERNAL_REFRESH_WARNING.to_owned());
    }
    for prov in &parsed {
        if let Some(oauth) = prov.oauth.as_ref()
            && oauth.is_expired(now_s)
            && !oauth.has_refresh_token()
        {
            warnings.push(format!(
                "imported token for '{}' is already expired and has no refresh_token; {}",
                prov.name,
                oauth.provider.relogin_hint()
            ));
        }
    }

    let base_url_override = args.base_url.is_some();
    let token_url_override = args.token_url.is_some();
    let mut imported = Vec::new();
    let mut overwritten = Vec::new();
    let mut skipped = Vec::new();
    let mut summaries = Vec::new();

    let saved_path = if args.dry_run {
        let reg = registry::load()?;
        for prov in parsed {
            let name = prov.name.clone();
            let existing = reg.providers.get(&name);
            let (action, final_prov) = match existing {
                None => {
                    imported.push(name.clone());
                    ("imported", prov)
                }
                Some(prev)
                    if args.overwrite
                        || (args.source != AuthImportSource::Magpie
                            && prev.auth == AuthMode::Oauth) =>
                {
                    overwritten.push(name.clone());
                    let merged = if !args.overwrite && prev.auth == AuthMode::Oauth {
                        merge_updated_oauth_provider(
                            prev,
                            prov,
                            base_url_override,
                            token_url_override,
                        )
                    } else {
                        prov
                    };
                    ("updated", merged)
                }
                Some(_) => {
                    skipped.push(name.clone());
                    ("skipped", prov)
                }
            };
            let pub_json = final_prov.public_json();
            summaries.push(json!({
                "name": name,
                "action": action,
                "protocol": pub_json["protocol"],
                "auth": pub_json["auth"],
                "base_url": pub_json["base_url"],
                "oauth": pub_json["oauth"],
                "models": pub_json["models"],
            }));
        }
        registry::registry_path()
    } else {
        let (path, ()) = registry::update(|reg| {
            let mut dirty = false;
            for prov in parsed {
                let name = prov.name.clone();
                let existing = reg.providers.get(&name);
                let (action, final_prov) = match existing {
                    None => {
                        imported.push(name.clone());
                        ("imported", prov)
                    }
                    Some(prev)
                        if args.overwrite
                            || (args.source != AuthImportSource::Magpie
                                && prev.auth == AuthMode::Oauth) =>
                    {
                        overwritten.push(name.clone());
                        let merged = if !args.overwrite && prev.auth == AuthMode::Oauth {
                            merge_updated_oauth_provider(
                                prev,
                                prov,
                                base_url_override,
                                token_url_override,
                            )
                        } else {
                            prov
                        };
                        ("updated", merged)
                    }
                    Some(_) => {
                        skipped.push(name.clone());
                        ("skipped", prov)
                    }
                };
                let pub_json = final_prov.public_json();
                summaries.push(json!({
                    "name": name,
                    "action": action,
                    "protocol": pub_json["protocol"],
                    "auth": pub_json["auth"],
                    "base_url": pub_json["base_url"],
                    "oauth": pub_json["oauth"],
                    "models": pub_json["models"],
                }));
                if action != "skipped" {
                    reg.providers.insert(final_prov.name.clone(), final_prov);
                    dirty = true;
                }
            }
            Ok((dirty, ()))
        })?;
        Some(path)
    };

    if args.json {
        let out = json!({
            "source_kind": args.source.as_str(),
            "source": source_path.display().to_string(),
            "target": saved_path.as_ref().map(|p| p.display().to_string()),
            "dry_run": args.dry_run,
            "overwrite": args.overwrite,
            "imported": imported,
            "updated": overwritten,
            "skipped": skipped,
            "warnings": warnings,
            "providers": summaries,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?
        );
        return Ok(());
    }

    let mode = if args.dry_run { " (dry run)" } else { "" };
    println!(
        "Magpie-Rust auth import ({}){mode}: {}",
        args.source.as_str(),
        source_path.display()
    );
    for item in &summaries {
        let action = item["action"].as_str().unwrap_or("imported");
        let name = item["name"].as_str().unwrap_or_default();
        let proto = item["protocol"].as_str().unwrap_or_default();
        let url = item["base_url"].as_str().unwrap_or_default();
        let status = item["oauth"]["status"].as_str().unwrap_or("unknown");
        let has_rt = item["oauth"]["has_refresh_token"]
            .as_bool()
            .unwrap_or(false);
        println!(
            "  [{action:<8}] {name:<16} {proto:<16} {url}  (oauth: {status}, refresh: {})",
            if has_rt { "yes" } else { "no" }
        );
    }
    for warn in &warnings {
        println!("  warning: {warn}");
    }
    if !args.dry_run
        && (!imported.is_empty() || !overwritten.is_empty())
        && let Some(path) = &saved_path
    {
        println!(
            "Saved {} OAuth subscription provider(s) to {} (mode 0600, tokens redacted).",
            imported.len() + overwritten.len(),
            path.display()
        );
    }
    Ok(())
}

pub fn format_expires_in(expires_in: Option<i64>) -> String {
    match expires_in {
        Some(secs) if secs > 0 => {
            format!("in {}", crate::observability::format_countdown(secs as u64))
        }
        Some(0) => "now".to_owned(),
        Some(secs) => format!(
            "{} ago",
            crate::observability::format_countdown(secs.unsigned_abs())
        ),
        None => "-".to_owned(),
    }
}

fn run_auth_status(as_json: bool, home: Option<PathBuf>) -> Result<(), String> {
    let reg = registry::load()?;
    // Merge live refresh health from a running gateway serving this config home when available.
    let live_providers: HashMap<String, Value> = crate::ledger::query_live_status()
        .and_then(|st| {
            let expected_state = crate::ledger::ledger_dir()
                .map(|d| d.join("usage-state.json").display().to_string());
            let matches_home = expected_state.is_some()
                && st
                    .get("usage_ledger")
                    .and_then(|ul| ul.get("state_path"))
                    .and_then(Value::as_str)
                    == expected_state.as_deref();
            if !matches_home {
                return None;
            }
            st.get("providers")?.as_array().map(|arr| {
                arr.iter()
                    .filter_map(|p| Some((p.get("name")?.as_str()?.to_owned(), p.clone())))
                    .collect()
            })
        })
        .unwrap_or_default();

    let now_s = now_unix_s();
    let oauth_providers: Vec<Value> = reg
        .providers
        .values()
        .filter(|p| p.auth == AuthMode::Oauth)
        .map(|p| {
            let mut pub_p = p.public_json();
            if let Some(live_oauth) = live_providers
                .get(&p.name)
                .and_then(|lp| lp.get("oauth"))
                .filter(|v| v.is_object())
            {
                pub_p["oauth"] = live_oauth.clone();
            } else if let Some(cfg) = p.oauth.as_ref() {
                let default_health = OAuthRefreshHealth::default();
                pub_p["oauth"]["refresh_health"] = default_health.to_json(cfg, now_s);
            }
            pub_p
        })
        .collect();

    let warnings: Vec<_> = oauth_providers
        .iter()
        .any(|p| p["oauth"]["has_refresh_token"] == true)
        .then_some(EXTERNAL_REFRESH_WARNING)
        .into_iter()
        .collect();
    let detected: Vec<Value> = [
        AuthImportSource::Codex,
        AuthImportSource::Claude,
        AuthImportSource::Gemini,
        AuthImportSource::Magpie,
    ]
    .into_iter()
    .map(|src| {
        let path = default_credential_path(src, home.as_deref());
        let exists = path.as_deref().is_some_and(Path::is_file);
        json!({
            "source": src.as_str(),
            "path": path.map(|p| p.display().to_string()),
            "detected": exists,
        })
    })
    .collect();

    if as_json {
        let out = json!({
            "oauth_providers": oauth_providers,
            "local_sources": detected,
            "warnings": warnings,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?
        );
        return Ok(());
    }

    println!("Magpie-Rust OAuth Subscription Accounts");
    if oauth_providers.is_empty() {
        println!("  (none configured yet)");
    } else {
        println!(
            "  {:<16} {:<8} {:<8} {:<15} {:<12} {:<16} {:<8} BASE URL",
            "PROVIDER", "KIND", "SOURCE", "STATUS", "EXPIRES", "REFRESH HEALTH", "PLAN"
        );
        for p in &oauth_providers {
            let oauth = &p["oauth"];
            let source = oauth["import_source"]
                .as_str()
                .or_else(|| oauth["provider"].as_str())
                .unwrap_or("-");
            let expires = format_expires_in(oauth["expires_in_seconds"].as_i64());
            let health = oauth["refresh_health"]["state"].as_str().unwrap_or(
                if oauth["has_refresh_token"] == true {
                    "ready"
                } else {
                    "manual"
                },
            );
            let health_cell = match oauth["refresh_health"]["last_error_code"].as_str() {
                Some(code) => format!("{health} ({code})"),
                None => health.to_owned(),
            };
            let plan = oauth["plan"].as_str().unwrap_or("-");
            println!(
                "  {:<16} {:<8} {:<8} {:<15} {:<12} {:<16} {:<8} {}",
                p["name"].as_str().unwrap_or_default(),
                oauth["provider"].as_str().unwrap_or("oauth"),
                source,
                oauth["status"].as_str().unwrap_or("unknown"),
                expires,
                health_cell,
                plan,
                p["base_url"].as_str().unwrap_or_default(),
            );
        }
    }
    for warning in warnings {
        println!("Warning: {warning}");
    }
    println!("\nLocal CLI credential files:");
    for d in &detected {
        let src = d["source"].as_str().unwrap_or_default();
        let path = d["path"].as_str().unwrap_or("-");
        let state = if d["detected"] == true {
            format!("detected  (import: `magpie-rust auth import {src}`)")
        } else {
            "not found".to_owned()
        };
        println!("  {src:<8} {path:<44} {state}");
    }
    Ok(())
}

fn run_auth_refresh(provider_name: &str, as_json: bool) -> Result<(), String> {
    let reg = registry::load()?;
    let prov = reg.providers.get(provider_name).ok_or_else(|| {
        format!(
            "provider '{provider_name}' not found. Run `magpie-rust auth status` to list OAuth accounts."
        )
    })?;
    if prov.auth != AuthMode::Oauth {
        return Err(format!(
            "provider '{provider_name}' uses auth mode '{}', not oauth",
            prov.auth.as_str()
        ));
    }
    let oauth_cfg = prov
        .oauth
        .as_ref()
        .ok_or_else(|| format!("provider '{provider_name}' has no OAuth credentials configured"))?;

    // A one-shot command cannot keep a rotated login alive in memory.
    let path = registry::registry_path().ok_or("No registry for OAuth refresh")?;
    crate::paths::preflight_atomic_write(&path).map_err(
        |_| "Cannot save a renewed login. Check registry permissions before refreshing.",
    )?;

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start async runtime: {e}"))?;
    let proxy = crate::upstream_proxy::UpstreamProxy::load_effective().unwrap_or_default();
    let client = proxy
        .apply_to_builder(
            reqwest::Client::builder()
                .user_agent(crate::GATEWAY_UA)
                .redirect(reqwest::redirect::Policy::none())
                .timeout(REFRESH_TIMEOUT),
        )
        .build()
        .map_err(|e| e.to_string())?;

    let manager = OAuthManager::new(registry::registry_path());
    let refreshed = rt.block_on(manager.refresh_provider_with_timeout(
        &client,
        provider_name,
        oauth_cfg,
        None,
        true,
        REFRESH_TIMEOUT,
    ))?;
    if !registry::load()?
        .providers
        .get(provider_name)
        .and_then(|p| p.oauth.as_ref())
        .is_some_and(|cfg| CredentialSig::from_cfg(&refreshed).matches(cfg))
    {
        return Err(
            "Could not verify the saved renewal. Check auth status before retrying.".into(),
        );
    }
    let pub_oauth = refreshed.public_json();

    if as_json {
        let out = json!({
            "provider": provider_name,
            "refreshed": true,
            "oauth": pub_oauth,
        });
        println!(
            "{}",
            serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?
        );
    } else {
        println!(
            "Refreshed OAuth token for '{}' (status: {}, expires_at: {}, saved mode 0600).",
            provider_name,
            pub_oauth["status"].as_str().unwrap_or("valid"),
            pub_oauth["expires_at_unix_s"]
                .as_u64()
                .map_or_else(|| "unknown".to_owned(), |v| v.to_string()),
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_jwt(payload: Value) -> String {
        fn b64url(data: &[u8]) -> String {
            const TBL: &[u8; 64] =
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
            let mut out = String::new();
            let mut i = 0;
            while i + 3 <= data.len() {
                let n =
                    ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8) | (data[i + 2] as u32);
                out.push(TBL[((n >> 18) & 63) as usize] as char);
                out.push(TBL[((n >> 12) & 63) as usize] as char);
                out.push(TBL[((n >> 6) & 63) as usize] as char);
                out.push(TBL[(n & 63) as usize] as char);
                i += 3;
            }
            let rem = data.len() - i;
            if rem == 1 {
                let n = (data[i] as u32) << 16;
                out.push(TBL[((n >> 18) & 63) as usize] as char);
                out.push(TBL[((n >> 12) & 63) as usize] as char);
            } else if rem == 2 {
                let n = ((data[i] as u32) << 16) | ((data[i + 1] as u32) << 8);
                out.push(TBL[((n >> 18) & 63) as usize] as char);
                out.push(TBL[((n >> 12) & 63) as usize] as char);
                out.push(TBL[((n >> 6) & 63) as usize] as char);
            }
            out
        }
        format!(
            "{}.{}.sig",
            b64url(br#"{"alg":"RS256","typ":"JWT"}"#),
            b64url(payload.to_string().as_bytes())
        )
    }

    #[tokio::test]
    async fn late_refresh_shares_transient_failure_until_expiry_or_credential_change() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let count = hits.clone();
        let app = axum::Router::new().fallback(move || {
            count.fetch_add(1, Ordering::SeqCst);
            async { axum::http::StatusCode::SERVICE_UNAVAILABLE }
        });
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let mgr = OAuthManager::new(None);
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let mut cfg = parse_codex_auth_value(&json!({
            "tokens": {"access_token": "expired", "refresh_token": "first"}
        }))
        .unwrap();
        cfg.token_url = Some(format!("http://{addr}/token"));
        let refresh = |cfg: OAuthConfig, force| {
            let (mgr, client) = (&mgr, &client);
            async move {
                let result = mgr
                    .refresh_provider_with_timeout(
                        client,
                        "codex",
                        &cfg,
                        None,
                        force,
                        Duration::from_secs(5),
                    )
                    .await;
                assert!(matches!(result, Err(ref e) if e.contains("HTTP 503")));
            }
        };
        cfg.expires_at_unix_s = Some(1);
        refresh(cfg.clone(), false).await;
        assert!(mgr.in_flight.lock().unwrap().is_empty());
        refresh(cfg.clone(), false).await;
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        mgr.failure_backoff
            .lock()
            .unwrap()
            .get_mut(&cfg.refresh_owner("codex"))
            .unwrap()
            .until = Instant::now();
        refresh(cfg.clone(), false).await;
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        refresh(cfg.clone(), true).await;
        assert_eq!(hits.load(Ordering::SeqCst), 3);
        cfg.refresh_token = Some("second".into());
        refresh(cfg, false).await;
        assert_eq!(hits.load(Ordering::SeqCst), 4);
        server.abort();
    }

    #[test]
    fn decodes_codex_auth_jwt_metadata_and_redacts_public_json() {
        let jwt = fake_jwt(json!({
            "exp": 1_999_999_999u64,
            "https://api.openai.com/auth": {
                "chatgpt_account_id": "acct-mock-secret-id",
                "chatgpt_plan_type": "plus"
            }
        }));
        let doc = json!({
            "auth_mode": "chatgpt",
            "tokens": {
                "access_token": jwt,
                "refresh_token": "rt-mock-secret",
                "id_token": "id-mock-secret",
                "oauth_provenance": {
                    "issuer": "https://auth.openai.com",
                    "client_id": "app_mock_client"
                },
                "account_id": "acct-mock-secret-id"
            }
        });
        let cfg = parse_codex_auth_value(&doc).unwrap();
        assert_eq!(cfg.provider, OAuthProviderKind::Codex);
        assert_eq!(cfg.expires_at_unix_s, Some(1_999_999_999));
        assert_eq!(
            cfg.effective_account_id().as_deref(),
            Some("acct-mock-secret-id")
        );
        assert_eq!(cfg.plan.as_deref(), Some("plus"));

        let pub_str = cfg.public_json().to_string();
        assert!(!pub_str.contains("rt-mock-secret"));
        assert!(!pub_str.contains("id-mock-secret"));
        assert!(!pub_str.contains("acct-mock-secret-id"));
        assert!(!pub_str.contains(&jwt));
    }

    #[test]
    fn parses_claude_and_gemini_credentials_and_magpie_logins_without_pii_names() {
        let claude = parse_claude_credentials_value(&json!({
            "claudeAiOauth": {
                "accessToken": "sk-ant-oat-mock",
                "refreshToken": "sk-ant-ort-mock",
                "expiresAt": 1_900_000_000_000u64,
                "subscriptionType": "max"
            }
        }))
        .unwrap();
        assert_eq!(claude.provider, OAuthProviderKind::Claude);
        assert_eq!(claude.expires_at_unix_s, Some(1_900_000_000));
        assert_eq!(claude.plan.as_deref(), Some("max"));

        let gemini = parse_gemini_oauth_value(&json!({
            "access_token": "ya29.mock",
            "refresh_token": "1//mock-rt",
            "expiry_date": 1_950_000_000_000u64
        }))
        .unwrap();
        assert_eq!(gemini.provider, OAuthProviderKind::Gemini);
        assert_eq!(gemini.expires_at_unix_s, Some(1_950_000_000));

        let logins = json!([
            {
                "id": "person@secret-corp.invalid",
                "agent": "codex",
                "user": "person@secret-corp.invalid",
                "plan": "pro",
                "auth": {
                    "tokens": {
                        "access_token": "tok-1",
                        "refresh_token": "rt-1",
                        "account_id": "acct-1"
                    }
                }
            },
            {
                "id": "other@secret-corp.invalid",
                "agent": "codex",
                "auth": {
                    "tokens": {
                        "access_token": "tok-2",
                        "refresh_token": "rt-2"
                    }
                }
            }
        ]);
        let (providers, warnings) = parse_magpie_logins(&logins.to_string()).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(providers.len(), 2);
        assert_eq!(providers[0].name, "codex-oauth");
        assert_eq!(providers[1].name, "codex-oauth-2");
        for p in &providers {
            let s = p.public_json().to_string();
            assert!(!s.contains("secret-corp"));
            assert!(!s.contains("person"));
            assert!(!s.contains("tok-1"));
            assert!(!s.contains("rt-1"));
            assert!(!s.contains("acct-1"));
        }
    }

    #[test]
    fn adapts_codex_responses_body_and_collects_sse_to_json() {
        let req = json!({
            "model": "gpt-5.3-codex",
            "input": "Reply with exactly: pong",
            "max_output_tokens": 16,
            "temperature": 0.2
        });
        let (adapted, client_stream) =
            adapt_codex_responses_body(req.to_string().as_bytes()).unwrap();
        assert!(!client_stream);
        let parsed: Value = serde_json::from_slice(&adapted).unwrap();
        assert_eq!(parsed["store"], false);
        assert_eq!(parsed["stream"], true);
        assert!(parsed.get("max_output_tokens").is_none());
        assert!(parsed.get("temperature").is_none());
        assert!(
            parsed["instructions"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
        );
        assert_eq!(parsed["input"][0]["role"], "user");
        assert_eq!(
            parsed["input"][0]["content"][0]["text"],
            "Reply with exactly: pong"
        );

        let sse = concat!(
            "event: response.created\n",
            "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_x\",\"status\":\"in_progress\"}}\n\n",
            "event: response.output_text.delta\n",
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"pong\"}\n\n",
            "event: response.completed\n",
            "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_x\",\"object\":\"response\",\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"pong\"}]}],\"usage\":{\"input_tokens\":4,\"output_tokens\":1,\"total_tokens\":5}}}\n\n"
        );
        let json_bytes = extract_completed_response_from_sse(sse.as_bytes()).unwrap();
        let resp: Value = serde_json::from_slice(&json_bytes).unwrap();
        assert_eq!(resp["id"], "resp_x");
        assert_eq!(resp["status"], "completed");
        assert_eq!(resp["output"][0]["content"][0]["text"], "pong");
    }

    #[test]
    fn oauth_status_boundaries_import_source_and_refresh_health_states() {
        let now = 1_800_000_000u64;
        let base = |exp: Option<u64>, at: Option<&str>, rt: Option<&str>| OAuthConfig {
            provider: OAuthProviderKind::Codex,
            access_token: at.map(str::to_owned),
            refresh_token: rt.map(str::to_owned),
            id_token: None,
            account_id: None,
            client_id: None,
            client_secret: None,
            token_url: None,
            expires_at_unix_s: exp,
            plan: Some("plus".into()),
            import_source: Some("codex".into()),
            extra: BTreeMap::new(),
        };

        // Missing credentials
        let missing = base(None, None, None);
        assert_eq!(missing.status_label(now), "missing");
        assert_eq!(
            OAuthRefreshHealth::default().state_label(&missing, now),
            "missing"
        );

        // Refresh required (refresh_token present, no access_token)
        let req_refresh = base(None, None, Some("rt-1"));
        assert_eq!(req_refresh.status_label(now), "refresh_required");
        assert!(req_refresh.needs_refresh(now));

        // Expiring soon (within REFRESH_LEEWAY_SECS = 120s)
        let soon = base(Some(now + 90), Some("at-1"), Some("rt-1"));
        assert_eq!(soon.status_label(now), "expiring_soon");
        assert_eq!(soon.expires_in_seconds(now), Some(90));
        assert!(soon.needs_refresh(now));
        assert_eq!(
            OAuthRefreshHealth::default().state_label(&soon, now),
            "expiring_soon"
        );

        // Valid (> 120s remaining)
        let valid = base(Some(now + 3600), Some("at-1"), Some("rt-1"));
        assert_eq!(valid.status_label(now), "valid");
        assert_eq!(valid.expires_in_seconds(now), Some(3600));
        let pub_j = valid.public_json_at(now);
        assert_eq!(pub_j["expires_in_seconds"], 3600);
        assert_eq!(pub_j["import_source"], "codex");

        // Expired without refresh token -> relogin_required
        let exp_manual = base(Some(now - 300), Some("at-1"), None);
        assert_eq!(exp_manual.status_label(now), "expired");
        assert_eq!(exp_manual.expires_in_seconds(now), Some(-300));
        assert_eq!(
            OAuthRefreshHealth::default().state_label(&exp_manual, now),
            "relogin_required"
        );

        // Refresh health error classification never leaks secrets
        let err_invalid_grant =
            "OAuth token refresh rejected (HTTP 400 (invalid_grant)). Run `codex login`.";
        assert_eq!(
            classify_refresh_error_code(err_invalid_grant),
            "invalid_grant"
        );
        assert_eq!(
            classify_refresh_error_code("OAuth token refresh request failed (network/timeout)."),
            "timeout"
        );
        let failed_health = OAuthRefreshHealth {
            success_count: 1,
            failure_count: 1,
            last_refresh_unix_ms: Some(1_800_000_000_000),
            last_refresh_ok: Some(false),
            last_http_status: Some(400),
            last_error_code: Some("invalid_grant".into()),
        };
        assert_eq!(failed_health.state_label(&valid, now), "relogin_required");

        // L1: HTTP 401 with non-invalid_grant error code (e.g. invalid_token or custom code) -> relogin_required
        let err_401_invalid_token =
            "OAuth token refresh rejected (HTTP 401 (invalid_token)). Run `codex login`.";
        assert_eq!(parse_refresh_http_status(err_401_invalid_token), Some(401));
        assert_eq!(
            classify_refresh_error_code(err_401_invalid_token),
            "invalid_token"
        );
        let auth_401_custom = OAuthRefreshHealth {
            last_http_status: Some(401),
            last_error_code: Some("session_revoked".into()),
            ..failed_health.clone()
        };
        assert_eq!(auth_401_custom.state_label(&valid, now), "relogin_required");
        let auth_401_invalid_token = OAuthRefreshHealth {
            last_http_status: None,
            last_error_code: Some("invalid_token".into()),
            ..failed_health.clone()
        };
        assert_eq!(
            auth_401_invalid_token.state_label(&valid, now),
            "relogin_required"
        );

        let degraded = OAuthRefreshHealth {
            last_http_status: Some(503),
            last_error_code: Some("timeout".into()),
            ..failed_health
        };
        assert_eq!(degraded.state_label(&valid, now), "degraded");
        let healthy = OAuthRefreshHealth {
            success_count: 2,
            failure_count: 0,
            last_refresh_unix_ms: Some(1_800_000_000_000),
            last_refresh_ok: Some(true),
            last_http_status: None,
            last_error_code: None,
        };
        assert_eq!(healthy.state_label(&valid, now), "healthy");

        // Unsafe import_source values (paths, emails) are rejected by sanitizer
        assert_eq!(
            sanitize_import_source(Some("/Users/alice/.codex/auth.json")),
            None
        );
        assert_eq!(sanitize_import_source(Some("alice@corp.invalid")), None);
        assert_eq!(
            sanitize_import_source(Some("magpie")),
            Some("magpie".into())
        );
    }

    #[test]
    fn error_code_sanitizer_and_scrubber_never_leak_tokens() {
        let cfg = OAuthConfig {
            provider: OAuthProviderKind::Gemini,
            access_token: Some("ya29.super-secret-access-token".into()),
            refresh_token: Some("rt-secret-refresh-98765".into()),
            id_token: Some("eyJsecret.id.tok".into()),
            account_id: Some("acct-secret-id-42".into()),
            client_id: Some("client-123".into()),
            client_secret: Some("GOCSPX-secret-client-val".into()),
            token_url: None,
            expires_at_unix_s: None,
            plan: None,
            import_source: Some("gemini".into()),
            extra: BTreeMap::new(),
        };

        assert_eq!(
            sanitize_oauth_error_code("invalid_grant", &cfg).as_deref(),
            Some("invalid_grant")
        );
        assert_eq!(
            sanitize_oauth_error_code("rt-secret-refresh-98765", &cfg),
            None
        );
        assert_eq!(
            sanitize_oauth_error_code("GOCSPX-secret-client-val", &cfg),
            None
        );
        assert_eq!(sanitize_oauth_error_code("acct-secret-id-42", &cfg), None);
        assert_eq!(sanitize_oauth_error_code("sk-ant-oat01-abc", &cfg), None);

        let scrubbed = scrub_oauth_secrets(
            "failed for rt-secret-refresh-98765 and GOCSPX-secret-client-val".into(),
            &cfg,
        );
        assert!(!scrubbed.contains("rt-secret-refresh-98765"));
        assert!(!scrubbed.contains("GOCSPX-secret-client-val"));
        assert!(scrubbed.contains("[REDACTED]"));
    }

    #[test]
    fn parses_float_and_string_epochs_and_preserves_extra_fields() {
        let doc = json!({
            "claudeAiOauth": {
                "accessToken": "sk-ant-oat-float",
                "refreshToken": "sk-ant-ort-float",
                "expiresAt": 1_900_000_000_000.5,
                "subscriptionType": "pro"
            }
        });
        let cfg = parse_claude_credentials_value(&doc).unwrap();
        assert_eq!(cfg.expires_at_unix_s, Some(1_900_000_000));

        let with_extra: OAuthConfig = serde_json::from_value(json!({
            "provider": "codex",
            "access_token": "tok-1",
            "refresh_token": "rt-1",
            "custom_org_meta": "keep-me"
        }))
        .unwrap();
        assert_eq!(with_extra.extra["custom_org_meta"], "keep-me");
        let serialized: Value = serde_json::to_value(&with_extra).unwrap();
        assert_eq!(serialized["custom_org_meta"], "keep-me");
        // Public JSON must NEVER expose unknown extra fields.
        let pub_json = with_extra.public_json();
        assert!(pub_json.get("custom_org_meta").is_none());
    }

    #[test]
    fn cache_detects_external_reimport_even_with_shorter_expiry() {
        let now = now_unix_s();
        let mgr = OAuthManager::new(None);
        let old = OAuthConfig {
            provider: OAuthProviderKind::Codex,
            access_token: Some(fake_jwt(json!({"exp": now + 7200}))),
            refresh_token: Some("rt-old".into()),
            id_token: None,
            account_id: None,
            client_id: None,
            client_secret: None,
            token_url: None,
            expires_at_unix_s: Some(now + 7200),
            plan: None,
            import_source: Some("codex".into()),
            extra: BTreeMap::new(),
        };
        assert_eq!(
            mgr.current_config("codex-oauth", &old)
                .refresh_token
                .as_deref(),
            Some("rt-old")
        );

        // External re-import with shorter expiry (now + 1800 < now + 7200)
        let reimported = OAuthConfig {
            access_token: Some(fake_jwt(json!({"exp": now + 1800}))),
            refresh_token: Some("rt-reimported".into()),
            expires_at_unix_s: Some(now + 1800),
            ..old
        };
        assert_eq!(
            mgr.current_config("codex-oauth", &reimported)
                .refresh_token
                .as_deref(),
            Some("rt-reimported")
        );
    }

    #[test]
    fn readonly_registry_never_evicts_persisted_sig_across_many_refreshes() {
        let now = now_unix_s();
        let disk_cfg = OAuthConfig {
            provider: OAuthProviderKind::Codex,
            access_token: Some(fake_jwt(json!({"exp": now + 60}))),
            refresh_token: Some("rt-disk-0".into()),
            id_token: None,
            account_id: None,
            client_id: None,
            client_secret: None,
            token_url: None,
            expires_at_unix_s: Some(now + 60),
            plan: None,
            import_source: Some("codex".into()),
            extra: BTreeMap::new(),
        };

        // Simulate 10 consecutive in-memory token refreshes while magpie.json on disk
        // remains read-only and still holds `disk_cfg` (rt-disk-0).
        let mut entry = CachedOAuthEntry::from_config(disk_cfg.clone());
        for i in 1..=10u64 {
            let next_cfg = OAuthConfig {
                access_token: Some(fake_jwt(json!({"exp": now + 3600 + i * 60}))),
                refresh_token: Some(format!("rt-mem-{i}")),
                expires_at_unix_s: Some(now + 3600 + i * 60),
                ..disk_cfg.clone()
            };
            entry = CachedOAuthEntry::from_refreshed(next_cfg, &entry, &entry.config);
            assert!(
                entry.known_registry_sigs.len() <= 4,
                "known_registry_sigs must stay bounded (got {})",
                entry.known_registry_sigs.len()
            );
            assert!(
                entry.matches_or_supersedes(&disk_cfg),
                "stale read-only disk sig must still be superseded after refresh #{i}"
            );
        }

        // Verify OAuthManager keeps the latest in-memory token without churning back to disk_cfg.
        let mgr = OAuthManager::new(None);
        mgr.cache
            .write()
            .unwrap()
            .insert("codex-oauth".to_owned(), Arc::new(entry));
        assert_eq!(
            mgr.current_config("codex-oauth", &disk_cfg)
                .refresh_token
                .as_deref(),
            Some("rt-mem-10")
        );

        // An actual external re-import with unseen credentials must still supersede.
        let external = OAuthConfig {
            access_token: Some(fake_jwt(json!({"exp": now + 9000}))),
            refresh_token: Some("rt-external-new".into()),
            expires_at_unix_s: Some(now + 9000),
            ..disk_cfg
        };
        assert_eq!(
            mgr.current_config("codex-oauth", &external)
                .refresh_token
                .as_deref(),
            Some("rt-external-new")
        );
    }

    fn expired_grant(url: &str, account: &str) -> OAuthConfig {
        serde_json::from_value(json!({
            "provider":"codex", "token_url":url, "account_id":account,
            "access_token":"stale", "refresh_token":format!("rt-{account}"),
            "expires_at_unix_s":1
        }))
        .unwrap()
    }

    fn save_grants(path: &Path, grants: &[(&str, &OAuthConfig)]) {
        registry::update_at(path, |reg| {
            for &(name, cfg) in grants {
                reg.providers.insert(
                    name.to_owned(),
                    provider_from_oauth(name.into(), cfg.clone(), None, None)?,
                );
            }
            Ok((true, ()))
        })
        .unwrap();
    }

    #[test]
    fn reimport_and_removal_retire_only_unused_idle_grants() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("magpie.json");
        let grant = |n: usize| expired_grant("http://localhost/token", &n.to_string());
        let lock_path = |n| registry::renewal_lock_path(&path, &grant(n).refresh_owner("a"));
        save_grants(&path, &[("a", &grant(5)), ("b", &grant(5))]);
        drop(
            registry::try_subscription_lease(&path, "a")
                .unwrap()
                .unwrap(),
        );
        save_grants(&path, &[("a", &grant(6))]);
        assert!(lock_path(5).exists(), "b still references the grant");
        let busy = registry::try_subscription_lease(&path, "a")
            .unwrap()
            .unwrap();
        registry::update_at(&path, |reg| {
            reg.providers.remove("a");
            reg.providers.remove("b");
            Ok((true, ()))
        })
        .unwrap();
        assert!(!lock_path(5).exists());
        assert!(
            lock_path(6).exists(),
            "in-flight lease must survive deletion"
        );
        let probe = registry::open_renewal_lock(&path, &busy.1).unwrap();
        assert!(fs2::FileExt::try_lock_exclusive(&probe).is_err());
        drop((probe, busy));
    }

    #[test]
    fn failed_registry_save_keeps_removed_grant_lock() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("magpie.json");
        let cfg = expired_grant("http://localhost/token", "one");
        save_grants(&path, &[("a", &cfg)]);
        drop(
            registry::try_subscription_lease(&path, "a")
                .unwrap()
                .unwrap(),
        );
        let lock = registry::renewal_lock_path(&path, &cfg.refresh_owner("a"));
        // Fail after mutation and preflight, even when running as root.
        let backup = tmp.path().join("backup");
        let result = registry::update_at(&path, |reg| {
            reg.providers.remove("a");
            fs::rename(&path, &backup).unwrap();
            fs::create_dir(&path).unwrap();
            Ok((true, ()))
        });
        assert!(result.is_err());
        assert!(lock.exists());
        fs::remove_dir(&path).unwrap();
        fs::rename(backup, &path).unwrap();
        assert!(
            registry::try_subscription_lease(&path, "a")
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn owner_is_private_and_scoped_to_a_client_grant() {
        let cfg = expired_grant("http://localhost/token", "one");
        let key = cfg.refresh_owner("alias-a");
        assert!(!key.contains("one"));
        let mut alias = cfg.clone();
        alias.access_token = None;
        alias.account_id = None;
        assert_eq!(key, alias.refresh_owner("alias-b"));
        for field in ["client_id", "token_url", "refresh_token"] {
            let mut other = serde_json::to_value(&cfg).unwrap();
            other[field] = json!("different");
            assert_ne!(
                key,
                serde_json::from_value::<OAuthConfig>(other)
                    .unwrap()
                    .refresh_owner("alias-a")
            );
        }
    }

    #[test]
    fn rotation_skips_only_the_alias_reimported_during_exchange() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("magpie.json");
        let old = expired_grant("http://localhost/token", "shared");
        let snapshot =
            HashMap::from([("a".to_owned(), old.clone()), ("b".to_owned(), old.clone())]);
        let mut external = old.clone();
        external.expires_at_unix_s = Some(now_unix_s() + 7200);
        save_grants(&path, &[("a", &old), ("b", &external)]);
        let mut rotated = old;
        rotated.access_token = Some("winner".into());
        rotated.refresh_token = Some("next".into());
        let lease = registry::try_subscription_lease(&path, "a")
            .unwrap()
            .unwrap();
        let lock = registry::renewal_lock_path(&path, &lease.1);
        let saved =
            persist_refreshed_oauth_checked(&path, snapshot, &rotated, Some(lease)).unwrap();
        assert!(lock.exists(), "the skipped alias still needs its lease");
        assert_eq!(saved.len(), 1);
        assert!(saved.contains_key("a"));
        let reg = registry::load_from_path(&path).unwrap();
        assert!(
            CredentialSig::from_cfg(&external).matches(reg.providers["b"].oauth.as_ref().unwrap())
        );
        assert!(
            CredentialSig::from_cfg(&rotated).matches(reg.providers["a"].oauth.as_ref().unwrap())
        );
    }

    #[tokio::test]
    async fn failed_refresh_is_shared_per_grant_across_aliases() {
        use axum::{Json, Router};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/token", listener.local_addr().unwrap());
        let hits = Arc::new(Mutex::new(Vec::new()));
        let calls = hits.clone();
        let app = Router::new().fallback(move |Json(body): Json<Value>| {
            calls.lock().unwrap().push(body["refresh_token"].clone());
            async { axum::http::StatusCode::SERVICE_UNAVAILABLE }
        });
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        for shared in [true, false] {
            let manager = OAuthManager::new(None);
            let a = expired_grant(&url, "a");
            let mut b = expired_grant(&url, "b");
            if shared {
                b.refresh_token.clone_from(&a.refresh_token);
            }
            b.access_token = Some("other-stale".into());
            let refresh = |i| {
                let (name, cfg) = if i % 2 == 0 { ("a", &a) } else { ("b", &b) };
                manager.ensure_fresh_with_timeout(&client, name, cfg, REFRESH_TIMEOUT)
            };
            let results = futures_util::future::join_all((0..64).map(refresh)).await;
            for result in results {
                assert!(matches!(result, Err(ref e) if e.contains("HTTP 503")));
            }
            // Both late arrivals have missed the flight, regardless of scheduling.
            for i in 0..2 {
                assert!(matches!(refresh(i).await, Err(ref e) if e.contains("HTTP 503")));
            }
            let mut calls = hits.lock().unwrap();
            calls.sort_by_key(Value::to_string);
            assert_eq!(
                *calls,
                if shared {
                    vec![json!("rt-a")]
                } else {
                    vec![json!("rt-a"), json!("rt-b")]
                }
            );
            calls.clear();
        }
        server.abort();
    }

    #[tokio::test]
    async fn memory_only_aliases_join_one_flight_and_keep_metadata() {
        use axum::{Json, Router};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/token", listener.local_addr().unwrap());
        let hits = Arc::new(AtomicUsize::new(0));
        let count = hits.clone();
        let app = Router::new().fallback(move || {
            count.fetch_add(1, Ordering::SeqCst);
            async {
                Json(json!({"access_token":"winner","refresh_token":"next","expires_in":3600}))
            }
        });
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let manager = OAuthManager::new(None);
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let a = expired_grant(&url, "one");
        let mut b = a.clone();
        b.extra.insert("custom".into(), json!("keep"));
        let (x, y) = tokio::join!(
            manager.ensure_fresh_with_timeout(&client, "a", &a, REFRESH_TIMEOUT),
            manager.ensure_fresh_with_timeout(&client, "b", &b, REFRESH_TIMEOUT)
        );
        assert_eq!(x.unwrap().effective_access_token(), Some("winner"));
        assert_eq!(y.unwrap().extra["custom"], "keep");
        assert_eq!(
            manager.current_config("b", &b).refresh_token.as_deref(),
            Some("next")
        );
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        server.abort();
    }

    #[tokio::test]
    async fn rotating_grant_retires_sidecars_only_after_commit() {
        use axum::{Json, Router};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/token", listener.local_addr().unwrap());
        let app = Router::new().fallback(|Json(body): Json<Value>| async move {
            let next = body["refresh_token"].as_str().unwrap().strip_prefix("rt-").unwrap().parse::<usize>().unwrap() + 1;
            Json(json!({"access_token":format!("access-{next}"),"refresh_token":format!("rt-{next}"),"expires_in":3600}))
        });
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("magpie.json");
        let mut cfg = expired_grant(&url, "0");
        save_grants(&path, &[("alias-a", &cfg), ("alias-b", &cfg)]);
        let manager = OAuthManager::new(Some(path.clone()));
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        for n in 1..=41 {
            let name = if n % 2 == 0 { "alias-a" } else { "alias-b" };
            let stale = cfg;
            cfg = manager
                .refresh_provider_with_timeout(&client, name, &stale, None, true, REFRESH_TIMEOUT)
                .await
                .unwrap();
            assert_eq!(cfg.refresh_token, Some(format!("rt-{n}")));
            let disk = registry::load_from_path(&path).unwrap();
            for alias in ["alias-a", "alias-b"] {
                // A late request using either pre-rotation snapshot must not
                // republish the old refresh token over the committed one.
                assert_eq!(
                    manager.current_config(alias, &stale).refresh_token,
                    cfg.refresh_token
                );
                assert!(
                    CredentialSig::from_cfg(&cfg)
                        .matches(disk.providers[alias].oauth.as_ref().unwrap())
                );
            }
            // A late gateway with a stale snapshot must not recreate the old sidecar.
            let late = OAuthManager::new(Some(path.clone()));
            let adopted = late
                .refresh_provider_with_timeout(
                    &client,
                    name,
                    &stale,
                    stale.effective_access_token(),
                    false,
                    REFRESH_TIMEOUT,
                )
                .await
                .unwrap();
            assert_eq!(adopted.refresh_token, cfg.refresh_token);
            let current = registry::renewal_lock_path(&path, &cfg.refresh_owner(name));
            for entry in fs::read_dir(tmp.path()).unwrap() {
                let entry = entry.unwrap();
                let file = entry.file_name();
                let file = file.to_string_lossy();
                if file.starts_with("oauth-") && file.ends_with(".lock") {
                    assert_eq!(entry.path(), current, "retired lock survived round {n}");
                }
            }
        }
        server.abort();
    }

    #[tokio::test]
    async fn independent_grants_meet_at_token_endpoint() {
        use axum::{Json, Router};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/token", listener.local_addr().unwrap());
        let barrier = Arc::new(tokio::sync::Barrier::new(2));
        let app = Router::new().fallback(move |Json(body): Json<Value>| {
            let barrier = barrier.clone();
            async move {
                barrier.wait().await;
                Json(json!({"access_token":format!("fresh-{}",body["refresh_token"].as_str().unwrap()),"expires_in":3600}))
            }
        });
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("magpie.json");
        let a = expired_grant(&url, "one");
        let b = expired_grant(&url, "two");
        save_grants(&path, &[("a", &a), ("b", &b)]);
        let manager = OAuthManager::new(Some(path));
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let limit = Duration::from_secs(5);
        let (x, y) = tokio::join!(
            manager.ensure_fresh_with_timeout(&client, "a", &a, limit),
            manager.ensure_fresh_with_timeout(&client, "b", &b, limit)
        );
        assert_eq!(x.unwrap().effective_access_token(), Some("fresh-rt-one"));
        assert_eq!(y.unwrap().effective_access_token(), Some("fresh-rt-two"));
        server.abort();
    }

    #[tokio::test]
    async fn waiter_adopts_external_rotation_before_exchange() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/token", listener.local_addr().unwrap());
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("magpie.json");
        let stale = expired_grant(&url, "one");
        save_grants(&path, &[("alias-b", &stale)]);
        let lease = registry::open_renewal_lock(&path, &stale.refresh_owner("alias-a")).unwrap();
        fs2::FileExt::lock_exclusive(&lease).unwrap();
        let manager = OAuthManager::new(Some(path.clone()));
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let wait =
            manager.ensure_fresh_with_timeout(&client, "alias-b", &stale, Duration::from_secs(5));
        tokio::pin!(wait);
        tokio::select! {
            _ = listener.accept() => panic!("exchanged before lock"),
            _ = &mut wait => panic!("did not wait"),
            _ = tokio::time::sleep(Duration::from_millis(100)) => {}
        }
        let mut fresh = stale.clone();
        fresh.access_token = Some("external".into());
        fresh.refresh_token = Some("external-next".into());
        fresh.expires_at_unix_s = Some(now_unix_s() + 3600);
        save_grants(&path, &[("alias-b", &fresh)]);
        let bytes = fs::read(&path).unwrap();
        drop(lease);
        tokio::select! {
            _ = listener.accept() => panic!("redundant exchange"),
            result = wait => assert!(CredentialSig::from_cfg(&fresh).matches(&result.unwrap()))
        }
        assert_eq!(bytes, fs::read(path).unwrap());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn readonly_recovery_persists_immediately_and_external_import_never_clobbered() {
        use axum::{Json, Router, body::to_bytes, extract::Request, routing::post};
        use std::os::unix::fs::PermissionsExt;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct RestorePerms(Vec<(PathBuf, u32)>);
        impl Drop for RestorePerms {
            fn drop(&mut self) {
                for (p, mode) in self.0.iter().rev() {
                    let _ = fs::set_permissions(p, fs::Permissions::from_mode(*mode));
                }
            }
        }

        let counter = Arc::new(AtomicUsize::new(0));
        let seen_rts: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        type PauseHook = (
            tokio::sync::oneshot::Sender<()>,
            tokio::sync::oneshot::Receiver<()>,
        );
        let pause_gate: Arc<Mutex<Option<PauseHook>>> = Arc::new(Mutex::new(None));

        let c = Arc::clone(&counter);
        let rts = Arc::clone(&seen_rts);
        let gate = Arc::clone(&pause_gate);
        let app = Router::new().route(
            "/oauth/token",
            post(move |req: Request| {
                let c = Arc::clone(&c);
                let rts = Arc::clone(&rts);
                let gate = Arc::clone(&gate);
                async move {
                    let body = to_bytes(req.into_body(), 16 * 1024).await.unwrap();
                    let body_str = String::from_utf8_lossy(&body);
                    let rt = body_str
                        .split('&')
                        .find_map(|kv| kv.strip_prefix("refresh_token="))
                        .unwrap_or("")
                        .to_owned();
                    rts.lock().unwrap().push(rt);
                    let maybe_hook = gate.lock().unwrap().take();
                    if let Some((arrived_tx, release_rx)) = maybe_hook {
                        let _ = arrived_tx.send(());
                        let _ = release_rx.await;
                    }
                    let n = c.fetch_add(1, Ordering::SeqCst) + 1;
                    Json(json!({
                        "access_token": format!("tok-mem-{n}"),
                        "refresh_token": format!("rt-mem-{n}"),
                        "expires_in": 3600
                    }))
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let tmp = tempfile::tempdir().unwrap();
        let cfg_dir = tmp.path().join("cfg");
        fs::create_dir_all(&cfg_dir).unwrap();
        let reg_path = cfg_dir.join("magpie.json");
        let now = now_unix_s();
        let disk_cfg = OAuthConfig {
            provider: OAuthProviderKind::Gemini,
            access_token: Some("tok-disk-0".into()),
            refresh_token: Some("rt-disk-0".into()),
            id_token: None,
            account_id: None,
            client_id: Some("test-client".into()),
            client_secret: None,
            token_url: Some(format!("http://{addr}/oauth/token")),
            expires_at_unix_s: Some(now.saturating_sub(60)),
            plan: Some("pro".into()),
            import_source: Some("gemini".into()),
            extra: BTreeMap::new(),
        };
        let initial_reg = json!({
            "version": 1,
            "providers": {
                "ro-prov": {
                    "name": "ro-prov",
                    "protocol": "openai",
                    "base_url": "http://127.0.0.1:19991",
                    "auth": "oauth",
                    "models": ["gpt-5.5"],
                    "priority": 10,
                    "weight": 1,
                    "enabled": true,
                    "oauth": disk_cfg,
                }
            },
            "groups": {},
            "agent_routes": {},
            "profiles": {}
        });
        fs::write(&reg_path, serde_json::to_vec_pretty(&initial_reg).unwrap()).unwrap();

        let owner = disk_cfg.refresh_owner("ro-prov");
        drop(registry::open_renewal_lock(&reg_path, &owner).unwrap());
        let lock = registry::renewal_lock_path(&reg_path, &owner);
        let _restore = RestorePerms(vec![(cfg_dir.clone(), 0o700), (reg_path.clone(), 0o600)]);
        fs::set_permissions(&reg_path, fs::Permissions::from_mode(0o444)).unwrap();
        fs::set_permissions(&cfg_dir, fs::Permissions::from_mode(0o555)).unwrap();

        let mgr = OAuthManager::new(Some(reg_path.clone()));
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        // 1. Read-only across 6 refreshes (rt-disk-0 -> rt-mem-1..6).
        for i in 1..=6usize {
            let entry = mgr
                .refresh_entry_with_timeout(
                    &client,
                    "ro-prov",
                    &disk_cfg,
                    None,
                    true,
                    Duration::from_secs(5),
                )
                .await
                .unwrap();
            assert_eq!(
                entry.config.refresh_token.as_deref(),
                Some(format!("rt-mem-{i}").as_str())
            );
            assert!(
                lock.exists(),
                "failed persistence must keep the original lease"
            );
            assert_eq!(
                entry.persisted_registry_sig.refresh_token.as_deref(),
                Some("rt-disk-0"),
                "read-only refresh #{i} must NOT advance persisted_registry_sig"
            );
        }
        let disk_after_ro = registry::load_from_path(&reg_path).unwrap();
        assert_eq!(
            disk_after_ro.providers["ro-prov"]
                .oauth
                .as_ref()
                .unwrap()
                .refresh_token
                .as_deref(),
            Some("rt-disk-0")
        );

        // 2. Restore writable permissions WITHOUT external auth import.
        fs::set_permissions(&cfg_dir, fs::Permissions::from_mode(0o700)).unwrap();
        fs::set_permissions(&reg_path, fs::Permissions::from_mode(0o600)).unwrap();

        // Refresh #7 must persist IMMEDIATELY to magpie.json and advance persisted_registry_sig.
        let entry7 = mgr
            .refresh_entry_with_timeout(
                &client,
                "ro-prov",
                &disk_cfg,
                None,
                true,
                Duration::from_secs(5),
            )
            .await
            .unwrap();
        assert_eq!(entry7.config.refresh_token.as_deref(), Some("rt-mem-7"));
        assert_eq!(
            entry7.persisted_registry_sig.refresh_token.as_deref(),
            Some("rt-mem-7")
        );
        assert!(
            !lock.exists(),
            "first successful commit retires the original lease"
        );
        let disk_after_7 = registry::load_from_path(&reg_path).unwrap();
        assert_eq!(
            disk_after_7.providers["ro-prov"]
                .oauth
                .as_ref()
                .unwrap()
                .refresh_token
                .as_deref(),
            Some("rt-mem-7"),
            "refresh #7 after chmod writable must immediately persist to magpie.json"
        );

        // 3. 6+ more refreshes (#8..#13) persist cleanly and NEVER replay rt-disk-0.
        for i in 8..=13usize {
            let current_disk = registry::load_from_path(&reg_path).unwrap().providers["ro-prov"]
                .oauth
                .clone()
                .unwrap();
            let entry = mgr
                .refresh_entry_with_timeout(
                    &client,
                    "ro-prov",
                    &current_disk,
                    None,
                    true,
                    Duration::from_secs(5),
                )
                .await
                .unwrap();
            assert_eq!(
                entry.config.refresh_token.as_deref(),
                Some(format!("rt-mem-{i}").as_str())
            );
            assert_eq!(
                entry.persisted_registry_sig.refresh_token.as_deref(),
                Some(format!("rt-mem-{i}").as_str())
            );
        }
        let disk_after_13 = registry::load_from_path(&reg_path).unwrap();
        assert_eq!(
            disk_after_13.providers["ro-prov"]
                .oauth
                .as_ref()
                .unwrap()
                .refresh_token
                .as_deref(),
            Some("rt-mem-13")
        );
        let all_rts = seen_rts.lock().unwrap().clone();
        assert_eq!(all_rts.len(), 13);
        assert_eq!(all_rts[0], "rt-disk-0");
        assert!(
            !all_rts[1..].iter().any(|rt| rt == "rt-disk-0"),
            "stale rt-disk-0 was replayed after initial refresh: {all_rts:?}"
        );

        // 4. Genuine concurrent external auth import while refresh #14 is in-flight
        //    must NOT be clobbered, and must NOT falsely advance persisted_registry_sig.
        let (arrived_tx, arrived_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel();
        *pause_gate.lock().unwrap() = Some((arrived_tx, release_rx));

        let mgr = Arc::new(mgr);
        let mgr_bg = Arc::clone(&mgr);
        let client_bg = client.clone();
        let disk_13 = disk_after_13.providers["ro-prov"].oauth.clone().unwrap();
        let refresh_handle = tokio::spawn(async move {
            mgr_bg
                .refresh_entry_with_timeout(
                    &client_bg,
                    "ro-prov",
                    &disk_13,
                    None,
                    true,
                    Duration::from_secs(5),
                )
                .await
        });

        // Wait until refresh #14 is mid-flight at the token endpoint.
        arrived_rx.await.unwrap();

        // Simulate concurrent external `magpie-rust auth import` writing fresh credentials to disk.
        registry::update_at(&reg_path, |reg| {
            let oauth = reg
                .providers
                .get_mut("ro-prov")
                .unwrap()
                .oauth
                .as_mut()
                .unwrap();
            oauth.access_token = Some("tok-external-import".into());
            oauth.refresh_token = Some("rt-external-import".into());
            oauth.expires_at_unix_s = Some(now + 7200);
            Ok((true, ()))
        })
        .unwrap();

        // Let refresh #14 finish and attempt persistence.
        let _ = release_tx.send(());
        let entry14 = refresh_handle.await.unwrap().unwrap();
        assert_eq!(entry14.config.refresh_token.as_deref(), Some("rt-mem-14"));
        assert_eq!(
            entry14.persisted_registry_sig.refresh_token.as_deref(),
            Some("rt-mem-13"),
            "skipped persist due to external auth import must NOT advance persisted_registry_sig"
        );

        // Disk MUST still hold the external auth import untouched.
        let disk_after_race = registry::load_from_path(&reg_path).unwrap();
        let external_on_disk = disk_after_race.providers["ro-prov"].oauth.clone().unwrap();
        assert_eq!(
            external_on_disk.refresh_token.as_deref(),
            Some("rt-external-import"),
            "concurrent external auth import was clobbered!"
        );
        // Subsequent lookup seeing the reloaded registry adopts the external import cleanly.
        assert_eq!(
            mgr.current_config("ro-prov", &external_on_disk)
                .refresh_token
                .as_deref(),
            Some("rt-external-import")
        );
    }
}
