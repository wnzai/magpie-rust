//! Multi-provider pool, routing groups, agent bindings, and named scene profiles.
//!
//! Stored in `magpie.json` next to `magpie-rust.env` so `--home` and `MAGPIE_RUST_CONFIG`
//! isolate everything automatically. Inline API keys are never exposed in
//! status endpoints, CLI listings, or stderr logs.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::{self, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use clap::{Args, Subcommand, ValueEnum};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json, value::RawValue};

use crate::{setup, upstream_url};

mod edit;
pub(crate) use edit::codex_catalog::import_codex;

const SCHEMA_VERSION: u32 = 1;
const AGENTS: &[&str] = &["claude", "codex", "opencode", "gemini"];

fn default_version() -> u32 {
    SCHEMA_VERSION
}

fn default_priority() -> u32 {
    100
}

fn default_weight() -> u32 {
    1
}

fn default_enabled() -> bool {
    true
}

fn default_strategy() -> GroupStrategy {
    GroupStrategy::Failover
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum Protocol {
    /// Anthropic Messages API (/v1/messages, x-api-key).
    Anthropic,
    /// OpenAI Chat Completions compatible API (/v1/chat/completions, Bearer).
    Openai,
    /// OpenAI Responses API (/v1/responses, Bearer).
    OpenaiResponses,
}

impl Protocol {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::Openai => "openai",
            Self::OpenaiResponses => "openai-responses",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum AuthMode {
    /// Use configured api_key_env / api_key (default).
    #[default]
    ApiKey,
    /// Forward the client's own Authorization / x-api-key header verbatim to this
    /// same-protocol upstream without storing or logging credentials.
    Passthrough,
    /// Use imported official subscription OAuth credentials with pure-Rust auto-refresh.
    Oauth,
}

impl AuthMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ApiKey => "api-key",
            Self::Passthrough => "passthrough",
            Self::Oauth => "oauth",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum QuotaReset {
    /// Resets daily at 00:00:00 UTC.
    Daily,
    /// Resets weekly on Monday at 00:00:00 UTC.
    Weekly,
    /// Resets monthly on the 1st at 00:00:00 UTC.
    Monthly,
}

impl QuotaReset {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Monthly => "monthly",
        }
    }

    pub fn window(self, now_ms: u128) -> (u128, u128) {
        match self {
            Self::Daily => crate::share::utc_day_window(now_ms),
            Self::Weekly => crate::share::utc_week_window(now_ms),
            Self::Monthly => crate::share::utc_month_window(now_ms),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotaGroup {
    pub name: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub used: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remaining: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
}

impl QuotaGroup {
    /// Safe redacted JSON view (never leaks raw header values).
    pub fn public_json(&self) -> Value {
        json!({
            "name": self.name,
            "url": self.url,
            "used": self.used,
            "limit": self.limit,
            "remaining": self.remaining,
            "unit": self.unit,
            "method": self.method.as_deref().unwrap_or("GET"),
        })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderPrivacy {
    /// Inherit the global gateway privacy setting (default).
    #[default]
    Inherit,
    /// Skip privacy redaction and restoration when dispatching to this trusted provider.
    Off,
}

impl ProviderPrivacy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Inherit => "inherit",
            Self::Off => "off",
        }
    }

    pub fn is_default(&self) -> bool {
        *self == Self::Inherit
    }

    pub fn skips_redaction(self) -> bool {
        self == Self::Off
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Provider {
    pub name: String,
    pub protocol: Protocol,
    pub base_url: String,
    #[serde(default)]
    pub auth: AuthMode,
    #[serde(default, alias = "magpieUserAgent")]
    pub magpie_user_agent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub api_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_env: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oauth: Option<crate::oauth::OAuthConfig>,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub model_caps: BTreeMap<String, crate::model_caps::ModelCaps>,
    #[serde(default = "default_priority")]
    pub priority: u32,
    #[serde(default = "default_weight")]
    pub weight: u32,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    /// Optional token allowance per reset window (used by `routing=pace`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_limit: Option<u64>,
    /// Reset cadence for `quota_limit` (`daily`, `weekly`, or `monthly`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quota_reset: Option<QuotaReset>,
    /// Optional upstream quota/balance probes (e.g. imported from original Magpie `quotaGroups`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quota_groups: Vec<QuotaGroup>,
    /// Per-provider privacy policy (`inherit` follows global privacy; `off` exempts a trusted provider).
    #[serde(default, skip_serializing_if = "ProviderPrivacy::is_default")]
    pub privacy: ProviderPrivacy,
}

fn resolve_key_spec(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(env_ref) = trimmed
        .strip_prefix("env:")
        .or_else(|| trimmed.strip_prefix('$'))
    {
        let env_ref = env_ref.trim();
        if env_ref.is_empty() {
            return None;
        }
        return std::env::var(env_ref)
            .ok()
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty());
    }
    Some(trimmed.to_owned())
}

impl Provider {
    /// Resolves all configured runtime API keys in deterministic failover order
    /// (deduplicated): `api_key_env`, `api_key`, then each entry in `api_keys`.
    /// Passthrough providers never supply stored keys.
    pub fn resolve_api_keys(&self) -> Vec<String> {
        if matches!(self.auth, AuthMode::Passthrough | AuthMode::Oauth) {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut push_unique = |val: String| {
            if !val.is_empty() && !out.iter().any(|existing| existing == &val) {
                out.push(val);
            }
        };
        if let Some(env_name) = self.api_key_env.as_deref().filter(|s| !s.is_empty())
            && let Ok(val) = std::env::var(env_name)
        {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                push_unique(trimmed.to_owned());
            }
        }
        if let Some(val) = self.api_key.as_deref().and_then(resolve_key_spec) {
            push_unique(val);
        }
        for extra in &self.api_keys {
            if let Some(val) = resolve_key_spec(extra) {
                push_unique(val);
            }
        }
        out
    }

    /// Resolves the primary runtime API key (first entry of `resolve_api_keys`).
    pub fn resolve_api_key(&self) -> Option<String> {
        self.resolve_api_keys().into_iter().next()
    }

    /// Count of configured (non-empty) key entries without exposing values.
    pub fn configured_key_count(&self) -> usize {
        if matches!(self.auth, AuthMode::Passthrough | AuthMode::Oauth) {
            return 0;
        }
        let mut seen = Vec::new();
        let mut push = |raw: &str| {
            let t = raw.trim();
            if !t.is_empty() && !seen.iter().any(|s| s == t) {
                seen.push(t.to_owned());
            }
        };
        if let Some(env_name) = self.api_key_env.as_deref().filter(|s| !s.trim().is_empty()) {
            push(&format!("env:{}", env_name.trim()));
        }
        if let Some(k) = self.api_key.as_deref() {
            push(k);
        }
        for k in &self.api_keys {
            push(k);
        }
        seen.len()
    }

    pub fn parsed_url(&self) -> Option<Url> {
        upstream_url(&self.base_url).ok()
    }

    pub fn is_loopback(&self) -> bool {
        self.parsed_url().is_some_and(|url| {
            let Some(host) = url.host_str() else {
                return false;
            };
            let trimmed = host.trim_start_matches('[').trim_end_matches(']');
            trimmed.eq_ignore_ascii_case("localhost")
                || trimmed
                    .parse::<std::net::IpAddr>()
                    .is_ok_and(|ip| ip.is_loopback())
        })
    }

    /// Safe redacted JSON view (never leaks raw API keys or OAuth tokens).
    pub fn public_json(&self) -> Value {
        let resolved_keys = self.resolve_api_keys();
        let has_inline = self
            .api_key
            .as_deref()
            .is_some_and(|k| !k.trim().is_empty())
            || self.api_keys.iter().any(|k| !k.trim().is_empty());
        let oauth_pub = self
            .oauth
            .as_ref()
            .map(crate::oauth::OAuthConfig::public_json);
        let oauth_configured = self
            .oauth
            .as_ref()
            .is_some_and(crate::oauth::OAuthConfig::has_credentials);
        let source = if self.auth == AuthMode::Oauth {
            self.oauth
                .as_ref()
                .map(|o| format!("oauth:{}", o.provider.as_str()))
                .unwrap_or_else(|| "oauth".to_owned())
        } else if self.auth == AuthMode::Passthrough {
            "passthrough".to_owned()
        } else if let Some(env_name) = &self.api_key_env {
            format!("env:{env_name}")
        } else if has_inline {
            "inline".to_owned()
        } else {
            "none".to_owned()
        };
        let mut out = json!({
            "name": self.name,
            "protocol": self.protocol.as_str(),
            "auth": self.auth.as_str(),
            "base_url": self.base_url,
            "models": self.models,
            "priority": self.priority,
            "weight": self.weight,
            "enabled": self.enabled,
            "api_key_configured": if self.auth == AuthMode::Oauth { oauth_configured } else { !resolved_keys.is_empty() },
            "api_key_count": resolved_keys.len().max(self.configured_key_count()),
            "api_key_source": source,
            "api_key_env": self.api_key_env,
            "quota_limit": self.quota_limit,
            "quota_reset": self.quota_reset.map(QuotaReset::as_str),
            "magpie_user_agent": self.magpie_user_agent,
            "privacy": self.privacy.as_str(),
            "quota_groups": self.quota_groups.iter().map(QuotaGroup::public_json).collect::<Vec<_>>(),
        });
        if let Some(o) = oauth_pub {
            out["oauth"] = o;
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum GroupStrategy {
    Failover,
    RoundRobin,
    Usage,
    Pace,
    /// Magpie's quota-aware default. It prefers a configured provider with
    /// available quota, then falls back in declaration order.
    Smart,
    #[serde(rename = "reserve/ceiling")]
    #[value(name = "reserve/ceiling")]
    ReserveCeiling,
    #[serde(rename = "reserve/accounts-first")]
    #[value(name = "reserve/accounts-first")]
    ReserveAccountsFirst,
}

struct ReserveRank {
    tier: u8,
    share: Option<(u64, u64)>,
    weight: u32,
    tokens: u64,
}

impl ReserveRank {
    fn compare(&self, other: &Self) -> std::cmp::Ordering {
        self.tier
            .cmp(&other.tier)
            .then_with(|| match (self.share, other.share) {
                (Some((a, b)), Some((c, d))) => {
                    (u128::from(a) * u128::from(d)).cmp(&(u128::from(c) * u128::from(b)))
                }
                (None, Some((used, _))) => 0.cmp(&used),
                (Some((used, _)), None) => used.cmp(&0),
                (None, None) => other
                    .weight
                    .cmp(&self.weight)
                    .then(self.tokens.cmp(&other.tokens)),
            })
    }
}

fn reserve_rank(
    strategy: GroupStrategy,
    ceiling: u8,
    account: bool,
    share: Option<(u64, u64)>,
    weight: u32,
    tokens: u64,
) -> ReserveRank {
    // Stable sort preserves declaration order within the fill tier and on ties.
    let mut rank = ReserveRank {
        tier: 0,
        share: None,
        weight: 0,
        tokens: 0,
    };
    if strategy == GroupStrategy::ReserveCeiling {
        if share.is_some_and(|(used, limit)| {
            u128::from(used) * 100 >= u128::from(limit) * u128::from(ceiling)
        }) {
            rank.tier = 1;
            rank.share = share;
        }
    } else if account {
        // Unknown and measured zero tie only for ordering.
        rank.share = share;
    } else {
        rank.tier = 1;
        rank.weight = weight.max(1);
        rank.tokens = tokens;
    }
    rank
}

impl GroupStrategy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Failover => "failover",
            Self::RoundRobin => "round-robin",
            Self::Usage => "usage",
            Self::Pace => "pace",
            Self::Smart => "smart",
            Self::ReserveCeiling => "reserve/ceiling",
            Self::ReserveAccountsFirst => "reserve/accounts-first",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupTarget {
    pub provider: String,
    pub model: String,
}

impl GroupTarget {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        let Some((provider, model)) = trimmed.split_once('/') else {
            return Err(format!(
                "invalid target '{trimmed}': expected <provider>/<model>"
            ));
        };
        let provider = provider.trim();
        let model = model.trim();
        if provider.is_empty() || model.is_empty() {
            return Err(format!(
                "invalid target '{trimmed}': both provider and model must be non-empty"
            ));
        }
        Ok(Self {
            provider: provider.to_owned(),
            model: model.to_owned(),
        })
    }

    pub fn spec(&self) -> String {
        format!("{}/{}", self.provider, self.model)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    #[serde(default = "default_strategy")]
    pub strategy: GroupStrategy,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reserve_ceiling: Option<u8>,
    /// Magpie-compatible ordered rules. Rules are evaluated only when an
    /// intent is supplied by the caller, preserving legacy routing otherwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<GroupRule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classifier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intent_sure: Option<f64>,
    /// Bare Messages models allowed on this group's first provider when bound to an agent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agent_models: Vec<String>,
    pub targets: Vec<GroupTarget>,
}

/// A deliberately small, wire-compatible subset of Magpie's group rule.
/// Classification is supplied out-of-band (for example by a trusted caller
/// header), so request bodies are never sent to a classifier by the gateway.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupRule {
    #[serde(alias = "use", alias = "target")]
    pub target: String,
    #[serde(default)]
    pub intent: Option<String>,
    #[serde(default)]
    pub more: Vec<String>,
    #[serde(default)]
    pub tokens: Option<u64>,
    #[serde(default)]
    pub images: bool,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub agents: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct RuleContext<'a> {
    pub intent: Option<&'a str>,
    pub tokens: u64,
    pub images: bool,
    pub effort: Option<&'a str>,
    pub agent: Option<&'a str>,
}

impl GroupRule {
    fn matches(&self, ctx: &RuleContext<'_>) -> bool {
        if let Some(intent) = self.intent.as_deref()
            && !ctx.intent.is_some_and(|v| v.eq_ignore_ascii_case(intent))
        {
            return false;
        }
        if let Some(tokens) = self.tokens
            && ctx.tokens < tokens
        {
            return false;
        }
        if self.images && !ctx.images {
            return false;
        }
        if let Some(effort) = self.effort.as_deref()
            && !ctx.effort.is_some_and(|v| v.eq_ignore_ascii_case(effort))
        {
            return false;
        }
        self.agents.is_empty()
            || ctx
                .agent
                .is_some_and(|agent| self.agents.iter().any(|v| v.eq_ignore_ascii_case(agent)))
    }
}

fn preferred_rank(preferred: &[&str], target: &GroupTarget) -> usize {
    let spec = target.spec();
    preferred
        .iter()
        .position(|s| *s == spec)
        .unwrap_or(usize::MAX)
}

impl Group {
    /// Targets named by the first matching rule, in preference order. Rules
    /// apply only to groups with a classifier.
    fn preferred_targets(&self, context: &RuleContext<'_>) -> Option<Vec<&str>> {
        self.classifier.as_ref()?;
        let rule = self.rules.iter().find(|rule| rule.matches(context))?;
        let mut preferred = vec![rule.target.as_str()];
        preferred.extend(rule.more.iter().map(String::as_str));
        Some(preferred)
    }

    fn messages_primary<'a>(
        &'a self,
        reg: &'a Registry,
    ) -> Option<(&'a GroupTarget, &'a Provider)> {
        if self.strategy != GroupStrategy::Failover
            || self.classifier.is_some()
            || !self.rules.is_empty()
            || self.targets.iter().any(|target| target.provider == "group")
        {
            return None;
        }
        let target = self.targets.first()?;
        let provider = reg.providers.get(&target.provider)?;
        (provider.protocol == Protocol::Anthropic).then_some((target, provider))
    }

    fn ceiling(&self) -> u8 {
        self.reserve_ceiling
            .filter(|n| (1..=100).contains(n))
            .unwrap_or(80)
    }
    pub fn public_json(&self) -> Value {
        let mut data = json!({
            "name": self.name,
            "strategy": self.strategy.as_str(),
            "targets": self.targets.iter().map(|t| json!({
                "provider": t.provider,
                "model": t.model,
                "spec": t.spec(),
            })).collect::<Vec<_>>(),
        });
        if self.strategy == GroupStrategy::ReserveCeiling {
            data["reserve_ceiling"] = json!(self.ceiling());
        }
        data
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    #[serde(default)]
    pub agent_routes: BTreeMap<String, String>,
    #[serde(default)]
    pub saved_unix_ms: u128,
}

impl Profile {
    pub fn public_json(&self, active: bool) -> Value {
        json!({
            "name": self.name,
            "active": active,
            "agent_routes": self.agent_routes,
            "saved_unix_ms": self.saved_unix_ms,
        })
    }
}

/// A credential replacement must never inherit the previous account's catalog.
/// This local binding is not emitted by provider list or migration previews.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ImportScope {
    models: std::collections::BTreeSet<String>,
    binding: [u8; 32],
    // A live first import grants only the access token actually checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    checked_token: Option<[u8; 32]>,
    enabled: bool,
}

impl ImportScope {
    fn identity(p: &Provider) -> [u8; 32] {
        // Refreshable credentials are bound by account id, never by login order.
        let account = p.oauth.as_ref().and_then(|o| o.effective_account_id());
        let token = p
            .oauth
            .as_ref()
            .filter(|_| account.is_none())
            .and_then(|o| o.access_token.as_deref());
        hash_bytes(
            &serde_json::to_vec(&(
                &p.base_url,
                p.protocol,
                p.auth,
                &p.api_key,
                &p.api_keys,
                &p.api_key_env,
                account,
                token,
            ))
            .expect("serializable account binding"),
        )
    }
    pub(crate) fn new(p: &Provider) -> Self {
        Self {
            models: p.models.iter().cloned().collect(),
            binding: Self::identity(p),
            checked_token: None,
            enabled: p.enabled,
        }
    }
    pub(crate) fn matches(&self, p: &Provider) -> bool {
        self.binding == Self::identity(p)
            && self.checked_token.is_none_or(|expected| {
                p.oauth
                    .as_ref()
                    .and_then(|o| o.effective_access_token())
                    .is_some_and(|token| hash_bytes(token.as_bytes()) == expected)
            })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Registry {
    #[serde(default = "default_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub providers: BTreeMap<String, Provider>,
    /// Imported access ceilings are independent of the editable picker/catalog.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub imported_scopes: BTreeMap<String, ImportScope>,
    /// Alternate request prefixes for existing providers. Aliases own no credentials.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub provider_aliases: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub plugin_routes: BTreeMap<String, crate::plugin::Route>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub model_pickers: crate::visibility::Rules,
    // Keep the strict Route schema readable by earlier gateways.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub plugin_model_caps: BTreeMap<String, crate::model_caps::ModelCaps>,
    #[serde(default)]
    pub groups: BTreeMap<String, Group>,
    #[serde(default)]
    pub agent_routes: BTreeMap<String, String>,
    #[serde(default)]
    pub profiles: BTreeMap<String, Profile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_profile: Option<String>,
    #[serde(default)]
    pub privacy_enabled: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pricing_overrides: BTreeMap<String, crate::pricing::ModelPrice>,
    #[serde(default)]
    pub share: crate::share::ShareConfig,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub caller_keys: BTreeMap<String, crate::share::CallerKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_proxy: Option<String>,
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            providers: BTreeMap::new(),
            imported_scopes: BTreeMap::new(),
            provider_aliases: BTreeMap::new(),
            plugin_routes: BTreeMap::new(),
            model_pickers: Default::default(),
            plugin_model_caps: BTreeMap::new(),
            groups: BTreeMap::new(),
            agent_routes: BTreeMap::new(),
            profiles: BTreeMap::new(),
            active_profile: None,
            privacy_enabled: false,
            pricing_overrides: BTreeMap::new(),
            share: crate::share::ShareConfig::default(),
            caller_keys: BTreeMap::new(),
            upstream_proxy: None,
        }
    }
}

impl Registry {
    pub(crate) fn permits_imported(&self, name: &str, model: &str) -> bool {
        self.imported_scopes.get(name).is_none_or(|scope| {
            scope.enabled
                && scope.models.contains(model)
                && self
                    .providers
                    .get(name)
                    .is_some_and(|p| p.models.iter().any(|m| m == model) && scope.matches(p))
        })
    }

    /// Both live and offline tests must authorize the same saved account before
    /// resolving any key, constructing a client or opening a usage ledger.
    /// A slot is meaningful only on a concrete provider, never on a group or alias.
    pub(crate) fn authorize_probe(
        &self,
        name: &str,
        requested_model: Option<&str>,
    ) -> Result<(&Provider, String), &'static str> {
        let provider = self
            .providers
            .get(name)
            .filter(|p| p.enabled)
            .ok_or("connection test requires an enabled provider ID")?;
        let requested = requested_model.map(str::trim).filter(|m| !m.is_empty());
        let model = match requested {
            Some(m) => {
                if m.contains('*') {
                    return Err("connection test requires a concrete model ID without wildcards");
                }
                if !provider.models.is_empty() && !provider.models.iter().any(|listed| listed == m)
                {
                    return Err(
                        "connection test requires a model explicitly listed by the provider and permitted for this account",
                    );
                }
                m.to_owned()
            }
            None => {
                if let Some(first) = provider.models.first().filter(|m| !m.trim().is_empty()) {
                    first.trim().to_owned()
                } else if let Some(spec) = preset_spec(name) {
                    spec.default_model.to_owned()
                } else {
                    return Err(
                        "connection test requires --model <model> or a configured model on this provider",
                    );
                }
            }
        };
        if model.contains('*') || !self.permits_imported(name, &model) {
            return Err(
                "connection test requires a model explicitly listed by the provider and permitted for this account",
            );
        }
        Ok((provider, model))
    }

    pub(crate) fn ambiguous_import(&self, model: &str) -> bool {
        let mut found = false;
        let mut scoped = false;
        for p in self
            .providers
            .values()
            .filter(|p| p.enabled && p.models.iter().any(|m| m == model))
        {
            scoped |= self.imported_scopes.contains_key(&p.name);
            if found && scoped {
                return true;
            }
            found = true;
        }
        false
    }

    /// An exact provider entry always wins, including a disabled one.
    pub(crate) fn request_provider_name<'a>(&'a self, prefix: &'a str) -> Option<&'a str> {
        if self.providers.contains_key(prefix) {
            Some(prefix)
        } else {
            self.provider_aliases.get(prefix).map(|target| {
                if target != "group" && self.providers.contains_key(target) {
                    target.as_str()
                } else {
                    // Recognize a stale alias so it fails closed even with a wildcard binding.
                    prefix
                }
            })
        }
    }

    /// Exact menu IDs may opt into a same-model group behind an ordinary
    /// account prefix. A real provider with that prefix still wins.
    pub(crate) fn request_model_group<'a>(
        &'a self,
        id: &str,
    ) -> Option<Result<&'a str, &'static str>> {
        let (prefix, model) = id.split_once('/')?;
        if self.providers.contains_key(prefix) {
            return None;
        }
        let spec = self.provider_aliases.get(id)?;
        Some(
            self.validate_model_group(prefix, model, spec)
                .map(|()| spec.as_str()),
        )
    }

    fn validate_model_group(
        &self,
        prefix: &str,
        model: &str,
        spec: &str,
    ) -> Result<(), &'static str> {
        let invalid = "invalid_model_group_alias";
        let group = spec
            .strip_prefix("group/")
            .and_then(|name| self.groups.get(name))
            .ok_or(invalid)?;
        let primary = self.provider_aliases.get(prefix).ok_or(invalid)?;
        if group.strategy != GroupStrategy::Failover
            || !group.rules.is_empty()
            || group.classifier.is_some()
            || group.targets.len() < 2
            || group.targets[0].provider != *primary
            || group.targets.iter().any(|target| {
                target.provider == "group"
                    || target.model != model
                    || !self
                        .providers
                        .get(&target.provider)
                        .is_some_and(|provider| provider.protocol == Protocol::OpenaiResponses)
            })
        {
            return Err(invalid);
        }
        Ok(())
    }

    /// Highest-priority enabled provider (lowest `priority`, tie-broken by name).
    pub fn primary_provider(&self) -> Option<&Provider> {
        self.providers
            .values()
            .filter(|p| p.enabled)
            .min_by(|a, b| {
                a.priority
                    .cmp(&b.priority)
                    .then_with(|| a.name.cmp(&b.name))
            })
    }

    fn validate_target_spec(&self, agent: &str, spec: &str) -> Result<(), String> {
        let trimmed = spec.trim();
        if let Some(group_name) = trimmed.strip_prefix("group/") {
            if group_name.is_empty() {
                return Err("group name cannot be empty in group/<name>".into());
            }
            if !self.groups.contains_key(group_name) {
                return Err(format!(
                    "unknown route group '{group_name}'. Create it first with `magpie-rust group add {group_name} --models ...`"
                ));
            }
            return Ok(());
        }
        if let Some(id) = trimmed.strip_prefix("plugin/")
            && !self.providers.contains_key("plugin")
        {
            if agent == "gemini" {
                return Err("plugin routes do not support Gemini generateContent".into());
            }
            return if trimmed == spec
                && (crate::plugin::models(self).any(|m| m == id) || crate::plugin::bindable(id))
            {
                Ok(())
            } else {
                Err("unknown plugin model. Check plugin routes before binding".into())
            };
        }
        let target = GroupTarget::parse(trimmed)?;
        if !self.providers.contains_key(&target.provider) {
            return Err(format!(
                "unknown provider '{}'. Add it first with `magpie-rust provider add {} ...`",
                target.provider, target.provider
            ));
        }
        Ok(())
    }

    pub fn providers_public_json(&self) -> Vec<Value> {
        let mut list: Vec<_> = self.providers.values().collect();
        list.sort_by(|a, b| {
            a.priority
                .cmp(&b.priority)
                .then_with(|| a.name.cmp(&b.name))
        });
        list.into_iter().map(Provider::public_json).collect()
    }

    pub fn groups_public_json(&self) -> Vec<Value> {
        self.groups.values().map(Group::public_json).collect()
    }

    pub fn profiles_public_json(&self) -> Vec<Value> {
        self.profiles
            .values()
            .map(|p| p.public_json(self.active_profile.as_deref() == Some(p.name.as_str())))
            .collect()
    }

    /// Returns true if binding an agent to `target` must preserve client credentials
    /// and model selection (passthrough provider or a group containing one).
    pub fn target_uses_passthrough(&self, target: &str) -> bool {
        if target == "passthrough" {
            return true;
        }
        if let Some(group_name) = target.strip_prefix("group/") {
            return self.groups.get(group_name).is_some_and(|g| {
                g.targets.iter().any(|t| {
                    self.providers
                        .get(&t.provider)
                        .is_some_and(|p| p.auth == AuthMode::Passthrough)
                })
            });
        }
        if let Ok(parsed) = GroupTarget::parse(target) {
            return self
                .providers
                .get(&parsed.provider)
                .is_some_and(|p| p.auth == AuthMode::Passthrough);
        }
        false
    }
}

/// Resolved provider + model candidate for gateway execution.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub provider: Provider,
    pub model: String,
    pub group: Option<String>,
}

/// Typed route plan. A group's round-robin turn is not part of the plan: it
/// is allocated when a request enters the group, so a member the request
/// never reaches doesn't consume a turn.
#[derive(Debug, Clone)]
pub struct RoutePlan {
    pub root: RouteNode,
    pub is_group: bool,
}

#[derive(Debug, Clone)]
pub enum RouteNode {
    Leaf(Box<Candidate>),
    Group(GroupPlan),
}

#[derive(Debug, Clone)]
pub struct GroupPlan {
    pub name: String,
    /// Members in declaration (or rule/strategy) order.
    pub members: Vec<RouteNode>,
    /// Present for round-robin groups; `None` keeps `members` order.
    pub rotation: Option<Rotation>,
}

/// Weighted round-robin ring of member indexes.
#[derive(Debug, Clone)]
pub struct Rotation {
    ring: Vec<usize>,
}

impl Rotation {
    /// Member order for turn `seq`: the ring picks the primary member and the
    /// rest follow cyclically as failover backups.
    pub fn order(&self, seq: u64) -> Vec<usize> {
        let len = self.ring.iter().max().map_or(0, |m| m + 1);
        if len == 0 {
            return Vec::new();
        }
        let start = self.ring[(seq % self.ring.len() as u64) as usize];
        (0..len).map(|offset| (start + offset) % len).collect()
    }
}

/// Per-request walk over a [`RoutePlan`]. Each leaf gets a stable id (its
/// index in [`Self::leaves`]). A group is entered at most once per request:
/// the first time a leaf inside it is about to be attempted. Entering a
/// round-robin group allocates its turn; the resulting order is cached for
/// the rest of the request. Groups not yet entered are ordered by a preview
/// that consumes nothing.
#[derive(Debug)]
pub struct RouteCursor {
    root: CursorNode,
    groups: Vec<CursorGroup>,
    leaves: Vec<Candidate>,
    /// Group arena indexes from the root down to each leaf's own group.
    leaf_groups: Vec<Vec<usize>>,
}

#[derive(Debug, Clone, Copy)]
enum CursorNode {
    Leaf(usize),
    Group(usize),
}

#[derive(Debug)]
struct CursorGroup {
    name: String,
    rotation: Option<Rotation>,
    members: Vec<CursorNode>,
    entered: Option<Vec<usize>>,
}

impl RouteCursor {
    pub fn new(plan: RoutePlan) -> Self {
        let mut cursor = Self {
            root: CursorNode::Leaf(0),
            groups: Vec::new(),
            leaves: Vec::new(),
            leaf_groups: Vec::new(),
        };
        let mut path = Vec::new();
        cursor.root = cursor.add(plan.root, &mut path);
        cursor
    }

    fn add(&mut self, node: RouteNode, path: &mut Vec<usize>) -> CursorNode {
        match node {
            RouteNode::Leaf(candidate) => {
                self.leaves.push(*candidate);
                self.leaf_groups.push(path.clone());
                CursorNode::Leaf(self.leaves.len() - 1)
            }
            RouteNode::Group(group) => {
                let id = self.groups.len();
                self.groups.push(CursorGroup {
                    name: group.name,
                    rotation: group.rotation,
                    members: Vec::new(),
                    entered: None,
                });
                path.push(id);
                let members = group
                    .members
                    .into_iter()
                    .map(|member| self.add(member, path))
                    .collect();
                path.pop();
                self.groups[id].members = members;
                CursorNode::Group(id)
            }
        }
    }

    pub fn leaves(&self) -> &[Candidate] {
        &self.leaves
    }

    /// Current leaf order: entered groups use their allocated order, the
    /// rest a non-consuming preview.
    pub fn order(&self, store: &RegistryStore) -> Vec<usize> {
        let mut out = Vec::with_capacity(self.leaves.len());
        self.walk(self.root, store, &mut out);
        out
    }

    fn walk(&self, node: CursorNode, store: &RegistryStore, out: &mut Vec<usize>) {
        match node {
            CursorNode::Leaf(id) => out.push(id),
            CursorNode::Group(id) => {
                let group = &self.groups[id];
                let preview;
                let order = match &group.entered {
                    Some(order) => order,
                    None => {
                        preview = match &group.rotation {
                            Some(rotation) => rotation.order(store.peek_rotation(&group.name)),
                            None => (0..group.members.len()).collect(),
                        };
                        &preview
                    }
                };
                for &i in order {
                    self.walk(group.members[i], store, out);
                }
            }
        }
    }

    /// Enters every group around `leaf` the request has not entered yet,
    /// outermost first. Returns `true` when a round-robin turn was
    /// allocated, which may change the order of members not yet tried.
    pub fn enter_leaf(&mut self, leaf: usize, store: &RegistryStore) -> bool {
        let mut rotated = false;
        for &id in &self.leaf_groups[leaf] {
            let group = &mut self.groups[id];
            if group.entered.is_some() {
                continue;
            }
            group.entered = Some(match &group.rotation {
                Some(rotation) => {
                    rotated = true;
                    rotation.order(store.allocate_rotation(&group.name))
                }
                None => (0..group.members.len()).collect(),
            });
        }
        rotated
    }
}

const RACILY_CLEAN_WINDOW: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    modified: Option<SystemTime>,
    len: u64,
    ino: u64,
}

fn stamp_is_settled(stamp: Option<FileStamp>) -> bool {
    let Some(s) = stamp else {
        return true;
    };
    let Some(mtime) = s.modified else {
        return false;
    };
    SystemTime::now()
        .duration_since(mtime)
        .is_ok_and(|age| age >= RACILY_CLEAN_WINDOW)
}

fn hash_bytes(bytes: &[u8]) -> [u8; 32] {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).into()
}

fn stamp_from_metadata(meta: &fs::Metadata) -> FileStamp {
    #[cfg(unix)]
    let ino = {
        use std::os::unix::fs::MetadataExt;
        meta.ino()
    };
    #[cfg(not(unix))]
    let ino = 0;
    FileStamp {
        modified: meta.modified().ok(),
        len: meta.len(),
        ino,
    }
}

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = fs::metadata(path).ok()?;
    Some(stamp_from_metadata(&meta))
}

struct CachedRegistry {
    stamp: Option<FileStamp>,
    content_hash: Option<[u8; 32]>,
    registry: Arc<Registry>,
}

/// Live-reloading registry store used by the running gateway.
pub struct RegistryStore {
    path: Option<PathBuf>,
    state: RwLock<CachedRegistry>,
    reload_lock: Mutex<()>,
    rr_counters: Mutex<HashMap<String, u64>>,
}

const MAX_GROUP_DEPTH: usize = 16;

// A planner-only leaf. It has no network address or credentials, and is
// never persisted or considered for the default upstream.
fn group_provider<'a>(reg: &'a Registry, target: &GroupTarget) -> Option<&'a Provider> {
    static PLUGIN: std::sync::LazyLock<Provider> = std::sync::LazyLock::new(|| {
        serde_json::from_value(json!({"name":"plugin","protocol":"openai","base_url":""}))
            .expect("plugin planning provider")
    });
    reg.providers.get(&target.provider).or_else(|| {
        (target.provider == "plugin" && crate::plugin::direct_id(&target.model)).then_some(&*PLUGIN)
    })
}

fn expand_nested_targets<'a>(
    reg: &'a Registry,
    targets: impl IntoIterator<Item = &'a GroupTarget>,
    stack: &mut Vec<String>,
    out: &mut Vec<&'a GroupTarget>,
) -> Result<(), &'static str> {
    if stack.len() >= MAX_GROUP_DEPTH {
        return Err("route_group_depth_exceeded");
    }
    for target in targets {
        if target.provider == "group" {
            let name = target.model.as_str();
            if stack.iter().any(|entry| entry == name) {
                return Err("route_group_cycle");
            }
            let Some(group) = reg.groups.get(name) else {
                return Err("unknown_route_group");
            };
            stack.push(name.to_owned());
            expand_nested_targets(reg, group.targets.iter(), stack, out)?;
            stack.pop();
        } else if !reg.permits_imported(&target.provider, &target.model) {
            return Err("imported_model_denied");
        } else if group_provider(reg, target).is_some_and(|p| p.enabled) {
            out.push(target);
        }
    }
    Ok(())
}

impl RegistryStore {
    /// Reads the next round-robin turn of `group` without consuming it. Only
    /// used to preview the order of a group a request has not entered yet.
    pub fn peek_rotation(&self, group: &str) -> u64 {
        self.rr_counters
            .lock()
            .expect("rr lock poisoned")
            .get(group)
            .copied()
            .unwrap_or(0)
    }

    /// Atomically consumes one round-robin turn of `group`. Callers do this
    /// once per request, when the request actually enters the group. Turns
    /// are never handed back, so concurrent requests can't overwrite each
    /// other's progress.
    pub fn allocate_rotation(&self, group: &str) -> u64 {
        let mut counters = self.rr_counters.lock().expect("rr lock poisoned");
        let counter = counters.entry(group.to_owned()).or_insert(0);
        let current = *counter;
        *counter = counter.wrapping_add(1);
        current
    }

    pub fn open(path: Option<PathBuf>) -> Result<Self, String> {
        let (stamp, content_hash, registry) = match path.as_deref() {
            Some(p) => load_with_stamp_and_hash(p)?,
            None => (None, None, Registry::default()),
        };
        Ok(Self {
            path,
            state: RwLock::new(CachedRegistry {
                stamp,
                content_hash,
                registry: Arc::new(registry),
            }),
            reload_lock: Mutex::new(()),
            rr_counters: Mutex::new(HashMap::new()),
        })
    }

    pub fn snapshot(&self) -> Arc<Registry> {
        let Some(path) = &self.path else {
            return Arc::clone(&self.state.read().expect("registry lock poisoned").registry);
        };
        let current_stamp = file_stamp(path);
        let racily_clean_check = {
            let guard = self.state.read().expect("registry lock poisoned");
            if current_stamp == guard.stamp {
                if stamp_is_settled(current_stamp) {
                    return Arc::clone(&guard.registry);
                }
                // Within the 2s racily-clean window: check content outside `reload_lock`
                // and without `flock` so concurrent hot-path workers never serialize.
                Some((guard.content_hash, Arc::clone(&guard.registry)))
            } else {
                None
            }
        };
        if let Some((Some(expected_hash), cached_reg)) = racily_clean_check
            && let Ok(raw) = fs::read(path)
            && hash_bytes(&raw) == expected_hash
        {
            return cached_reg;
        }
        let _reload = self
            .reload_lock
            .lock()
            .expect("registry reload lock poisoned");
        let (cached_stamp, cached_hash) = {
            let guard = self.state.read().expect("registry lock poisoned");
            let latest_stamp = file_stamp(path);
            if latest_stamp == guard.stamp && stamp_is_settled(latest_stamp) {
                return Arc::clone(&guard.registry);
            }
            (guard.stamp, guard.content_hash)
        };
        match load_with_stamp_if_changed(path, cached_stamp, cached_hash) {
            Ok(Some((new_stamp, new_hash, reg))) => {
                let reg = Arc::new(reg);
                let mut guard = self.state.write().expect("registry lock poisoned");
                *guard = CachedRegistry {
                    stamp: new_stamp,
                    content_hash: new_hash,
                    registry: Arc::clone(&reg),
                };
                reg
            }
            Ok(None) => Arc::clone(&self.state.read().expect("registry lock poisoned").registry),
            Err(_) if file_stamp(path).is_none() => {
                let reg = Arc::new(Registry::default());
                let mut guard = self.state.write().expect("registry lock poisoned");
                *guard = CachedRegistry {
                    stamp: None,
                    content_hash: None,
                    registry: Arc::clone(&reg),
                };
                reg
            }
            Err(_) => Arc::clone(&self.state.read().expect("registry lock poisoned").registry),
        }
    }

    /// Resolves a `group/<name>` or `<provider>/<model>` spec into ordered candidates.
    #[cfg(test)]
    pub fn resolve(&self, spec: &str) -> Result<Option<(Vec<Candidate>, bool)>, &'static str> {
        self.resolve_with_usage(spec, None)
    }

    /// Resolves a `group/<name>` or `<provider>/<model>` spec into ordered candidates,
    /// using the live usage ledger when the group strategy is `usage` (least-used first).
    #[cfg(test)]
    pub fn resolve_with_usage(
        &self,
        spec: &str,
        usage: Option<&crate::ledger::UsageLedger>,
    ) -> Result<Option<(Vec<Candidate>, bool)>, &'static str> {
        let reg = self.snapshot();
        self.resolve_in_registry(&reg, spec, usage)
    }

    /// Resolves a spec and enters every round-robin group of the plan at
    /// once. Test helper: the gateway enters nested groups lazily instead.
    #[cfg(test)]
    pub fn resolve_in_registry(
        &self,
        reg: &Registry,
        spec: &str,
        usage: Option<&crate::ledger::UsageLedger>,
    ) -> Result<Option<(Vec<Candidate>, bool)>, &'static str> {
        self.resolve_in_registry_with_context(reg, spec, usage, &RuleContext::default())
    }

    #[cfg(test)]
    pub fn resolve_in_registry_with_intent(
        &self,
        reg: &Registry,
        spec: &str,
        usage: Option<&crate::ledger::UsageLedger>,
        intent: Option<&str>,
    ) -> Result<Option<(Vec<Candidate>, bool)>, &'static str> {
        let ctx = RuleContext {
            intent,
            ..RuleContext::default()
        };
        self.resolve_in_registry_with_context(reg, spec, usage, &ctx)
    }

    #[cfg(test)]
    pub fn resolve_in_registry_with_context(
        &self,
        reg: &Registry,
        spec: &str,
        usage: Option<&crate::ledger::UsageLedger>,
        context: &RuleContext<'_>,
    ) -> Result<Option<(Vec<Candidate>, bool)>, &'static str> {
        let Some(plan) = self.resolve_plan(reg, spec, usage, context)? else {
            return Ok(None);
        };
        let is_group = plan.is_group;
        let mut cursor = RouteCursor::new(plan);
        for leaf in 0..cursor.leaves().len() {
            cursor.enter_leaf(leaf, self);
        }
        let order = cursor.order(self);
        Ok(Some((
            order
                .into_iter()
                .map(|leaf| cursor.leaves()[leaf].clone())
                .collect(),
            is_group,
        )))
    }

    /// Resolves a `group/<name>` or `<provider>/<model>` spec into a typed
    /// plan using an already-acquired registry snapshot. Resolution has no
    /// side effects: a round-robin group carries its [`Rotation`] instead of
    /// a fixed order, and the caller allocates a turn only when a request
    /// actually enters that group.
    pub fn resolve_plan(
        &self,
        reg: &Registry,
        spec: &str,
        usage: Option<&crate::ledger::UsageLedger>,
        context: &RuleContext<'_>,
    ) -> Result<Option<RoutePlan>, &'static str> {
        if let Some(group_name) = spec.strip_prefix("group/") {
            let group = self.plan_group(reg, group_name, usage, context)?;
            return Ok(Some(RoutePlan {
                root: RouteNode::Group(group),
                is_group: true,
            }));
        }
        if let Some((prov_name, model)) = spec.split_once('/')
            && !prov_name.is_empty()
            && !model.is_empty()
        {
            let Some(provider) = reg.providers.get(prov_name) else {
                return Err("unknown_provider");
            };
            if !reg.permits_imported(prov_name, model) {
                return Err("imported_model_denied");
            }
            if !provider.enabled {
                return Err("provider_disabled");
            }
            return Ok(Some(RoutePlan {
                root: RouteNode::Leaf(Box::new(Candidate {
                    provider: provider.clone(),
                    model: model.to_owned(),
                    group: None,
                })),
                is_group: false,
            }));
        }
        Ok(None)
    }

    /// Change exactly the declared primary for an implicit Messages binding.
    /// A disabled primary is absent from the plan, so its backup stays fixed.
    pub(crate) fn select_agent_messages_model(
        &self,
        reg: &Registry,
        spec: &str,
        model: &str,
        plan: &mut RoutePlan,
    ) -> Result<(), &'static str> {
        let Some(group) = spec
            .strip_prefix("group/")
            .and_then(|name| reg.groups.get(name))
        else {
            return Ok(());
        };
        if group.agent_models.is_empty() {
            return Ok(());
        }
        let (target, provider) = group
            .messages_primary(reg)
            .ok_or("invalid_agent_model_group")?;
        if !group.agent_models.iter().any(|allowed| allowed == model)
            || !reg.permits_imported(&provider.name, model)
            || !provider.models.iter().any(|listed| listed == model)
        {
            return Err("agent_model_not_allowed");
        }
        if let RouteNode::Group(group) = &mut plan.root
            && let Some(RouteNode::Leaf(primary)) = group.members.first_mut()
            && primary.provider.name == target.provider
            && primary.model == target.model
        {
            primary.model = model.to_owned();
        }
        Ok(())
    }

    fn plan_group(
        &self,
        reg: &Registry,
        group_name: &str,
        usage: Option<&crate::ledger::UsageLedger>,
        context: &RuleContext<'_>,
    ) -> Result<GroupPlan, &'static str> {
        let Some(group) = reg.groups.get(group_name) else {
            return Err("unknown_route_group");
        };
        let mut enabled_targets = Vec::new();
        let mut stack = vec![group_name.to_owned()];
        expand_nested_targets(reg, group.targets.iter(), &mut stack, &mut enabled_targets)?;
        if enabled_targets.is_empty() {
            return Err("empty_route_group");
        }
        let leaf = |target: &GroupTarget| {
            group_provider(reg, target)
                .filter(|p| p.enabled && reg.permits_imported(&target.provider, &target.model))
                .map(|provider| {
                    RouteNode::Leaf(Box::new(Candidate {
                        provider: provider.clone(),
                        model: target.model.clone(),
                        group: Some(group_name.to_owned()),
                    }))
                })
        };
        // A nested member stays a complete child plan behind the parent's
        // fallback order, so the child keeps its own strategy and failover.
        if group.targets.iter().any(|t| t.provider == "group") {
            let mut targets: Vec<&GroupTarget> = group.targets.iter().collect();
            if let Some(preferred) = group.preferred_targets(context) {
                targets.sort_by_key(|target| preferred_rank(&preferred, target));
            }
            let mut members = Vec::with_capacity(targets.len());
            for target in targets {
                if target.provider == "group" {
                    members.push(RouteNode::Group(self.plan_group(
                        reg,
                        &target.model,
                        usage,
                        context,
                    )?));
                } else if let Some(node) = leaf(target) {
                    members.push(node);
                }
            }
            return Ok(GroupPlan {
                name: group_name.to_owned(),
                members,
                rotation: None,
            });
        }
        if let Some(preferred) = group.preferred_targets(context) {
            enabled_targets.sort_by_key(|target| preferred_rank(&preferred, target));
        }
        if group.strategy == GroupStrategy::RoundRobin {
            // Weighted ring picks the primary slot; the remaining members
            // follow in cyclic order as failover backups.
            let mut ring = Vec::new();
            for (idx, target) in enabled_targets.iter().enumerate() {
                let weight = reg
                    .providers
                    .get(&target.provider)
                    .map_or(1, |p| p.weight.clamp(1, 32));
                ring.extend(std::iter::repeat_n(idx, weight as usize));
            }
            // `expand_nested_targets` already dropped disabled providers, so
            // every ring index has a member.
            let members: Vec<RouteNode> = enabled_targets.into_iter().filter_map(leaf).collect();
            debug_assert_eq!(members.len(), ring.iter().max().map_or(0, |m| m + 1));
            return Ok(GroupPlan {
                name: group_name.to_owned(),
                members,
                rotation: Some(Rotation { ring }),
            });
        }
        let ordered: Vec<&GroupTarget> = match group.strategy {
            GroupStrategy::Failover => enabled_targets,
            GroupStrategy::RoundRobin => unreachable!("planned above"),
            GroupStrategy::Usage => {
                // Order least-used target first (lowest total tokens, tie-broken by
                // lowest request count, then configured declaration order).
                let mut indexed: Vec<(usize, u64, u64, &GroupTarget)> = enabled_targets
                    .into_iter()
                    .enumerate()
                    .map(|(i, target)| {
                        let (tokens, reqs) = usage
                            .map(|u| u.target_usage(&target.provider, &target.model))
                            .unwrap_or((0, 0));
                        (i, tokens, reqs, target)
                    })
                    .collect();
                indexed.sort_by_key(|&(idx, tokens, reqs, _)| (tokens, reqs, idx));
                indexed.into_iter().map(|(_, _, _, t)| t).collect()
            }
            GroupStrategy::ReserveCeiling | GroupStrategy::ReserveAccountsFirst => {
                let now = crate::share::now_unix_ms();
                let mut ranked = Vec::with_capacity(enabled_targets.len());
                for target in enabled_targets {
                    let provider = group_provider(reg, target).ok_or("unknown_provider")?;
                    let account = provider.auth == AuthMode::Oauth;
                    let by_share = group.strategy == GroupStrategy::ReserveCeiling || account;
                    let share = usage
                        .filter(|_| by_share)
                        .zip(provider.quota_limit.filter(|&limit| limit > 0))
                        .map(|(ledger, limit)| {
                            let (start, _) = provider
                                .quota_reset
                                .unwrap_or(QuotaReset::Daily)
                                .window(now);
                            (ledger.provider_window_usage(&provider.name, start), limit)
                        });
                    let tokens = usage.filter(|_| !by_share).map_or(0, |ledger| {
                        ledger.target_usage(&target.provider, &target.model).0
                    });
                    let rank = reserve_rank(
                        group.strategy,
                        group.ceiling(),
                        account,
                        share,
                        provider.weight,
                        tokens,
                    );
                    ranked.push((rank, target));
                }
                ranked.sort_by(|a, b| a.0.compare(&b.0));
                ranked.into_iter().map(|(_, target)| target).collect()
            }
            GroupStrategy::Pace | GroupStrategy::Smart => {
                // Pace routing: prioritize targets with the highest available burn rate
                // (`remaining_quota / seconds_until_reset`). More remaining quota and sooner
                // reset deadlines come first; exhausted accounts drop to the end as backups.
                let now_ms = crate::share::now_unix_ms();
                let mut scored: Vec<(usize, u8, f64, u64, &GroupTarget)> = enabled_targets
                    .into_iter()
                    .enumerate()
                    .map(|(idx, target)| {
                        let Some(prov) = reg.providers.get(&target.provider) else {
                            return (idx, 0, 0.0, u64::MAX, target);
                        };
                        let (lifetime_tokens, _) = usage
                            .map(|u| u.target_usage(&target.provider, &target.model))
                            .unwrap_or((0, 0));
                        if let Some(limit) = prov.quota_limit.filter(|&l| l > 0) {
                            let reset = prov.quota_reset.unwrap_or(QuotaReset::Daily);
                            let (win_start, win_end) = reset.window(now_ms);
                            let used_in_window = usage
                                .map(|u| u.provider_window_usage(&prov.name, win_start))
                                .unwrap_or(0);
                            let remaining = limit.saturating_sub(used_in_window);
                            if remaining == 0 {
                                // Exhausted within window: place after non-exhausted targets.
                                (idx, 0, 0.0, used_in_window, target)
                            } else {
                                let secs_left =
                                    (win_end.saturating_sub(now_ms) / 1_000).max(1) as f64;
                                let rate = remaining as f64 / secs_left;
                                (idx, 2, rate, used_in_window, target)
                            }
                        } else {
                            // Unbounded provider without quota_limit: tier 1 (after positive-pace
                            // budgeted accounts, before exhausted accounts), tie-broken by usage.
                            (idx, 1, 0.0, lifetime_tokens, target)
                        }
                    })
                    .collect();
                scored.sort_by(|a, b| {
                    b.1.cmp(&a.1)
                        .then_with(|| b.2.total_cmp(&a.2))
                        .then_with(|| a.3.cmp(&b.3))
                        .then_with(|| a.0.cmp(&b.0))
                });
                scored.into_iter().map(|(_, _, _, _, t)| t).collect()
            }
        };
        Ok(GroupPlan {
            name: group_name.to_owned(),
            members: ordered.into_iter().filter_map(leaf).collect(),
            rotation: None,
        })
    }
}

pub fn registry_path() -> Option<PathBuf> {
    let config = setup::config_path()?;
    Some(
        config
            .parent()
            .unwrap_or(Path::new("."))
            .join("magpie.json"),
    )
}

pub fn load_default_upstream() -> Result<Option<String>, String> {
    let Some(path) = registry_path() else {
        return Ok(None);
    };
    let (_, reg) = load_with_stamp(&path)?;
    Ok(reg.primary_provider().map(|p| p.base_url.clone()))
}

const WINDOWS_FS_MAX_RETRIES: usize = 15;

fn is_transient_windows_fs_error(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::PermissionDenied || matches!(err.raw_os_error(), Some(5 | 32))
}

fn windows_retry_delay(attempt: usize) -> Duration {
    // Short bounded backoff: 5, 10, 15, 20, 20, ... ms (~270 ms max across 15 retries).
    Duration::from_millis((((attempt + 1) as u64) * 5).min(20))
}

fn target_is_readonly(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.permissions().readonly())
}

fn retry_persist_loop<T, F>(
    mut tmp: T,
    max_retries: usize,
    should_retry: impl Fn(&io::Error) -> bool,
    delay_for: impl Fn(usize) -> Duration,
    mut attempt_persist: F,
) -> Result<(), io::Error>
where
    F: FnMut(T) -> Result<(), (T, io::Error)>,
{
    let mut attempt = 0;
    loop {
        match attempt_persist(tmp) {
            Ok(()) => return Ok(()),
            Err((returned_tmp, err)) => {
                if attempt < max_retries && should_retry(&err) {
                    tmp = returned_tmp;
                    std::thread::sleep(delay_for(attempt));
                    attempt += 1;
                    continue;
                }
                return Err(err);
            }
        }
    }
}

fn retry_read_loop<F>(
    max_retries: usize,
    should_retry: impl Fn(&io::Error) -> bool,
    delay_for: impl Fn(usize) -> Duration,
    mut attempt_read: F,
) -> io::Result<String>
where
    F: FnMut() -> io::Result<String>,
{
    let mut attempt = 0;
    loop {
        match attempt_read() {
            Ok(text) => return Ok(text),
            Err(err) => {
                if attempt < max_retries && should_retry(&err) {
                    std::thread::sleep(delay_for(attempt));
                    attempt += 1;
                    continue;
                }
                return Err(err);
            }
        }
    }
}

#[cfg(unix)]
fn apply_no_follow(opts: &mut OpenOptions) {
    use std::os::unix::fs::OpenOptionsExt;
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "netbsd",
        target_os = "openbsd",
        target_os = "dragonfly"
    ))]
    opts.custom_flags(0x0100); // O_NOFOLLOW
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    opts.custom_flags(0x20000); // O_NOFOLLOW
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    opts.custom_flags(0x10000); // O_NOFOLLOW
}

fn reject_non_regular_lock_path(lock_path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(lock_path) {
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_file() => Err(io::Error::other(
            "refusing symlink or non-regular lock file",
        )),
        Ok(_) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

fn verify_opened_lock_file(lock_path: &Path, file: &fs::File) -> io::Result<()> {
    let fd_meta = file.metadata()?;
    if !fd_meta.is_file() {
        return Err(io::Error::other("refusing non-regular lock file"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let path_meta = fs::symlink_metadata(lock_path)?;
        if path_meta.file_type().is_symlink()
            || !path_meta.is_file()
            || path_meta.dev() != fd_meta.dev()
            || path_meta.ino() != fd_meta.ino()
        {
            return Err(io::Error::other("refusing symlink or replaced lock file"));
        }
    }
    #[cfg(not(unix))]
    let _ = lock_path;
    Ok(())
}

/// Best-effort shared lock on `magpie.lock` for concurrent readers.
/// Never creates files or directories, and silently falls back to an unlocked
/// read if `magpie.lock` does not exist or the directory is read-only.
fn try_lock_shared_registry_dir(dir: &Path) -> Option<RegistryLockGuard> {
    let lock_path = dir.join("magpie.lock");
    reject_non_regular_lock_path(&lock_path).ok()?;
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    apply_no_follow(&mut opts);
    let file = opts.open(&lock_path).ok()?;
    verify_opened_lock_file(&lock_path, &file).ok()?;
    fs2::FileExt::lock_shared(&file).ok()?;
    Some(RegistryLockGuard(file))
}

fn read_registry_text(path: &Path) -> Result<Option<String>, String> {
    let read_res = retry_read_loop(
        WINDOWS_FS_MAX_RETRIES,
        |err| cfg!(windows) && is_transient_windows_fs_error(err),
        windows_retry_delay,
        || fs::read_to_string(path),
    );
    match read_res {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            crate::paths::resolve_file(path)
                .map_err(|err| format!("cannot read {}: {err}", path.display()))?;
            Ok(None)
        }
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

type StampedRegistryText = (Option<FileStamp>, Option<[u8; 32]>, Option<String>);
type LoadedRegistry = (Option<FileStamp>, Option<[u8; 32]>, Registry);

/// Reads `path` only when its metadata stamp differs from `expected_stamp` OR when
/// the file is within the 2-second "racily clean" window (catching same-tick same-length
/// in-place edits). Captures `FileStamp` from the opened file descriptor before reading
/// bytes so the returned stamp always matches the exact parsed contents (no TOCTOU race).
fn read_registry_if_changed(
    path: &Path,
    expected_stamp: Option<FileStamp>,
    expected_hash: Option<[u8; 32]>,
) -> Result<Option<StampedRegistryText>, String> {
    if let Some(prev) = expected_stamp
        && stamp_is_settled(Some(prev))
        && file_stamp(path) == Some(prev)
    {
        return Ok(None);
    }
    let mut attempt = 0;
    let mut file = loop {
        match fs::File::open(path) {
            Ok(file) => break file,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                crate::paths::resolve_file(path)
                    .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
                if expected_stamp.is_none() {
                    return Ok(None);
                }
                return Ok(Some((None, None, None)));
            }
            Err(err)
                if attempt < WINDOWS_FS_MAX_RETRIES
                    && cfg!(windows)
                    && is_transient_windows_fs_error(&err) =>
            {
                std::thread::sleep(windows_retry_delay(attempt));
                attempt += 1;
            }
            Err(err) => return Err(format!("cannot read {}: {err}", path.display())),
        }
    };
    let stamp = file.metadata().ok().map(|m| stamp_from_metadata(&m));
    if expected_stamp.is_some() && stamp == expected_stamp && stamp_is_settled(stamp) {
        return Ok(None);
    }
    let mut text = String::new();
    file.read_to_string(&mut text)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let hash = hash_bytes(text.as_bytes());
    if expected_hash == Some(hash) && stamp == expected_stamp {
        return Ok(None);
    }
    Ok(Some((stamp, Some(hash), Some(text))))
}

fn load_with_stamp_if_changed_unlocked(
    path: &Path,
    expected_stamp: Option<FileStamp>,
    expected_hash: Option<[u8; 32]>,
) -> Result<Option<LoadedRegistry>, String> {
    let Some((stamp, hash, maybe_text)) =
        read_registry_if_changed(path, expected_stamp, expected_hash)?
    else {
        return Ok(None);
    };
    let Some(text) = maybe_text else {
        return Ok(Some((None, None, Registry::default())));
    };
    let reg = parse_registry(path, &text)?;
    Ok(Some((stamp, hash, reg)))
}

fn load_with_stamp_unlocked(path: &Path) -> Result<(Option<FileStamp>, Registry), String> {
    match load_with_stamp_if_changed_unlocked(path, None, None)? {
        Some((stamp, _, reg)) => Ok((stamp, reg)),
        None => Ok((None, Registry::default())),
    }
}

fn load_with_stamp_if_changed(
    path: &Path,
    expected_stamp: Option<FileStamp>,
    expected_hash: Option<[u8; 32]>,
) -> Result<Option<LoadedRegistry>, String> {
    // Check stat before even acquiring magpie.lock when caller holds a settled stamp.
    if let Some(prev) = expected_stamp
        && stamp_is_settled(Some(prev))
        && file_stamp(path) == Some(prev)
    {
        return Ok(None);
    }
    let _shared = path.parent().and_then(try_lock_shared_registry_dir);
    load_with_stamp_if_changed_unlocked(path, expected_stamp, expected_hash)
}

fn load_with_stamp_and_hash(path: &Path) -> Result<LoadedRegistry, String> {
    let _shared = path.parent().and_then(try_lock_shared_registry_dir);
    match load_with_stamp_if_changed_unlocked(path, None, None)? {
        Some(loaded) => Ok(loaded),
        None => Ok((None, None, Registry::default())),
    }
}

fn load_with_stamp(path: &Path) -> Result<(Option<FileStamp>, Registry), String> {
    let (stamp, _, reg) = load_with_stamp_and_hash(path)?;
    Ok((stamp, reg))
}

pub fn load_from_path(path: &Path) -> Result<Registry, String> {
    load_with_stamp(path).map(|(_, reg)| reg)
}

pub fn load() -> Result<Registry, String> {
    let Some(path) = registry_path() else {
        return Ok(Registry::default());
    };
    load_from_path(&path)
}

struct RegistryLockGuard(fs::File);

impl Drop for RegistryLockGuard {
    fn drop(&mut self) {
        let _ = fs2::FileExt::unlock(&self.0);
    }
}

// Serialize sidecar selection/open with retirement under the registry writer
// lock. Only try the lease here, never wait for it while holding a reader.
pub(crate) fn try_subscription_lease(
    path: &Path,
    name: &str,
) -> io::Result<Option<(fs::File, String)>> {
    let _shared = path.parent().and_then(try_lock_shared_registry_dir);
    let (_, reg) = load_with_stamp_unlocked(path).map_err(io::Error::other)?;
    let owner = reg
        .providers
        .get(name)
        .filter(|p| p.auth == AuthMode::Oauth)
        .and_then(|p| p.oauth.as_ref())
        .ok_or_else(|| io::Error::other("missing subscription"))?
        .refresh_owner(name);
    let file = open_renewal_lock(path, &owner)?;
    match fs2::FileExt::try_lock_exclusive(&file) {
        Ok(()) => Ok(Some((file, owner))),
        Err(e)
            if e.kind() == io::ErrorKind::WouldBlock
                || e.raw_os_error() == fs2::lock_contended_error().raw_os_error() =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

pub(crate) fn renewal_lock_path(path: &Path, owner: &str) -> PathBuf {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(owner.as_bytes());
    path.with_file_name(format!("oauth-{digest:x}.lock"))
}

// Called only after the registry commit and before releasing the writer lock.
// No new subscription lease can open until removal finishes. Never unlink
// the read-only fallback (the registry itself) or an unrelated sidecar.
fn retire_subscription_lease(path: &Path, (file, owner): (fs::File, String), reg: &Registry) {
    if reg.providers.iter().any(|(name, p)| {
        p.oauth
            .as_ref()
            .is_some_and(|cfg| cfg.refresh_owner(name) == owner)
    }) {
        return;
    }
    remove_locked_sidecar(path, &owner, file);
}

fn subscription_owners(reg: &Registry) -> BTreeSet<String> {
    reg.providers
        .iter()
        .filter_map(|(name, p)| p.oauth.as_ref().map(|cfg| cfg.refresh_owner(name)))
        .collect()
}

// The registry writer lock excludes new lease selection. An exchange that
// started before the edit may still hold its lease and need this writer lock
// to finish, so never wait here. Open existing sidecars only, without the
// registry-file fallback used for read-only renewal.
fn retire_removed_subscriptions(path: &Path, before: BTreeSet<String>, reg: &Registry) {
    if before.is_empty() {
        return;
    }
    let active = subscription_owners(reg);
    for owner in before.difference(&active) {
        let lock = renewal_lock_path(path, owner);
        if reject_non_regular_lock_path(&lock).is_err() {
            continue;
        }
        let mut opts = OpenOptions::new();
        opts.read(true).write(true);
        #[cfg(unix)]
        apply_no_follow(&mut opts);
        if let Ok(file) = opts.open(&lock)
            && fs2::FileExt::try_lock_exclusive(&file).is_ok()
        {
            remove_locked_sidecar(path, owner, file);
        }
    }
}

fn remove_locked_sidecar(path: &Path, owner: &str, file: fs::File) {
    let lock = renewal_lock_path(path, owner);
    if verify_opened_lock_file(&lock, &file).is_err()
        || reject_non_regular_lock_path(&lock).is_err()
    {
        return;
    }
    #[cfg(windows)]
    drop(file);
    let _ = fs::remove_file(lock);
}

// A separate advisory lock spans the network exchange. Never hold the
// registry writer lock over HTTP: readers and other accounts must stay live.
pub(crate) fn open_renewal_lock(path: &Path, owner: &str) -> io::Result<fs::File> {
    let lock = renewal_lock_path(path, owner);
    reject_non_regular_lock_path(&lock)?;
    let mut opts = OpenOptions::new();
    opts.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
        apply_no_follow(&mut opts);
    }
    match opts.open(&lock) {
        Ok(file) => {
            verify_opened_lock_file(&lock, &file)?;
            Ok(file)
        }
        // On a read-only Unix volume flock still accepts a read descriptor.
        // A preexisting sidecar always takes precedence.
        #[cfg(unix)]
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
            ) =>
        {
            match fs::File::open(&lock) {
                Ok(f) => {
                    verify_opened_lock_file(&lock, &f)?;
                    Ok(f)
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => fs::File::open(path),
                Err(e) => Err(e),
            }
        }
        Err(e) => Err(e),
    }
}

fn lock_registry_dir(dir: &Path, target_path: &Path) -> Result<RegistryLockGuard, String> {
    fs::create_dir_all(dir).map_err(|e| crate::paths::display_io_error(&e, dir))?;
    let lock_path = dir.join("magpie.lock");
    reject_non_regular_lock_path(&lock_path)
        .map_err(|e| crate::paths::display_io_error(&e, &lock_path))?;
    let mut opts = OpenOptions::new();
    opts.create(true).truncate(false).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
        apply_no_follow(&mut opts);
    }
    let lock_file = opts
        .open(&lock_path)
        .map_err(|e| crate::paths::display_io_error(&e, target_path))?;
    verify_opened_lock_file(&lock_path, &lock_file)
        .map_err(|e| crate::paths::display_io_error(&e, &lock_path))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = lock_file.set_permissions(fs::Permissions::from_mode(0o600));
    }
    fs2::FileExt::lock_exclusive(&lock_file)
        .map_err(|e| crate::paths::display_io_error(&e, &lock_path))?;
    Ok(RegistryLockGuard(lock_file))
}

/// Runs a read-modify-write update on `path` under an exclusive `magpie.lock`
/// so concurrent CLI writers and gateway OAuth refreshes never clobber each other.
/// The closure returns `(should_save, output)`.
pub fn update_at<T, F>(path: &Path, mutate: F) -> Result<T, String>
where
    F: FnOnce(&mut Registry) -> Result<(bool, T), String>,
{
    update_at_with_lease(path, mutate, None)
}

pub(crate) fn update_at_with_lease<T>(
    path: &Path,
    mutate: impl FnOnce(&mut Registry) -> Result<(bool, T), String>,
    lease: Option<(fs::File, String)>,
) -> Result<T, String> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let _guard = lock_registry_dir(dir, path)?;
    let (_, mut reg) = load_with_stamp_unlocked(path)?;
    crate::paths::preflight_atomic_write(path)
        .map_err(|e| crate::paths::display_io_error(&e, path))?;
    // Rotation changes one grant and already holds its exclusive lease.
    // Other edits can replace several grants in the same transaction.
    let before = lease.is_none().then(|| subscription_owners(&reg));
    let (dirty, out) = mutate(&mut reg)?;
    if dirty {
        save_to_path(path, &reg)?;
        if let Some(lease) = lease {
            retire_subscription_lease(path, lease, &reg);
        } else if let Some(before) = before {
            retire_removed_subscriptions(path, before, &reg);
        }
    }
    Ok(out)
}

struct PreparedRegistryWrite {
    tmp: tempfile::NamedTempFile,
    target: PathBuf,
    display_path: PathBuf,
}

fn prepare_registry_write(
    path: &Path,
    reg: &Registry,
    mut document: RegistryDocument,
    added_provider: bool,
) -> Result<PreparedRegistryWrite, String> {
    if !reg.plugin_routes.is_empty() && reg.providers.contains_key("plugin") {
        return Err("provider 'plugin' conflicts with registered plugin routes".into());
    }
    // Binding changes only the route map, the active profile and (for
    // passthrough) new providers. Keep all other JSON, including fields
    // from newer versions, without round-tripping through typed values.
    let mut data = if document.is_empty() {
        serde_json::to_vec_pretty(reg)
    } else {
        document.insert(
            "agent_routes".into(),
            serde_json::value::to_raw_value(&reg.agent_routes).map_err(|e| e.to_string())?,
        );
        if let Some(name) = &reg.active_profile {
            document.insert(
                "active_profile".into(),
                serde_json::value::to_raw_value(name).map_err(|e| e.to_string())?,
            );
        }
        if added_provider {
            let mut providers: RegistryDocument = document
                .get("providers")
                .map(|raw| serde_json::from_str(raw.get()))
                .transpose()
                .map_err(|e| e.to_string())?
                .unwrap_or_default();
            for (name, provider) in &reg.providers {
                if !providers.contains_key(name) {
                    providers.insert(
                        name.clone(),
                        serde_json::value::to_raw_value(provider).map_err(|e| e.to_string())?,
                    );
                }
            }
            document.insert(
                "providers".into(),
                serde_json::value::to_raw_value(&providers).map_err(|e| e.to_string())?,
            );
        }
        serde_json::to_vec_pretty(&document)
    }
    .map_err(|e| e.to_string())?;
    data.push(b'\n');
    let (tmp, target) =
        stage_registry(path, &data).map_err(|e| crate::paths::display_io_error(&e, path))?;
    Ok(PreparedRegistryWrite {
        tmp,
        target,
        display_path: path.to_path_buf(),
    })
}

fn persist_prepared_registry_write(prepared: PreparedRegistryWrite) -> Result<PathBuf, String> {
    let PreparedRegistryWrite {
        tmp,
        target,
        display_path,
    } = prepared;
    retry_persist_loop(
        tmp,
        WINDOWS_FS_MAX_RETRIES,
        |err| cfg!(windows) && is_transient_windows_fs_error(err) && !target_is_readonly(&target),
        windows_retry_delay,
        |file| {
            file.persist(&target)
                .map(|_| ())
                .map_err(|e| (e.file, crate::paths::strip_temp_path(&e.error)))
        },
    )
    .map_err(|e| crate::paths::display_io_error(&e, &display_path))?;
    Ok(display_path)
}

/// Holds the registry lock while inspecting or updating its client bindings.
/// The registry itself is never written by a port migration.
pub(crate) fn with_client_routes<T>(
    preview: bool,
    action: impl FnOnce(&BTreeMap<String, String>) -> Result<T, String>,
) -> Result<T, String> {
    let path = registry_path().ok_or("cannot find a config directory")?;
    let dir = path.parent().unwrap_or(Path::new("."));
    let _guard = if preview {
        try_lock_shared_registry_dir(dir)
    } else {
        Some(lock_registry_dir(dir, &path)?)
    };
    let (reg, _) = read_registry_document(&path)?;
    action(&reg.agent_routes)
}

/// Runs a client reset under the registry lock, taken before the client
/// locks as binding does. `reset` restores the client files and returns the
/// agent routes their bindings replaced; those routes go back, or are
/// removed where there was none, and nothing else in the registry changes.
/// If writing the registry fails, the client files are rolled back. A
/// preview takes no exclusive lock and writes nothing.
pub(crate) fn reset_with_routes<F>(preview: bool, reset: F) -> Result<serde_json::Value, String>
where
    F: FnOnce(
        &BTreeMap<String, String>,
    ) -> Result<(serde_json::Value, Option<crate::clients::ResetApplied>), String>,
{
    let Some(path) = registry_path() else {
        return reset(&BTreeMap::new()).map(|(data, _)| data);
    };
    let dir = path.parent().unwrap_or(Path::new("."));
    // The preview reads the same registry and runs the same checks, without
    // an exclusive lock and without writing.
    let _guard = if preview {
        try_lock_shared_registry_dir(dir)
    } else {
        Some(lock_registry_dir(dir, &path)?)
    };
    let (reg, mut document) = read_registry_document(&path)?;
    let (data, applied) = reset(&reg.agent_routes)?;
    if preview {
        return Ok(data);
    }
    let Some(applied) = applied.filter(|a| !a.routes.is_empty()) else {
        return Ok(data);
    };
    let mut routes = reg.agent_routes.clone();
    for (agent, before) in &applied.routes {
        match before {
            Some(route) => {
                routes.insert(agent.clone(), route.clone());
            }
            None => {
                routes.remove(agent);
            }
        }
    }
    // Replace only agent_routes; every other field keeps its exact text.
    let written = serde_json::value::to_raw_value(&routes)
        .map_err(|e| e.to_string())
        .and_then(|raw| {
            document.insert("agent_routes".into(), raw);
            write_document(&path, &document)
        });
    if let Err(err) = written {
        applied.rollback();
        return Err(format!("{err}; client files were put back as they were"));
    }
    // The client locks in `applied` are released only now.
    drop(applied);
    Ok(data)
}

/// Performs a locked two-phase registry update coupled with external client
/// config wiring:
/// 1. Mutate `Registry` in memory and stage the new `magpie.json` temp file in
///    the config directory (failing immediately if `magpie.json` or its parent
///    directory is read-only before any client config file is touched).
/// 2. Run `apply_client_wiring`, which returns an uncommitted
///    [`crate::clients::ClientWireTransaction`].
/// 3. Atomically persist `magpie.json`; if persist fails, roll back the client
///    wiring transaction so neither side is left half-written.
fn update_with_client_wiring<T, FMut, FWire>(
    mutate: FMut,
    wire_clients: FWire,
) -> Result<(PathBuf, T), String>
where
    FMut: FnOnce(&mut Registry) -> Result<T, String>,
    FWire: FnOnce(
        &T,
        &crate::clients::RouteChange<'_>,
    ) -> Result<Option<crate::clients::ClientWireTransaction>, String>,
{
    let path = registry_path().ok_or(
        "cannot find a config directory: set HOME, XDG_CONFIG_HOME, or MAGPIE_RUST_CONFIG",
    )?;
    let out = update_with_client_wiring_at(&path, mutate, wire_clients)?;
    Ok((path, out))
}

fn update_with_client_wiring_at<T, FMut, FWire>(
    path: &Path,
    mutate: FMut,
    wire_clients: FWire,
) -> Result<T, String>
where
    FMut: FnOnce(&mut Registry) -> Result<T, String>,
    FWire: FnOnce(
        &T,
        &crate::clients::RouteChange<'_>,
    ) -> Result<Option<crate::clients::ClientWireTransaction>, String>,
{
    let dir = path.parent().unwrap_or(Path::new("."));
    let _guard = lock_registry_dir(dir, path)?;
    let (mut reg, document) = read_registry_document(path)?;
    let count = reg.providers.len();
    let before = reg.agent_routes.clone();
    let out = mutate(&mut reg)?;
    let prepared = prepare_registry_write(path, &reg, document, reg.providers.len() > count)?;
    let routes = crate::clients::RouteChange {
        before: &before,
        after: &reg.agent_routes,
    };
    let tx = wire_clients(&out, &routes)?;
    match persist_prepared_registry_write(prepared) {
        Ok(_) => {
            if let Some(tx) = tx {
                tx.commit();
            }
            Ok(out)
        }
        Err(err) => {
            if let Some(tx) = tx {
                tx.rollback();
            }
            Err(err)
        }
    }
}

/// Both partial editors must compute their changes from the same locked snapshot.
type RegistryDocument = BTreeMap<String, Box<RawValue>>;

fn parse_registry(path: &Path, text: &str) -> Result<Registry, String> {
    serde_json::from_str(text).map_err(|e| {
        format!(
            "invalid {}: {e}. Fix this file or restore magpie.json from a backup.",
            path.display()
        )
    })
}

fn read_registry_document(path: &Path) -> Result<(Registry, RegistryDocument), String> {
    let Some(text) = read_registry_text(path)? else {
        return Ok((Registry::default(), RegistryDocument::new()));
    };
    let registry = parse_registry(path, &text)?;
    let document = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    Ok((registry, document))
}

/// Validate the typed registry, but replace only plugin_routes. Preserve raw
/// provider JSON, including explicit empty fields and editor revision bytes.
pub(crate) fn update_plugin_routes(
    path: &Path,
    dry_run: bool,
    mutate: impl FnOnce(&mut Registry) -> Result<(), &'static str>,
) -> Result<Result<(), &'static str>, String> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let _guard = if dry_run {
        try_lock_shared_registry_dir(dir)
    } else {
        Some(lock_registry_dir(dir, path)?)
    };
    let (mut reg, mut document) = read_registry_document(path)?;
    if reg.schema_version != SCHEMA_VERSION
        || document.keys().any(|key| {
            !matches!(
                key.as_str(),
                "schema_version"
                    | "providers"
                    | "provider_aliases"
                    | "plugin_routes"
                    | "model_pickers"
                    | "plugin_model_caps"
                    | "upstream_proxy"
                    | "groups"
                    | "agent_routes"
                    | "profiles"
                    | "active_profile"
                    | "privacy_enabled"
                    | "pricing_overrides"
                    | "share"
                    | "caller_keys"
            )
        })
    {
        return Err("unsupported registry fields or version".into());
    }
    let result = mutate(&mut reg);
    if dry_run || result.is_err() {
        return Ok(result);
    }
    if reg.plugin_model_caps.is_empty() {
        document.remove("plugin_model_caps");
    } else {
        let caps =
            serde_json::value::to_raw_value(&reg.plugin_model_caps).map_err(|e| e.to_string())?;
        document.insert("plugin_model_caps".into(), caps);
    }
    if reg.plugin_routes.is_empty() {
        document.remove("plugin_routes");
    } else {
        let routes =
            serde_json::value::to_raw_value(&reg.plugin_routes).map_err(|e| e.to_string())?;
        document.insert("plugin_routes".into(), routes);
    }
    write_document(path, &document)?;
    Ok(result)
}

/// Runs a locked read-modify-write update on the active `magpie.json`.
pub fn update<T, F>(mutate: F) -> Result<(PathBuf, T), String>
where
    F: FnOnce(&mut Registry) -> Result<(bool, T), String>,
{
    let path = registry_path().ok_or(
        "cannot find a config directory: set HOME, XDG_CONFIG_HOME, or MAGPIE_RUST_CONFIG",
    )?;
    let out = update_at(&path, mutate)?;
    Ok((path, out))
}

pub fn save(reg: &Registry) -> Result<PathBuf, String> {
    let path = registry_path().ok_or(
        "cannot find a config directory: set HOME, XDG_CONFIG_HOME, or MAGPIE_RUST_CONFIG",
    )?;
    let dir = path.parent().unwrap_or(Path::new("."));
    let _guard = lock_registry_dir(dir, &path)?;
    let before = load_with_stamp_unlocked(&path)
        .map(|(_, previous)| subscription_owners(&previous))
        .unwrap_or_default();
    let saved = save_to_path(&path, reg)?;
    retire_removed_subscriptions(&path, before, reg);
    Ok(saved)
}

pub fn save_to_path(path: &Path, reg: &Registry) -> Result<PathBuf, String> {
    if !reg.plugin_routes.is_empty() && reg.providers.contains_key("plugin") {
        return Err("provider 'plugin' conflicts with registered plugin routes".into());
    }
    write_document(path, reg)
}

fn write_document(path: &Path, document: &impl Serialize) -> Result<PathBuf, String> {
    let mut data = serde_json::to_vec_pretty(document).map_err(|e| e.to_string())?;
    data.push(b'\n');
    write_registry_bytes(path, &data)
}

fn stage_registry(path: &Path, data: &[u8]) -> io::Result<(tempfile::NamedTempFile, PathBuf)> {
    // Only linked registries need a mode decision. Inspect the final document
    // so raw edits and first-time OAuth imports get the same policy as save().
    crate::paths::prepare_write_with_link_policy(path, data, Some(0o600), || {
        serde_json::from_slice::<Registry>(data).is_ok_and(|reg| {
            reg.upstream_proxy.is_none()
                && reg.providers.values().all(|p| {
                    p.api_key.is_none()
                        && p.api_keys.is_empty()
                        && p.oauth.is_none()
                        && p.quota_groups.iter().all(|q| q.headers.is_empty())
                })
        })
    })
}

fn write_registry_bytes(path: &Path, data: &[u8]) -> Result<PathBuf, String> {
    let (tmp, target) =
        stage_registry(path, data).map_err(|e| crate::paths::display_io_error(&e, path))?;
    retry_persist_loop(
        tmp,
        WINDOWS_FS_MAX_RETRIES,
        |err| cfg!(windows) && is_transient_windows_fs_error(err) && !target_is_readonly(&target),
        windows_retry_delay,
        |file| {
            file.persist(&target)
                .map(|_| ())
                .map_err(|e| (e.file, crate::paths::strip_temp_path(&e.error)))
        },
    )
    .map_err(|e| crate::paths::display_io_error(&e, path))?;
    Ok(path.to_path_buf())
}

#[derive(Debug, Clone, Copy)]
pub struct PresetSpec {
    pub name: &'static str,
    pub label: &'static str,
    pub protocol: Protocol,
    pub base_url: &'static str,
    pub default_model: &'static str,
    pub default_env: Option<&'static str>,
}

/// Curated zero-promo built-in provider presets (strictly <= 12).
pub const PRESETS: &[PresetSpec] = &[
    PresetSpec {
        name: "anthropic",
        label: "Anthropic (Claude)",
        protocol: Protocol::Anthropic,
        base_url: "https://api.anthropic.com",
        default_model: "claude-sonnet-4-6",
        default_env: Some("ANTHROPIC_API_KEY"),
    },
    PresetSpec {
        name: "openai",
        label: "OpenAI (GPT)",
        protocol: Protocol::OpenaiResponses,
        base_url: "https://api.openai.com",
        default_model: "gpt-5.5",
        default_env: Some("OPENAI_API_KEY"),
    },
    PresetSpec {
        name: "deepseek",
        label: "DeepSeek",
        protocol: Protocol::Openai,
        base_url: "https://api.deepseek.com",
        default_model: "deepseek-chat",
        default_env: Some("DEEPSEEK_API_KEY"),
    },
    PresetSpec {
        name: "gemini",
        label: "Google Gemini",
        protocol: Protocol::Openai,
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        default_model: "gemini-2.5-pro",
        default_env: Some("GEMINI_API_KEY"),
    },
    PresetSpec {
        name: "openrouter",
        label: "OpenRouter",
        protocol: Protocol::Openai,
        base_url: "https://openrouter.ai/api",
        default_model: "anthropic/claude-sonnet-4-6",
        default_env: Some("OPENROUTER_API_KEY"),
    },
    PresetSpec {
        name: "kimi",
        label: "Moonshot Kimi",
        protocol: Protocol::Openai,
        base_url: "https://api.moonshot.cn",
        default_model: "kimi-k2.5",
        default_env: Some("MOONSHOT_API_KEY"),
    },
    PresetSpec {
        name: "glm",
        label: "Zhipu GLM",
        protocol: Protocol::Openai,
        base_url: "https://open.bigmodel.cn/api/paas/v4",
        default_model: "glm-5",
        default_env: Some("ZHIPU_API_KEY"),
    },
    PresetSpec {
        name: "minimax",
        label: "MiniMax",
        protocol: Protocol::Openai,
        base_url: "https://api.minimaxi.com",
        default_model: "MiniMax-M1",
        default_env: Some("MINIMAX_API_KEY"),
    },
    PresetSpec {
        name: "qwen",
        label: "Qwen (Alibaba DashScope)",
        protocol: Protocol::Openai,
        base_url: "https://dashscope.aliyuncs.com/compatible-mode",
        default_model: "qwen-plus",
        default_env: Some("DASHSCOPE_API_KEY"),
    },
    PresetSpec {
        name: "siliconflow",
        label: "SiliconFlow",
        protocol: Protocol::Openai,
        base_url: "https://api.siliconflow.cn",
        default_model: "deepseek-ai/DeepSeek-V3",
        default_env: Some("SILICONFLOW_API_KEY"),
    },
    PresetSpec {
        name: "volcengine",
        label: "Volcengine Ark",
        protocol: Protocol::Openai,
        base_url: "https://ark.cn-beijing.volces.com/api/v3",
        default_model: "doubao-1-5-pro-32k",
        default_env: Some("ARK_API_KEY"),
    },
    PresetSpec {
        name: "ollama",
        label: "Ollama (local, no API key)",
        protocol: Protocol::Openai,
        base_url: "http://127.0.0.1:11434",
        default_model: "qwen3-coder",
        default_env: None,
    },
];

pub fn preset_spec(name: &str) -> Option<&'static PresetSpec> {
    PRESETS.iter().find(|p| p.name.eq_ignore_ascii_case(name))
}

#[allow(dead_code)]
pub fn preset(name: &str) -> Option<(Protocol, &'static str)> {
    preset_spec(name).map(|p| (p.protocol, p.base_url))
}

/// Parses and validates an upstream base URL, automatically stripping any
/// redundant trailing `/v1` or `/v1/` segment (e.g. `https://relay.example.com/v1`
/// -> `https://relay.example.com`) while preserving versioned non-`/v1` paths
/// such as `/api/paas/v4`, `/api/v3`, and `/v1beta/openai`.
pub(crate) fn normalize_upstream_url(input: &str) -> Result<Url, String> {
    let trimmed = input.trim();
    let mut url = Url::parse(trimmed).map_err(|err| err.to_string())?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return upstream_url(trimmed);
    }
    let orig_trimmed = url.path().trim_end_matches('/');
    let mut path = orig_trimmed.to_owned();
    while path.len() >= 3 && path[path.len() - 3..].eq_ignore_ascii_case("/v1") {
        path.truncate(path.len() - 3);
        while path.ends_with('/') {
            path.pop();
        }
    }
    if path != orig_trimmed {
        url.set_path(&path);
    }
    upstream_url(url.as_str())
}

fn is_version_path_segment(seg: &str) -> bool {
    let bytes = seg.as_bytes();
    bytes.len() >= 2
        && bytes[0].eq_ignore_ascii_case(&b'v')
        && bytes[1].is_ascii_digit()
        && bytes[2..].iter().all(|b| b.is_ascii_alphanumeric())
}

fn base_has_versioned_api_path(base: &Url) -> bool {
    let segs: Vec<&str> = base.path().split('/').filter(|s| !s.is_empty()).collect();
    if segs.last().is_some_and(|s| is_version_path_segment(s)) {
        return true;
    }
    segs.len() >= 2
        && segs[segs.len() - 1].eq_ignore_ascii_case("openai")
        && is_version_path_segment(segs[segs.len() - 2])
}

/// Joins an upstream `base` URL with a gateway API `path` (such as
/// `/v1/chat/completions` or `/v1/responses`), omitting the leading `/v1` when
/// `base` already ends in a versioned API prefix like `/v1beta/openai`,
/// `/api/paas/v4`, or `/api/v3`. Non-versioned prefixes (like Qwen's
/// `/compatible-mode` or root URLs) retain `/v1/...`.
pub(crate) fn join_upstream_url(base: &Url, path: &str) -> String {
    let effective_path = if base_has_versioned_api_path(base) && path.starts_with("/v1/") {
        &path[3..]
    } else {
        path
    };
    format!("{}{}", base.as_str().trim_end_matches('/'), effective_path)
}

pub fn validate_name(kind: &str, name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 64
        || matches!(name, "group" | "all" | "magpie" | "magpie-rust")
        || crate::legacy::is_legacy_reserved_name(name)
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    {
        return Err(format!(
            "invalid {kind} name '{name}': use 1-64 characters of A-Za-z0-9._- (cannot be reserved)"
        ));
    }
    Ok(())
}

pub fn validate_agent(agent: &str) -> Result<(), String> {
    if AGENTS.contains(&agent) {
        Ok(())
    } else {
        Err(format!(
            "unknown agent '{agent}': expected one of {}. Example: `magpie-rust claude <provider/model>`",
            AGENTS.join(", ")
        ))
    }
}

#[derive(Subcommand)]
pub enum PrivacyCmd {
    /// Enable in-memory privacy redaction for outgoing requests and restoration for replies.
    On,
    /// Disable privacy redaction.
    Off,
    /// Show whether privacy redaction is enabled and how many values were redacted this session.
    Status {
        #[arg(long)]
        json: bool,
    },
}

pub fn run_privacy(cmd: PrivacyCmd) -> Result<(), String> {
    match cmd {
        PrivacyCmd::On => {
            update(|reg| {
                reg.privacy_enabled = true;
                Ok((true, ()))
            })?;
            println!(
                "Privacy redaction enabled (in-memory only; original values never touch disk)."
            );
            println!(
                "Next: check `magpie-rust status` or `magpie-rust quota` to see redaction counts."
            );
            Ok(())
        }
        PrivacyCmd::Off => {
            update(|reg| {
                reg.privacy_enabled = false;
                Ok((true, ()))
            })?;
            println!("Privacy redaction disabled.");
            Ok(())
        }
        PrivacyCmd::Status { json: as_json } => {
            let reg = load()?;
            let live = crate::ledger::query_live_privacy();
            let env_forced = std::env::var("MAGPIE_RUST_PRIVACY").ok().is_some_and(|v| {
                matches!(
                    v.trim().to_ascii_lowercase().as_str(),
                    "1" | "true" | "on" | "yes"
                )
            });
            let enabled = live
                .as_ref()
                .and_then(|v| v["enabled"].as_bool())
                .unwrap_or(reg.privacy_enabled || env_forced);
            let redacted = live
                .as_ref()
                .and_then(|v| v["redacted_count"].as_u64())
                .unwrap_or(0);
            let restored = live
                .as_ref()
                .and_then(|v| v["restored_count"].as_u64())
                .unwrap_or(0);
            let unique = live
                .as_ref()
                .and_then(|v| v["unique_values"].as_u64())
                .unwrap_or(0);
            if as_json {
                let out = json!({
                    "enabled": enabled,
                    "gateway_running": live.is_some(),
                    "redacted_count": redacted,
                    "restored_count": restored,
                    "unique_values": unique,
                });
                println!(
                    "{}",
                    serde_json::to_string_pretty(&out).map_err(|e| e.to_string())?
                );
                return Ok(());
            }
            if enabled {
                if live.is_some() {
                    println!(
                        "Privacy redaction: ON  (this session: {redacted} redactions, {restored} restorations, {unique} unique values in memory)"
                    );
                } else {
                    println!(
                        "Privacy redaction: ON  (gateway stopped — start with `magpie-rust up`)"
                    );
                }
            } else {
                println!("Privacy redaction: OFF  (enable with `magpie-rust privacy on`)");
            }
            Ok(())
        }
    }
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

// ---------- CLI Subcommands ----------

#[derive(Subcommand)]
pub enum ProviderCmd {
    /// Add or update a named provider account/endpoint.
    Add(Box<ProviderAddArgs>),
    /// Change only the specified fields of an existing provider.
    Update(Box<edit::UpdateArgs>),
    /// List, preview, apply, or undo an official Codex subscription catalog update.
    SyncCodexCatalog(Box<edit::codex_catalog::SyncArgs>),
    #[command(hide = true)]
    Editor,
    /// List configured providers (API keys are always redacted).
    List {
        #[arg(long)]
        json: bool,
    },
    /// Show details for one provider (API key redacted).
    Show {
        name: String,
        #[arg(long)]
        json: bool,
    },
    /// Test one saved API key slot on a configured model, with a single bounded request.
    Test(crate::provider_test::Args),
    /// Remove a named provider.
    Remove { name: String },
    /// Route alternate request prefixes to an existing provider account.
    #[command(subcommand)]
    Alias(ProviderAliasCmd),
}

#[derive(Subcommand)]
pub enum ProviderAliasCmd {
    /// Add an alternate prefix without creating an account.
    Add { alias: String, provider: String },
    /// Opt one qualified model into a Responses failover group with that exact model on every member.
    Group { model: String, group: String },
    /// List configured aliases.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Remove an alternate prefix without changing its provider.
    Remove { alias: String },
}

fn run_provider_alias(cmd: ProviderAliasCmd) -> Result<(), String> {
    if let ProviderAliasCmd::List { json } = cmd {
        let aliases = load()?.provider_aliases;
        if json {
            println!(
                "{}",
                serde_json::to_string_pretty(&aliases).map_err(|e| e.to_string())?
            );
        } else {
            for (alias, provider) in aliases {
                println!("{alias} -> {provider}");
            }
        }
        return Ok(());
    }

    let path = registry_path().ok_or("cannot find a config directory")?;
    let dir = path.parent().unwrap_or(Path::new("."));
    let _guard = lock_registry_dir(dir, &path)?;
    let (reg, mut document) = read_registry_document(&path)?;
    let mut aliases = reg.provider_aliases.clone();
    let pair = match cmd {
        ProviderAliasCmd::Add { alias, provider } => {
            validate_name("provider alias", &alias)?;
            validate_name("provider", &provider)?;
            if alias == "plugin" || alias == provider {
                return Err(
                    "provider alias must be a non-reserved name distinct from its provider".into(),
                );
            }
            if !reg.providers.contains_key(&provider) {
                return Err("alias target must be an existing provider, not another alias".into());
            }
            Some((alias, provider))
        }
        ProviderAliasCmd::Group { model, group } => {
            let (prefix, suffix) = model.split_once('/').ok_or("use a qualified alias/model")?;
            validate_name("provider alias", prefix)?;
            if suffix.is_empty() || suffix.contains('/') || suffix == "*" {
                return Err("use one explicit bare model after the alias prefix".into());
            }
            let name = group.strip_prefix("group/").unwrap_or(&group);
            let spec = format!("group/{name}");
            reg.validate_model_group(prefix, suffix, &spec).map_err(|_| {
                "group alias requires a flat Responses failover group whose first provider is the prefix's ordinary alias target and whose members all use the exact requested model"
            })?;
            Some((model, spec))
        }
        ProviderAliasCmd::Remove { alias } => {
            if aliases.remove(&alias).is_none() {
                return Ok(());
            }
            None
        }
        ProviderAliasCmd::List { .. } => unreachable!(),
    };
    if let Some((alias, target)) = pair {
        if let Some(existing) = aliases.get(&alias) {
            return if existing == &target {
                Ok(())
            } else {
                Err("alias already points to a different target; remove it before changing its target".into())
            };
        }
        aliases.insert(alias, target);
    }
    // Preserve raw provider, OAuth, route and forward-compatible fields.
    if aliases.is_empty() {
        document.remove("provider_aliases");
    } else {
        document.insert(
            "provider_aliases".into(),
            serde_json::value::to_raw_value(&aliases).map_err(|e| e.to_string())?,
        );
    }
    write_document(&path, &document)?;
    Ok(())
}

#[derive(Args)]
pub struct ProviderAddArgs {
    /// Provider name (presets: anthropic, openai, deepseek, gemini, openrouter, kimi, glm, minimax, qwen, siliconflow, volcengine, ollama; or any custom name).
    pub name: String,
    /// API protocol (defaults from preset, or openai for custom providers).
    #[arg(long, value_enum)]
    pub protocol: Option<Protocol>,
    /// Upstream base URL (trailing /v1 is stripped automatically; defaults from preset when known).
    #[arg(long, value_parser = normalize_upstream_url)]
    pub base_url: Option<Url>,
    /// Authentication mode (`api-key` or `passthrough` to forward the client's own header to its same-protocol official endpoint).
    #[arg(long, value_enum, default_value_t = AuthMode::ApiKey)]
    pub auth: AuthMode,
    /// API key literal, or env reference like `env:ANTHROPIC_API_KEY` / `$ANTHROPIC_API_KEY`.
    #[arg(long)]
    pub api_key: Option<String>,
    /// Comma-separated additional API keys (or `env:VAR` refs) for automatic multi-key failover (429/401/403).
    #[arg(long, value_delimiter = ',')]
    pub api_keys: Vec<String>,
    /// Environment variable holding this provider's API key (preferred over inline keys).
    #[arg(long)]
    pub api_key_env: Option<String>,
    /// Comma-separated model IDs offered by this provider.
    #[arg(long, value_delimiter = ',')]
    pub models: Vec<String>,
    /// Priority (lower number = higher priority, default 100).
    #[arg(long, default_value_t = 100)]
    pub priority: u32,
    /// Relative weight for round-robin routing groups (default 1).
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=100))]
    pub weight: u32,
    /// Register provider as disabled.
    #[arg(long)]
    pub disabled: bool,
    /// Token allowance per reset window for `routing=pace` groups (e.g. `1000000`).
    #[arg(long)]
    pub quota_limit: Option<u64>,
    /// Quota reset cadence for `routing=pace` (`daily`, `weekly`, or `monthly`).
    #[arg(long, value_enum)]
    pub quota_reset: Option<QuotaReset>,
    /// Per-provider privacy policy (`inherit` follows global privacy; `off` skips redaction for a trusted provider).
    #[arg(long, value_enum)]
    pub privacy: Option<ProviderPrivacy>,
}

#[derive(Subcommand)]
pub enum GroupCmd {
    /// Add or update a named routing group with failover, round-robin, usage, or pace strategy.
    Add(GroupAddArgs),
    /// Set or clear the bare Messages models allowed on a failover group's first provider.
    AgentModels {
        name: String,
        #[arg(
            long,
            value_delimiter = ',',
            required_unless_present = "clear",
            conflicts_with = "clear"
        )]
        models: Vec<String>,
        #[arg(long)]
        clear: bool,
    },
    /// List configured routing groups.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Remove a named routing group.
    Remove { name: String },
}

#[derive(Args)]
pub struct GroupAddArgs {
    /// Routing group name (referenced as `group/<name>`).
    pub name: String,
    /// Ordered comma-separated `provider/model` targets (e.g. `anthropic/claude-opus-5-5,openai/gpt-5.2`).
    #[arg(long, alias = "targets", value_delimiter = ',')]
    pub models: Vec<String>,
    /// Routing strategy across targets in the group.
    #[arg(long, alias = "routing", value_enum)]
    pub strategy: Option<GroupStrategy>,
    /// Local budget percentage at which reserve/ceiling defers a provider (1–100, default 80).
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=100))]
    pub ceiling: Option<u8>,
    /// Optional yetone/magpie-style arguments (`models=a,b`, `routing=failover|round-robin|usage|pace|reserve/ceiling|reserve/accounts-first`).
    #[arg(value_name = "SPEC")]
    pub specs: Vec<String>,
}

#[derive(Subcommand)]
pub enum ProfileCmd {
    /// Save current agent model/group routes as a named scene profile.
    Save {
        name: String,
        /// Optional explicit agent=target overrides (repeatable, e.g. --route claude=group/opus-pool).
        #[arg(long = "route")]
        routes: Vec<String>,
    },
    /// Activate a saved profile and re-wire all bound agents losslessly.
    Use {
        name: String,
        /// Update gateway route bindings only without modifying agent config files.
        #[arg(long)]
        no_wire: bool,
    },
    /// List all saved scene profiles.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Delete a saved profile.
    Remove { name: String },
}

#[derive(Args)]
pub struct UseArgs {
    /// Saved profile name (`use <profile>`), or agent name (`claude|codex|opencode|gemini`) when followed by `<target>`.
    pub first: String,
    /// Target model or route group (`<provider>/<model>` or `group/<name>`) when binding an agent.
    pub target: Option<String>,
    /// Save/switch gateway route bindings only without modifying agent config files.
    #[arg(long)]
    pub no_wire: bool,
}

#[derive(Args)]
pub struct AgentShortcutArgs {
    /// Target model, route group, or `passthrough` (`<provider>/<model>`, `group/<name>`, or `passthrough`). Omit to show current route.
    pub target: Option<String>,
    /// Save the gateway route binding only without modifying the agent's config file.
    #[arg(long)]
    pub no_wire: bool,
}

#[derive(Args)]
pub struct SaveShortcutArgs {
    /// Name of the profile to save (shortcut for `profile save <name>`).
    pub name: String,
    /// Optional explicit agent=target overrides (repeatable, e.g. --route claude=group/opus-pool).
    #[arg(long = "route")]
    pub routes: Vec<String>,
}

pub fn run_provider(cmd: ProviderCmd) -> Result<(), String> {
    match cmd {
        ProviderCmd::Alias(cmd) => run_provider_alias(cmd),
        ProviderCmd::Update(args) => edit::run(*args),
        ProviderCmd::SyncCodexCatalog(args) => edit::codex_catalog::run(*args),
        ProviderCmd::Editor => edit::editor(),
        ProviderCmd::Test(args) => crate::provider_test::run(args),
        ProviderCmd::Add(args) => {
            let args = *args;
            validate_name("provider", &args.name)?;
            let preset_defaults = preset_spec(&args.name);
            let protocol = args
                .protocol
                .or_else(|| preset_defaults.map(|p| p.protocol))
                .unwrap_or(Protocol::Openai);
            let base_url = match args.base_url {
                Some(u) => u.as_str().trim_end_matches('/').to_owned(),
                None => preset_defaults
                    .map(|p| p.base_url.to_owned())
                    .ok_or_else(|| {
                        format!(
                            "provider '{}' is not a built-in preset; pass --base-url <URL>",
                            args.name
                        )
                    })?,
            };
            let mut api_key = None;
            let mut api_key_env = args.api_key_env.filter(|s| !s.trim().is_empty());
            if let Some(raw_key) = args
                .api_key
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if let Some(env_ref) = raw_key
                    .strip_prefix("env:")
                    .or_else(|| raw_key.strip_prefix('$'))
                {
                    let env_ref = env_ref.trim();
                    if env_ref.is_empty() {
                        return Err("empty environment variable reference in --api-key".into());
                    }
                    api_key_env = Some(env_ref.to_owned());
                } else {
                    api_key = Some(raw_key.to_owned());
                }
            }
            let mut api_keys: Vec<String> = Vec::new();
            for raw in args.api_keys {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if api_key.as_deref() == Some(trimmed) || api_keys.iter().any(|k| k == trimmed) {
                    continue;
                }
                if api_key.is_none()
                    && api_key_env.is_none()
                    && !trimmed.starts_with("env:")
                    && !trimmed.starts_with('$')
                {
                    api_key = Some(trimmed.to_owned());
                } else {
                    api_keys.push(trimmed.to_owned());
                }
            }
            if args.auth == AuthMode::Oauth {
                return Err(
                    "import OAuth subscription accounts with `magpie-rust auth import codex|claude|gemini|magpie` instead of `provider add --auth oauth`"
                        .into(),
                );
            }
            if args.auth == AuthMode::Passthrough
                && (api_key.is_some() || api_key_env.is_some() || !api_keys.is_empty())
            {
                return Err(
                    "--auth passthrough forwards client headers without storing keys; omit --api-key, --api-keys, and --api-key-env"
                        .into(),
                );
            }
            let mut models: Vec<String> = args
                .models
                .into_iter()
                .map(|m| m.trim().to_owned())
                .filter(|m| !m.is_empty())
                .collect();
            if models.is_empty()
                && let Some(spec) = preset_defaults
            {
                models.push(spec.default_model.to_owned());
            }
            let (_, summary) = update(|reg| {
                let existing_quota_groups = reg
                    .providers
                    .get(&args.name)
                    .map(|p| p.quota_groups.clone())
                    .unwrap_or_default();
                let mut model_caps = reg
                    .providers
                    .get(&args.name)
                    .filter(|p| p.protocol == protocol && p.base_url == base_url)
                    .map(|p| p.model_caps.clone())
                    .unwrap_or_default();
                model_caps.retain(|id, _| models.contains(id));
                let provider = Provider {
                    name: args.name.clone(),
                    protocol,
                    base_url,
                    auth: args.auth,
                    api_key,
                    api_keys,
                    api_key_env,
                    oauth: None,
                    model_caps,
                    models,
                    priority: args.priority,
                    weight: args.weight,
                    enabled: !args.disabled,
                    quota_limit: args.quota_limit,
                    quota_reset: args
                        .quota_reset
                        .or_else(|| args.quota_limit.map(|_| QuotaReset::Daily)),
                    magpie_user_agent: reg
                        .providers
                        .get(&args.name)
                        .is_some_and(|p| p.magpie_user_agent),
                    user_agent: reg
                        .providers
                        .get(&args.name)
                        .and_then(|p| p.user_agent.clone()),
                    quota_groups: existing_quota_groups,
                    privacy: args.privacy.unwrap_or_else(|| {
                        reg.providers
                            .get(&args.name)
                            .map(|p| p.privacy)
                            .unwrap_or_default()
                    }),
                };
                let summary = provider.public_json();
                reg.providers.insert(args.name.clone(), provider);
                Ok((true, summary))
            })?;
            println!(
                "Saved provider '{}' ({} -> {}, key: {}, priority: {}, weight: {})",
                args.name,
                summary["protocol"].as_str().unwrap_or_default(),
                summary["base_url"].as_str().unwrap_or_default(),
                summary["api_key_source"].as_str().unwrap_or("none"),
                args.priority,
                args.weight,
            );
            Ok(())
        }
        ProviderCmd::List { json: as_json } => {
            let reg = load()?;
            let items = reg.providers_public_json();
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&items).map_err(|e| e.to_string())?
                );
                return Ok(());
            }
            if items.is_empty() {
                if let Ok(legacy) = std::env::var("MAGPIE_RUST_UPSTREAM") {
                    println!("No named providers configured yet (using single-upstream {legacy}).");
                    println!(
                        "Add one with: magpie-rust provider add anthropic --api-key-env ANTHROPIC_API_KEY"
                    );
                } else {
                    println!(
                        "No providers configured. Add one with `magpie-rust provider add <name> ...`."
                    );
                }
                return Ok(());
            }
            println!(
                "{:<16} {:<16} {:<36} {:<18} {:<5} {:<4} MODELS",
                "NAME", "PROTOCOL", "BASE URL", "API KEY", "PRIO", "WT"
            );
            for p in items {
                let models = p["models"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join(",")
                    })
                    .unwrap_or_default();
                let key_count = p["api_key_count"].as_u64().unwrap_or(0);
                let count_suffix = if key_count > 1 {
                    format!(" ({key_count})")
                } else {
                    String::new()
                };
                let key_state = format!(
                    "{}{}{}",
                    p["api_key_source"].as_str().unwrap_or("none"),
                    count_suffix,
                    if p["api_key_configured"] == true {
                        " ✓"
                    } else {
                        ""
                    }
                );
                let privacy_suffix = if p["privacy"].as_str() == Some("off") {
                    " [privacy:off]"
                } else {
                    ""
                };
                println!(
                    "{:<16} {:<16} {:<36} {:<18} {:<5} {:<4} {}{}",
                    p["name"].as_str().unwrap_or_default(),
                    p["protocol"].as_str().unwrap_or_default(),
                    p["base_url"].as_str().unwrap_or_default(),
                    key_state,
                    p["priority"].as_u64().unwrap_or(100),
                    p["weight"].as_u64().unwrap_or(1),
                    if models.is_empty() { "-" } else { &models },
                    privacy_suffix,
                );
            }
            Ok(())
        }
        ProviderCmd::Show {
            name,
            json: as_json,
        } => {
            let reg = load()?;
            let Some(p) = reg.providers.get(&name) else {
                return Err(format!(
                    "provider '{name}' not found. Run `magpie-rust provider list` or `magpie-rust provider add {name} ...`."
                ));
            };
            let val = p.public_json();
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&val).map_err(|e| e.to_string())?
                );
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&val).map_err(|e| e.to_string())?
                );
            }
            Ok(())
        }
        ProviderCmd::Remove { name } => {
            update(|reg| {
                reg.imported_scopes.remove(&name);
                if reg.providers.remove(&name).is_none() {
                    return Err(format!(
                        "provider '{name}' not found. Run `magpie-rust provider list` to see configured providers."
                    ));
                }
                Ok((true, ()))
            })?;
            println!("Removed provider '{name}'");
            Ok(())
        }
    }
}

fn set_group_agent_models(name: &str, models: Vec<String>) -> Result<(), String> {
    let path = registry_path().ok_or("cannot find a config directory")?;
    let dir = path.parent().unwrap_or(Path::new("."));
    let _guard = lock_registry_dir(dir, &path)?;
    let (reg, mut document) = read_registry_document(&path)?;
    let name = name.strip_prefix("group/").unwrap_or(name);
    let group = reg.groups.get(name).ok_or("routing group not found")?;
    if !models.is_empty() {
        let (_, provider) = group.messages_primary(&reg).ok_or(
            "agent models require a flat failover group with an Anthropic first provider and no classifier rules",
        )?;
        for model in &models {
            if model.is_empty()
                || model.contains('/')
                || model == "*"
                || !provider.models.contains(model)
            {
                return Err(
                    "each agent model must be a bare model listed by the first provider".into(),
                );
            }
        }
    }

    // Change only this group's allowlist, preserving raw provider data and group settings.
    let mut groups: RegistryDocument = serde_json::from_str(
        document
            .get("groups")
            .ok_or("routing group not found")?
            .get(),
    )
    .map_err(|e| e.to_string())?;
    let mut entry: RegistryDocument =
        serde_json::from_str(groups.get(name).ok_or("routing group not found")?.get())
            .map_err(|e| e.to_string())?;
    if models.is_empty() {
        entry.remove("agent_models");
    } else {
        entry.insert(
            "agent_models".into(),
            serde_json::value::to_raw_value(&models).map_err(|e| e.to_string())?,
        );
    }
    groups.insert(
        name.to_owned(),
        serde_json::value::to_raw_value(&entry).map_err(|e| e.to_string())?,
    );
    document.insert(
        "groups".into(),
        serde_json::value::to_raw_value(&groups).map_err(|e| e.to_string())?,
    );
    write_document(&path, &document)?;
    Ok(())
}

pub fn run_group(cmd: GroupCmd) -> Result<(), String> {
    match cmd {
        GroupCmd::AgentModels { name, models, .. } => set_group_agent_models(&name, models),
        GroupCmd::Add(args) => {
            validate_name("group", &args.name)?;
            let mut raw_models = args.models;
            let mut strategy = args.strategy;
            for spec in args.specs {
                if let Some(rest) = spec
                    .strip_prefix("models=")
                    .or_else(|| spec.strip_prefix("targets="))
                {
                    for item in rest.split(',') {
                        let trimmed = item.trim();
                        if !trimmed.is_empty() {
                            raw_models.push(trimmed.to_owned());
                        }
                    }
                } else if let Some(rest) = spec
                    .strip_prefix("routing=")
                    .or_else(|| spec.strip_prefix("strategy="))
                {
                    strategy = Some(match rest.trim().to_ascii_lowercase().as_str() {
                        "failover" => GroupStrategy::Failover,
                        "round-robin" | "round_robin" | "rr" => GroupStrategy::RoundRobin,
                        "usage" | "least-used" | "least_used" => GroupStrategy::Usage,
                        "pace" => GroupStrategy::Pace,
                        "smart" | "auto" | "default" => GroupStrategy::Smart,
                        "reserve/ceiling" => GroupStrategy::ReserveCeiling,
                        "reserve/accounts-first" => GroupStrategy::ReserveAccountsFirst,
                        other => {
                            return Err(format!(
                                "invalid routing strategy '{other}': expected 'failover', 'round-robin', 'usage', 'pace', 'smart', 'reserve/ceiling', or 'reserve/accounts-first'. Example: `magpie-rust group add {} models=... routing=pace`",
                                args.name
                            ));
                        }
                    });
                } else if spec.contains('/') && !spec.contains('=') {
                    for item in spec.split(',') {
                        let trimmed = item.trim();
                        if !trimmed.is_empty() {
                            raw_models.push(trimmed.to_owned());
                        }
                    }
                } else {
                    return Err(format!(
                        "unrecognized group argument '{spec}': use --models a,b / models=a,b and --strategy / routing=failover|round-robin|usage|pace|reserve/ceiling|reserve/accounts-first"
                    ));
                }
            }
            let strategy = strategy.unwrap_or(GroupStrategy::Failover);
            if args.ceiling.is_some() && strategy != GroupStrategy::ReserveCeiling {
                return Err("--ceiling requires --strategy reserve/ceiling".into());
            }
            let (_, specs) = update(|reg| {
                let mut targets = Vec::new();
                for raw in &raw_models {
                    let target = GroupTarget::parse(raw)?;
                    let nested_group =
                        target.provider == "group" && reg.groups.contains_key(&target.model);
                    if target.provider == "group" && target.model == args.name {
                        return Err("group cannot contain itself (route_group_cycle)".into());
                    }
                    if !nested_group && group_provider(reg, &target).is_none() {
                        return Err(format!(
                            "provider '{}' referenced by '{}' is not configured. Add it first with `magpie-rust provider add {} ...`",
                            target.provider, raw, target.provider
                        ));
                    }
                    targets.push(target);
                }
                if targets.is_empty() {
                    return Err(
                        "at least one provider/model target is required (pass --models a,b or models=a,b)"
                            .into(),
                    );
                }
                let specs: Vec<String> = targets.iter().map(GroupTarget::spec).collect();
                let group = Group {
                    name: args.name.clone(),
                    strategy,
                    reserve_ceiling: args.ceiling,
                    rules: Vec::new(),
                    classifier: None,
                    intent_sure: None,
                    agent_models: Vec::new(),
                    targets,
                };
                reg.groups.insert(args.name.clone(), group);
                Ok((true, specs))
            })?;
            println!(
                "Saved group 'group/{}' (strategy: {}, targets: {})",
                args.name,
                strategy.as_str(),
                specs.join(", ")
            );
            Ok(())
        }
        GroupCmd::List { json: as_json } => {
            let reg = load()?;
            let items = reg.groups_public_json();
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&items).map_err(|e| e.to_string())?
                );
                return Ok(());
            }
            if items.is_empty() {
                println!(
                    "No routing groups configured. Create one with `magpie-rust group add <name> --models <provider/model,...>`."
                );
                return Ok(());
            }
            println!("{:<22} {:<14} TARGETS", "GROUP", "STRATEGY");
            for g in items {
                let targets = g["targets"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|t| t["spec"].as_str())
                            .collect::<Vec<_>>()
                            .join(" -> ")
                    })
                    .unwrap_or_default();
                println!(
                    "group/{:<16} {:<14} {}",
                    g["name"].as_str().unwrap_or_default(),
                    match g["reserve_ceiling"].as_u64() {
                        Some(n) => format!("reserve/ceiling ({n}%)"),
                        None => g["strategy"].as_str().unwrap_or_default().to_string(),
                    },
                    targets
                );
            }
            Ok(())
        }
        GroupCmd::Remove { name } => {
            let clean = name.strip_prefix("group/").unwrap_or(&name);
            update(|reg| {
                if reg.groups.remove(clean).is_none() {
                    return Err(format!(
                        "group '{clean}' not found. Run `magpie-rust group list` to see configured groups."
                    ));
                }
                Ok((true, ()))
            })?;
            println!("Removed group 'group/{clean}'");
            Ok(())
        }
    }
}

pub fn bind_agent(
    agent: &str,
    target: &str,
    no_wire: bool,
    home: Option<PathBuf>,
) -> Result<(), String> {
    validate_agent(agent)?;
    if target == "passthrough" {
        let (prov_name, protocol, base_url) = match agent {
            "claude" => (
                "claude-sub",
                Protocol::Anthropic,
                "https://api.anthropic.com",
            ),
            "codex" => (
                "codex-sub",
                Protocol::OpenaiResponses,
                "https://api.openai.com",
            ),
            "opencode" => ("openai-sub", Protocol::Openai, "https://api.openai.com"),
            "gemini" => (
                "gemini-sub",
                Protocol::Openai,
                "https://generativelanguage.googleapis.com/v1beta/openai",
            ),
            _ => unreachable!(),
        };
        let spec = format!("{prov_name}/*");
        update_with_client_wiring(
            |reg| {
                reg.providers
                    .entry(prov_name.to_owned())
                    .or_insert_with(|| Provider {
                        name: prov_name.to_owned(),
                        protocol,
                        base_url: base_url.to_owned(),
                        auth: AuthMode::Passthrough,
                        api_key: None,
                        api_keys: Vec::new(),
                        api_key_env: None,
                        oauth: None,
                        model_caps: Default::default(),
                        models: Vec::new(),
                        priority: default_priority(),
                        weight: default_weight(),
                        enabled: true,
                        quota_limit: None,
                        quota_reset: None,
                        magpie_user_agent: false,
                        user_agent: None,
                        quota_groups: Vec::new(),
                        privacy: ProviderPrivacy::Inherit,
                    });
                reg.agent_routes.insert(agent.to_owned(), spec.clone());
                Ok(())
            },
            |(), routes| {
                if no_wire {
                    Ok(None)
                } else {
                    crate::clients::wire_batch_with_rollback(home, &[(agent, None)], Some(routes))
                        .map(Some)
                }
            },
        )?;
        println!(
            "Bound agent '{}' -> '{}' (subscription passthrough — client auth forwarded verbatim, never stored or logged){}",
            agent,
            spec,
            if no_wire {
                " [gateway route only]"
            } else {
                " [lossless .magpie-rust.bak wiring updated]"
            }
        );
        return Ok(());
    }
    let (_, (resolved_target, uses_passthrough)) = update_with_client_wiring(
        |reg| {
            let trimmed = target.trim();
            let resolved = if !trimmed.contains('/') {
                if let Some(p) = reg.providers.get(trimmed) {
                    if let Some(first) = p.models.first().filter(|m| !m.trim().is_empty()) {
                        format!("{trimmed}/{}", first.trim())
                    } else if let Some(spec) = preset_spec(trimmed) {
                        format!("{trimmed}/{}", spec.default_model)
                    } else {
                        return Err(format!(
                            "provider '{trimmed}' has no default model configured; pass {trimmed}/<model>"
                        ));
                    }
                } else {
                    trimmed.to_owned()
                }
            } else {
                trimmed.to_owned()
            };
            reg.validate_target_spec(agent, &resolved)?;
            let uses_passthrough = reg.target_uses_passthrough(&resolved);
            reg.agent_routes.insert(agent.to_owned(), resolved.clone());
            Ok((resolved, uses_passthrough))
        },
        |(resolved, uses_passthrough), routes| {
            if no_wire {
                Ok(None)
            } else {
                let wire_target = if *uses_passthrough {
                    None
                } else {
                    Some(resolved.as_str())
                };
                crate::clients::wire_batch_with_rollback(
                    home,
                    &[(agent, wire_target)],
                    Some(routes),
                )
                .map(Some)
            }
        },
    )?;
    println!(
        "Bound agent '{}' -> '{}'{}",
        agent,
        resolved_target,
        match (no_wire, uses_passthrough) {
            (true, false) => " (gateway route only)",
            (true, true) => " (passthrough gateway route only)",
            (false, true) =>
                " (passthrough wiring — client auth & model preserved, backup saved to .magpie-rust.bak)",
            (false, false) => " (gateway route + lossless .magpie-rust.bak wiring updated)",
        }
    );
    Ok(())
}

pub fn run_agent_shortcut(
    agent: &str,
    args: AgentShortcutArgs,
    home: Option<PathBuf>,
) -> Result<(), String> {
    validate_agent(agent)?;
    match args.target {
        Some(target) => bind_agent(agent, &target, args.no_wire, home),
        None => {
            let reg = load()?;
            match reg.agent_routes.get(agent) {
                Some(target) => println!("{agent} -> {target}"),
                None => println!(
                    "{agent}: no model or group bound yet. Run `magpie-rust {agent} <provider/model|group/name>`."
                ),
            }
            Ok(())
        }
    }
}

pub fn run_use(args: UseArgs, home: Option<PathBuf>) -> Result<(), String> {
    match args.target {
        Some(target) => bind_agent(&args.first, &target, args.no_wire, home),
        None => run_profile(
            ProfileCmd::Use {
                name: args.first,
                no_wire: args.no_wire,
            },
            home,
        ),
    }
}

pub fn run_save(args: SaveShortcutArgs, home: Option<PathBuf>) -> Result<(), String> {
    run_profile(
        ProfileCmd::Save {
            name: args.name,
            routes: args.routes,
        },
        home,
    )
}

pub fn run_profile(cmd: ProfileCmd, home: Option<PathBuf>) -> Result<(), String> {
    match cmd {
        ProfileCmd::Save { name, routes } => {
            validate_name("profile", &name)?;
            let (_, route_count) = update(|reg| {
                let mut agent_routes = reg.agent_routes.clone();
                for entry in routes {
                    let Some((agent, target)) = entry.split_once('=') else {
                        return Err(format!(
                            "invalid --route '{entry}': expected <agent>=<provider/model|group/name>"
                        ));
                    };
                    let agent = agent.trim();
                    let target = target.trim();
                    validate_agent(agent)?;
                    reg.validate_target_spec(agent, target)?;
                    agent_routes.insert(agent.to_owned(), target.to_owned());
                }
                let count = agent_routes.len();
                let profile = Profile {
                    name: name.clone(),
                    agent_routes,
                    saved_unix_ms: now_ms(),
                };
                reg.profiles.insert(name.clone(), profile);
                reg.active_profile = Some(name.clone());
                Ok((true, count))
            })?;
            println!("Saved profile '{name}' with {route_count} agent route(s)");
            Ok(())
        }
        ProfileCmd::Use { name, no_wire } => {
            let (_, (route_count, _wire_plan)) = update_with_client_wiring(
                |reg| {
                    let Some(profile) = reg.profiles.get(&name).cloned() else {
                        return Err(format!(
                            "profile '{name}' not found. Run `magpie-rust save {name}` first or check `magpie-rust profile list`."
                        ));
                    };
                    for (agent, target) in &profile.agent_routes {
                        reg.validate_target_spec(agent, target)?;
                    }
                    let wire_plan: Vec<(String, Option<String>)> = profile
                        .agent_routes
                        .iter()
                        .map(|(agent, target)| {
                            let wire_target = if reg.target_uses_passthrough(target) {
                                None
                            } else {
                                Some(target.clone())
                            };
                            (agent.clone(), wire_target)
                        })
                        .collect();
                    let count = profile.agent_routes.len();
                    reg.agent_routes = profile.agent_routes;
                    reg.active_profile = Some(name.clone());
                    Ok((count, wire_plan))
                },
                |(_, wire_plan), routes| {
                    if no_wire || wire_plan.is_empty() {
                        Ok(None)
                    } else {
                        let refs: Vec<(&str, Option<&str>)> = wire_plan
                            .iter()
                            .map(|(a, t)| (a.as_str(), t.as_deref()))
                            .collect();
                        crate::clients::wire_batch_with_rollback(home, &refs, Some(routes))
                            .map(Some)
                    }
                },
            )?;
            println!(
                "Switched to profile '{}' ({} agent route(s){})",
                name,
                route_count,
                if no_wire {
                    ", gateway routes only"
                } else {
                    ", agent configs re-wired"
                }
            );
            Ok(())
        }
        ProfileCmd::List { json: as_json } => {
            let reg = load()?;
            let items = reg.profiles_public_json();
            if as_json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&items).map_err(|e| e.to_string())?
                );
                return Ok(());
            }
            if items.is_empty() {
                println!("No profiles saved. Save one with `magpie-rust profile save <name>`.");
                return Ok(());
            }
            println!("{:<18} {:<8} ROUTES", "PROFILE", "ACTIVE");
            for p in items {
                let routes = p["agent_routes"]
                    .as_object()
                    .map(|m| {
                        m.iter()
                            .map(|(k, v)| format!("{k}={}", v.as_str().unwrap_or_default()))
                            .collect::<Vec<_>>()
                            .join(", ")
                    })
                    .unwrap_or_default();
                println!(
                    "{:<18} {:<8} {}",
                    p["name"].as_str().unwrap_or_default(),
                    if p["active"] == true { "*" } else { "" },
                    if routes.is_empty() { "-" } else { &routes },
                );
            }
            Ok(())
        }
        ProfileCmd::Remove { name } => {
            update(|reg| {
                if reg.profiles.remove(&name).is_none() {
                    return Err(format!(
                        "profile '{name}' not found. Run `magpie-rust profile list` to see saved profiles."
                    ));
                }
                if reg.active_profile.as_deref() == Some(name.as_str()) {
                    reg.active_profile = None;
                }
                Ok((true, ()))
            })?;
            println!("Removed profile '{name}'");
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn linked_registry_stages_oauth_and_key_pools_privately() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("shared");
        let path = tmp.path().join("magpie.json");
        fs::write(&target, "{}").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap();
        symlink("shared", &path).unwrap();
        for (key, value) in [
            ("api_keys", serde_json::json!(["placeholder"])),
            (
                "oauth",
                serde_json::json!({"provider":"codex","refresh_token":"placeholder"}),
            ),
        ] {
            let mut doc = serde_json::json!({"providers":{"demo":{
                "name":"demo","protocol":"openai","base_url":"https://example.invalid"
            }}});
            doc["providers"]["demo"][key] = value;
            let data = serde_json::to_vec(&doc).unwrap();
            assert!(serde_json::from_slice::<Registry>(&data).is_ok());
            let (file, _) = stage_registry(&path, &data).unwrap();
            assert_eq!(
                file.as_file().metadata().unwrap().permissions().mode() & 0o777,
                0o600
            );
            assert_eq!(
                fs::metadata(&target).unwrap().permissions().mode() & 0o777,
                0o644
            );
        }
    }

    #[test]
    fn round_robin_respects_weights_and_includes_all_failover_backups() {
        let mut reg = Registry::default();
        reg.providers.insert(
            "p1".into(),
            Provider {
                name: "p1".into(),
                protocol: Protocol::Openai,
                base_url: "http://127.0.0.1:9001".into(),
                auth: AuthMode::ApiKey,
                api_key: Some("k1".into()),
                api_keys: Vec::new(),
                api_key_env: None,
                oauth: None,
                model_caps: Default::default(),
                models: vec!["m1".into()],
                priority: 10,
                weight: 2,
                enabled: true,
                quota_limit: None,
                quota_reset: None,
                magpie_user_agent: false,
                user_agent: None,
                quota_groups: Vec::new(),
                privacy: ProviderPrivacy::Inherit,
            },
        );
        reg.providers.insert(
            "p2".into(),
            Provider {
                name: "p2".into(),
                protocol: Protocol::Anthropic,
                base_url: "http://127.0.0.1:9002".into(),
                auth: AuthMode::ApiKey,
                api_key: Some("k2".into()),
                api_keys: Vec::new(),
                api_key_env: None,
                oauth: None,
                model_caps: Default::default(),
                models: vec!["m2".into()],
                priority: 20,
                weight: 1,
                enabled: true,
                quota_limit: None,
                quota_reset: None,
                magpie_user_agent: false,
                user_agent: None,
                quota_groups: Vec::new(),
                privacy: ProviderPrivacy::Inherit,
            },
        );
        reg.groups.insert(
            "pool".into(),
            Group {
                name: "pool".into(),
                reserve_ceiling: None,
                rules: Vec::new(),
                classifier: None,
                intent_sure: None,
                agent_models: Vec::new(),
                strategy: GroupStrategy::RoundRobin,
                targets: vec![
                    GroupTarget {
                        provider: "p1".into(),
                        model: "m1".into(),
                    },
                    GroupTarget {
                        provider: "p2".into(),
                        model: "m2".into(),
                    },
                ],
            },
        );

        let store = RegistryStore {
            path: None,
            state: RwLock::new(CachedRegistry {
                stamp: None,
                content_hash: None,
                registry: Arc::new(reg),
            }),
            reload_lock: Mutex::new(()),
            rr_counters: Mutex::new(HashMap::new()),
        };

        let mut primaries = Vec::new();
        for _ in 0..3 {
            let (cands, is_group) = store.resolve("group/pool").unwrap().unwrap();
            assert!(is_group);
            assert_eq!(cands.len(), 2);
            primaries.push(cands[0].provider.name.clone());
        }
        assert_eq!(primaries, vec!["p1", "p1", "p2"]);
    }

    #[test]
    fn provider_public_json_never_exposes_inline_api_key() {
        let p = Provider {
            name: "openai".into(),
            protocol: Protocol::Openai,
            base_url: "https://api.openai.com".into(),
            auth: AuthMode::ApiKey,
            api_key: Some("sk-super-secret-value".into()),
            api_keys: Vec::new(),
            api_key_env: None,
            oauth: None,
            model_caps: Default::default(),
            models: vec!["gpt-5.2".into()],
            priority: 10,
            weight: 1,
            enabled: true,
            quota_limit: None,
            quota_reset: None,
            magpie_user_agent: false,
            user_agent: None,
            quota_groups: Vec::new(),
            privacy: ProviderPrivacy::Inherit,
        };
        let pub_json = p.public_json();
        assert!(!pub_json.to_string().contains("sk-super-secret-value"));
        assert_eq!(pub_json["api_key_configured"], true);
        assert_eq!(pub_json["api_key_source"], "inline");
    }

    #[test]
    fn reserve_accounts_distinguish_auth_and_preserve_unknown_ties() {
        let rank = |account, share, weight, tokens| {
            reserve_rank(
                GroupStrategy::ReserveAccountsFirst,
                80,
                account,
                share,
                weight,
                tokens,
            )
        };
        let unknown = rank(true, None, 1, 100);
        let used = rank(true, Some((1, 2)), 1, 0);
        assert!(unknown.compare(&rank(true, Some((0, 10)), 9, 0)).is_eq());
        assert!(unknown.compare(&used).is_lt());
        assert!(used.compare(&rank(true, Some((2, 3)), 1, 0)).is_lt());
        assert!(used.compare(&rank(false, Some((0, 100)), 99, 0)).is_lt());
        assert!(
            rank(false, None, 3, 900)
                .compare(&rank(false, None, 1, 0))
                .is_lt()
        );
        assert!(
            rank(false, None, 1, 2)
                .compare(&rank(false, None, 1, 3))
                .is_lt()
        );
    }

    #[test]
    fn reserve_ceiling_is_inclusive_and_keeps_backups() {
        let rank = |share| reserve_rank(GroupStrategy::ReserveCeiling, 80, false, share, 1, 0);
        assert!(rank(None).compare(&rank(Some((79, 100)))).is_eq());
        assert!(rank(Some((79, 100))).compare(&rank(Some((4, 5)))).is_lt());
        assert!(
            rank(Some((4, 5)))
                .compare(&rank(Some((u64::MAX, u64::MAX))))
                .is_lt()
        );
    }

    #[test]
    fn pace_prefers_higher_remaining_per_time_over_usage_order() {
        let mut reg = Registry::default();
        // monthly_big has 150k remaining over a whole month; daily_urgent has 100k remaining today.
        // At any point where > 1.5 days remain in the month, daily_urgent has a higher burn rate
        // (remaining / secs_until_reset) even if monthly_big has more absolute quota or 0 prior usage.
        reg.providers.insert(
            "monthly_big".into(),
            Provider {
                name: "monthly_big".into(),
                protocol: Protocol::Openai,
                base_url: "http://127.0.0.1:9101".into(),
                auth: AuthMode::ApiKey,
                api_key: Some("k1".into()),
                api_keys: Vec::new(),
                api_key_env: None,
                oauth: None,
                model_caps: Default::default(),
                models: vec!["m".into()],
                priority: 10,
                weight: 1,
                enabled: true,
                quota_limit: Some(150_000),
                quota_reset: Some(QuotaReset::Monthly),
                magpie_user_agent: false,
                user_agent: None,
                quota_groups: Vec::new(),
                privacy: ProviderPrivacy::Inherit,
            },
        );
        reg.providers.insert(
            "daily_urgent".into(),
            Provider {
                name: "daily_urgent".into(),
                protocol: Protocol::Openai,
                base_url: "http://127.0.0.1:9102".into(),
                auth: AuthMode::ApiKey,
                api_key: Some("k2".into()),
                api_keys: Vec::new(),
                api_key_env: None,
                oauth: None,
                model_caps: Default::default(),
                models: vec!["m".into()],
                priority: 20,
                weight: 1,
                enabled: true,
                quota_limit: Some(100_000),
                quota_reset: Some(QuotaReset::Daily),
                magpie_user_agent: false,
                user_agent: None,
                quota_groups: Vec::new(),
                privacy: ProviderPrivacy::Inherit,
            },
        );
        reg.groups.insert(
            "pace-pool".into(),
            Group {
                name: "pace-pool".into(),
                reserve_ceiling: None,
                rules: Vec::new(),
                classifier: None,
                intent_sure: None,
                agent_models: Vec::new(),
                strategy: GroupStrategy::Pace,
                targets: vec![
                    GroupTarget {
                        provider: "monthly_big".into(),
                        model: "m".into(),
                    },
                    GroupTarget {
                        provider: "daily_urgent".into(),
                        model: "m".into(),
                    },
                ],
            },
        );
        reg.groups.insert(
            "usage-pool".into(),
            Group {
                name: "usage-pool".into(),
                reserve_ceiling: None,
                rules: Vec::new(),
                classifier: None,
                intent_sure: None,
                agent_models: Vec::new(),
                strategy: GroupStrategy::Usage,
                targets: vec![
                    GroupTarget {
                        provider: "monthly_big".into(),
                        model: "m".into(),
                    },
                    GroupTarget {
                        provider: "daily_urgent".into(),
                        model: "m".into(),
                    },
                ],
            },
        );

        let dir = tempfile::tempdir().unwrap();
        let ledger = crate::ledger::UsageLedger::open(Some(dir.path().to_path_buf()));
        // Give daily_urgent 20,000 tokens of prior usage (80k remaining today), while monthly_big has 0 usage.
        let ctx = crate::ledger::RecordContext {
            provider: "daily_urgent".into(),
            group: None,
            agent: "claude".into(),
            client: "Claude Code".into(),
            caller: None,
            model: Some("m".into()),
            request_model: Some("m".into()),
            account: None,
            route: "/v1/chat/completions".into(),
            input_bytes: 100,
            price: None,
            ttfb_ms: None,
        };
        ledger.record_completion(&ctx, 200, false, 100, Some(15_000), Some(5_000));

        let store = RegistryStore {
            path: None,
            state: RwLock::new(CachedRegistry {
                stamp: None,
                content_hash: None,
                registry: Arc::new(reg),
            }),
            reload_lock: Mutex::new(()),
            rr_counters: Mutex::new(HashMap::new()),
        };

        // `usage` picks monthly_big (0 < 20,000 used tokens).
        let (usage_cands, _) = store
            .resolve_with_usage("group/usage-pool", Some(&ledger))
            .unwrap()
            .unwrap();
        assert_eq!(usage_cands[0].provider.name, "monthly_big");

        // `pace` compares remaining / seconds_until_reset: if > 2 days remain in the month,
        // daily_urgent (80k / <=1d) beats monthly_big (150k / >2d).
        let now_ms = crate::share::now_unix_ms();
        let (_, day_end) = QuotaReset::Daily.window(now_ms);
        let (_, month_end) = QuotaReset::Monthly.window(now_ms);
        let daily_rate = 80_000.0 / ((day_end.saturating_sub(now_ms) / 1000).max(1) as f64);
        let monthly_rate = 150_000.0 / ((month_end.saturating_sub(now_ms) / 1000).max(1) as f64);
        let (pace_cands, _) = store
            .resolve_with_usage("group/pace-pool", Some(&ledger))
            .unwrap()
            .unwrap();
        let expected = if daily_rate > monthly_rate {
            "daily_urgent"
        } else {
            "monthly_big"
        };
        assert_eq!(pace_cands[0].provider.name, expected);
    }

    #[test]
    fn persist_and_read_retry_recover_from_transient_windows_errors() {
        let mut persist_calls = 0usize;
        let res = retry_persist_loop(
            "temp-payload".to_owned(),
            WINDOWS_FS_MAX_RETRIES,
            is_transient_windows_fs_error,
            |_| Duration::from_millis(0),
            |payload| {
                assert_eq!(payload, "temp-payload");
                persist_calls += 1;
                match persist_calls {
                    1 => Err((
                        payload,
                        io::Error::new(io::ErrorKind::PermissionDenied, "busy"),
                    )),
                    2 => Err((payload, io::Error::from_raw_os_error(5))),
                    3 => Err((payload, io::Error::from_raw_os_error(32))),
                    _ => Ok(()),
                }
            },
        );
        assert!(
            res.is_ok(),
            "transient persist errors should recover: {res:?}"
        );
        assert_eq!(persist_calls, 4);

        let mut read_calls = 0usize;
        let read_res = retry_read_loop(
            WINDOWS_FS_MAX_RETRIES,
            is_transient_windows_fs_error,
            |_| Duration::from_millis(0),
            || {
                read_calls += 1;
                match read_calls {
                    1 => Err(io::Error::from_raw_os_error(5)),
                    2 => Err(io::Error::from_raw_os_error(32)),
                    _ => Ok("{\"schema_version\":1}".to_owned()),
                }
            },
        );
        assert_eq!(read_res.unwrap(), "{\"schema_version\":1}");
        assert_eq!(read_calls, 3);
    }

    #[test]
    fn persist_retry_short_circuits_on_non_transient_or_readonly_and_bounds_retries() {
        // Non-transient error fails immediately on attempt 1.
        let mut non_transient_calls = 0usize;
        let err = retry_persist_loop(
            (),
            WINDOWS_FS_MAX_RETRIES,
            is_transient_windows_fs_error,
            |_| Duration::from_millis(0),
            |t| {
                non_transient_calls += 1;
                Err((t, io::Error::new(io::ErrorKind::NotFound, "missing")))
            },
        )
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert_eq!(non_transient_calls, 1);

        // Read-only target file short-circuits retry immediately (zero retries).
        let dir = tempfile::tempdir().unwrap();
        let ro_file = dir.path().join("magpie.json");
        fs::write(&ro_file, "{}\n").unwrap();
        let mut perms = fs::metadata(&ro_file).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&ro_file, perms).unwrap();
        assert!(target_is_readonly(&ro_file));

        let mut ro_calls = 0usize;
        let err = retry_persist_loop(
            (),
            WINDOWS_FS_MAX_RETRIES,
            |e| is_transient_windows_fs_error(e) && !target_is_readonly(&ro_file),
            |_| Duration::from_millis(0),
            |t| {
                ro_calls += 1;
                Err((t, io::Error::from_raw_os_error(5)))
            },
        )
        .unwrap_err();
        assert_eq!(err.raw_os_error(), Some(5));
        assert_eq!(ro_calls, 1);

        // Restore write permission so TempDir cleanup succeeds on Windows.
        #[allow(clippy::permissions_set_readonly_false)]
        {
            let mut rw = fs::metadata(&ro_file).unwrap().permissions();
            rw.set_readonly(false);
            fs::set_permissions(&ro_file, rw).unwrap();
        }

        // Persistent transient errors stop after exactly max_retries + 1 attempts.
        let mut exhaust_calls = 0usize;
        let err = retry_persist_loop(
            (),
            3,
            is_transient_windows_fs_error,
            |_| Duration::from_millis(0),
            |t| {
                exhaust_calls += 1;
                Err((t, io::Error::from_raw_os_error(32)))
            },
        )
        .unwrap_err();
        assert_eq!(err.raw_os_error(), Some(32));
        assert_eq!(exhaust_calls, 4);
    }

    #[test]
    fn shared_lock_reads_succeed_in_readonly_dir_and_under_concurrent_updates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("magpie.json");

        // Concurrent readers (RegistryStore::snapshot + load_from_path) and writers (update_at)
        // never deadlock and preserve every update.
        save_to_path(&path, &Registry::default()).unwrap();
        let store = Arc::new(RegistryStore::open(Some(path.clone())).unwrap());
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));

        let reader_store = Arc::clone(&store);
        let reader_path = path.clone();
        let reader_stop = Arc::clone(&stop);
        let reader = std::thread::spawn(move || {
            let mut reads = 0usize;
            while !reader_stop.load(std::sync::atomic::Ordering::Relaxed) {
                let _ = reader_store.snapshot();
                let _ = load_from_path(&reader_path).unwrap();
                reads += 1;
            }
            reads
        });

        for i in 0..16 {
            update_at(&path, |reg| {
                reg.providers.insert(
                    format!("p-{i}"),
                    Provider {
                        name: format!("p-{i}"),
                        protocol: Protocol::Openai,
                        base_url: "http://127.0.0.1:19999".into(),
                        auth: AuthMode::ApiKey,
                        api_key: Some(format!("sk-{i}")),
                        api_keys: Vec::new(),
                        api_key_env: None,
                        oauth: None,
                        model_caps: Default::default(),
                        models: vec!["m".into()],
                        priority: 100,
                        weight: 1,
                        enabled: true,
                        quota_limit: None,
                        quota_reset: None,
                        magpie_user_agent: false,
                        user_agent: None,
                        quota_groups: Vec::new(),
                        privacy: ProviderPrivacy::Inherit,
                    },
                );
                Ok((true, ()))
            })
            .unwrap();
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let reads = reader.join().unwrap();
        assert!(reads > 0);
        assert_eq!(store.snapshot().providers.len(), 16);

        // Read-only directory without magpie.lock remains readable without creating lock files.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let ro_dir = dir.path().join("ro-no-lock");
            fs::create_dir_all(&ro_dir).unwrap();
            let ro_path = ro_dir.join("magpie.json");
            save_to_path(&ro_path, &Registry::default()).unwrap();
            fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555)).unwrap();

            assert!(load_from_path(&ro_path).is_ok());
            assert!(!ro_dir.join("magpie.lock").exists());
            let write_err = update_at(&ro_path, |reg| {
                reg.privacy_enabled = true;
                Ok((true, ()))
            })
            .unwrap_err();
            let expected_prefix = format!("cannot write {}: ", ro_path.display());
            let suffix = write_err
                .strip_prefix(&expected_prefix)
                .unwrap_or_else(|| panic!("unexpected read-only error: {write_err}"));
            assert!(
                !suffix.contains(".tmp") && !suffix.contains("at path"),
                "leaked temp path in error suffix: {write_err}"
            );

            fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[test]
    fn stat_before_read_skips_unchanged_registry_file_and_reloads_on_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("magpie.json");
        save_to_path(&path, &Registry::default()).unwrap();

        let (stamp, hash, reg) = load_with_stamp_and_hash(&path).unwrap();
        assert!(stamp.is_some());
        assert!(hash.is_some());
        assert!(reg.providers.is_empty());

        // Passing the same stamp + content hash must short-circuit without re-parsing JSON.
        assert!(
            load_with_stamp_if_changed_unlocked(&path, stamp, hash)
                .unwrap()
                .is_none()
        );

        // Even if the file is updated atomically, the new stamp/hash is detected and reloaded.
        update_at(&path, |r| {
            r.privacy_enabled = true;
            Ok((true, ()))
        })
        .unwrap();
        let reloaded = load_with_stamp_if_changed_unlocked(&path, stamp, hash)
            .unwrap()
            .expect("changed registry must reload");
        assert_ne!(reloaded.0, stamp);
        assert!(reloaded.2.privacy_enabled);

        // Subsequent check with the new stamp + hash short-circuits again.
        assert!(
            load_with_stamp_if_changed_unlocked(&path, reloaded.0, reloaded.1)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn registry_store_detects_same_tick_same_length_in_place_overwrite() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("magpie.json");

        let mut reg = Registry::default();
        reg.agent_routes
            .insert("claude".into(), "prov/mod-aaa".into());
        save_to_path(&path, &reg).unwrap();

        let orig_mtime = fs::metadata(&path).unwrap().modified().unwrap();
        let orig_len = fs::metadata(&path).unwrap().len();

        let store = RegistryStore::open(Some(path.clone())).unwrap();
        assert_eq!(
            store
                .snapshot()
                .agent_routes
                .get("claude")
                .map(String::as_str),
            Some("prov/mod-aaa")
        );

        // Overwrite in-place with identical length ("mod-aaa" -> "mod-bbb") AND restore exact mtime.
        let replaced = fs::read_to_string(&path)
            .unwrap()
            .replace("mod-aaa", "mod-bbb");
        assert_eq!(replaced.len() as u64, orig_len);
        {
            let mut f = fs::OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(&path)
                .unwrap();
            f.write_all(replaced.as_bytes()).unwrap();
            f.flush().unwrap();
            f.set_modified(orig_mtime).unwrap();
        }
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), orig_mtime);
        assert_eq!(fs::metadata(&path).unwrap().len(), orig_len);

        // Racily-clean window MUST catch the in-place edit immediately!
        assert_eq!(
            store
                .snapshot()
                .agent_routes
                .get("claude")
                .map(String::as_str),
            Some("prov/mod-bbb")
        );
    }

    #[cfg(unix)]
    #[test]
    fn staged_client_wiring_rolls_back_on_toctou_persist_failure() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let cfg_dir = home.join(".config/magpie-rust");
        let locks_dir = cfg_dir.join("locks");
        let claude_dir = home.join(".claude");
        fs::create_dir_all(&locks_dir).unwrap();
        fs::create_dir_all(&claude_dir).unwrap();

        let reg_path = cfg_dir.join("magpie.json");
        save_to_path(&reg_path, &Registry::default()).unwrap();
        let reg_before = fs::read(&reg_path).unwrap();

        let claude_settings = claude_dir.join("settings.json");
        let claude_orig = b"{\"theme\":\"orig\"}\n";
        fs::write(&claude_settings, claude_orig).unwrap();

        let err = update_with_client_wiring_at(
            &reg_path,
            |reg| {
                reg.agent_routes.insert("claude".into(), "p1/m1".into());
                Ok(())
            },
            |(), routes| {
                let tx = crate::clients::wire_batch_with_rollback(
                    Some(home.to_path_buf()),
                    &[("claude", Some("p1/m1"))],
                    Some(routes),
                )?;
                // Verify client was wired before the simulated TOCTOU persist failure.
                assert_ne!(fs::read(&claude_settings).unwrap().as_slice(), claude_orig);
                assert!(claude_dir.join("settings.json.magpie-rust.bak").exists());
                assert!(claude_dir.join("settings.json.magpie-rust.json").exists());
                // Simulate config directory turning read-only between stage and persist.
                fs::set_permissions(&cfg_dir, fs::Permissions::from_mode(0o555)).unwrap();
                Ok(Some(tx))
            },
        )
        .unwrap_err();

        fs::set_permissions(&cfg_dir, fs::Permissions::from_mode(0o755)).unwrap();

        assert!(
            err.contains("cannot write") && err.contains("magpie.json"),
            "unexpected persist error: {err}"
        );
        // Client file must be rolled back byte-for-byte with zero leftover sidecars.
        assert_eq!(fs::read(&claude_settings).unwrap().as_slice(), claude_orig);
        assert!(!claude_dir.join("settings.json.magpie-rust.bak").exists());
        assert!(!claude_dir.join("settings.json.magpie-rust.json").exists());
        assert_eq!(fs::read(&reg_path).unwrap(), reg_before);
    }

    #[test]
    fn nested_groups_reject_cycles_and_bound_depth() {
        let mut reg = Registry::default();
        reg.groups.insert(
            "a".into(),
            Group {
                name: "a".into(),
                strategy: GroupStrategy::Failover,
                reserve_ceiling: None,
                rules: Vec::new(),
                classifier: None,
                intent_sure: None,
                agent_models: Vec::new(),
                targets: vec![GroupTarget {
                    provider: "group".into(),
                    model: "b".into(),
                }],
            },
        );
        reg.groups.insert(
            "b".into(),
            Group {
                name: "b".into(),
                strategy: GroupStrategy::Failover,
                reserve_ceiling: None,
                rules: Vec::new(),
                classifier: None,
                intent_sure: None,
                agent_models: Vec::new(),
                targets: vec![GroupTarget {
                    provider: "group".into(),
                    model: "a".into(),
                }],
            },
        );
        let store = RegistryStore::open(None).unwrap();
        assert!(matches!(
            store.resolve_in_registry(&reg, "group/a", None),
            Err("route_group_cycle")
        ));
    }

    #[test]
    fn intent_rule_reorders_targets_without_a_classifier_call() {
        let mut reg = Registry::default();
        for (name, model) in [("one", "m1"), ("two", "m2")] {
            reg.providers.insert(
                name.into(),
                Provider {
                    name: name.into(),
                    protocol: Protocol::Openai,
                    base_url: "http://127.0.0.1".into(),
                    auth: AuthMode::Passthrough,
                    magpie_user_agent: false,
                    user_agent: None,
                    api_key: None,
                    api_keys: Vec::new(),
                    api_key_env: None,
                    oauth: None,
                    models: vec![model.into()],
                    model_caps: BTreeMap::new(),
                    priority: 100,
                    weight: 1,
                    enabled: true,
                    quota_limit: None,
                    quota_reset: None,
                    quota_groups: Vec::new(),
                    privacy: ProviderPrivacy::Inherit,
                },
            );
        }
        reg.groups.insert(
            "g".into(),
            Group {
                name: "g".into(),
                strategy: GroupStrategy::Failover,
                reserve_ceiling: None,
                rules: vec![GroupRule {
                    target: "two/m2".into(),
                    intent: Some("tests".into()),
                    more: Vec::new(),
                    tokens: None,
                    images: false,
                    effort: None,
                    agents: Vec::new(),
                }],
                classifier: Some("one/m1".into()),
                intent_sure: None,
                agent_models: Vec::new(),
                targets: vec![
                    GroupTarget {
                        provider: "one".into(),
                        model: "m1".into(),
                    },
                    GroupTarget {
                        provider: "two".into(),
                        model: "m2".into(),
                    },
                ],
            },
        );
        let store = RegistryStore::open(None).unwrap();
        let got = store
            .resolve_in_registry_with_intent(&reg, "group/g", None, Some("tests"))
            .unwrap()
            .unwrap()
            .0;
        assert_eq!(got[0].provider.name, "two");
    }

    #[test]
    fn rule_conditions_require_every_declared_condition_and_fall_back() {
        let mut reg = Registry::default();
        for (name, model) in [("one", "m1"), ("two", "m2")] {
            reg.providers.insert(
                name.into(),
                Provider {
                    name: name.into(),
                    protocol: Protocol::Openai,
                    base_url: "http://127.0.0.1".into(),
                    auth: AuthMode::Passthrough,
                    magpie_user_agent: false,
                    user_agent: None,
                    api_key: None,
                    api_keys: Vec::new(),
                    api_key_env: None,
                    oauth: None,
                    models: vec![model.into()],
                    model_caps: BTreeMap::new(),
                    priority: 100,
                    weight: 1,
                    enabled: true,
                    quota_limit: None,
                    quota_reset: None,
                    quota_groups: Vec::new(),
                    privacy: ProviderPrivacy::Inherit,
                },
            );
        }
        reg.groups.insert(
            "g".into(),
            Group {
                name: "g".into(),
                strategy: GroupStrategy::Failover,
                reserve_ceiling: None,
                rules: vec![GroupRule {
                    target: "two/m2".into(),
                    intent: None,
                    more: Vec::new(),
                    tokens: Some(100),
                    images: true,
                    effort: Some("high".into()),
                    agents: vec!["claude".into()],
                }],
                classifier: Some("one/m1".into()),
                intent_sure: None,
                agent_models: Vec::new(),
                targets: vec![
                    GroupTarget {
                        provider: "one".into(),
                        model: "m1".into(),
                    },
                    GroupTarget {
                        provider: "two".into(),
                        model: "m2".into(),
                    },
                ],
            },
        );
        let store = RegistryStore::open(None).unwrap();
        let base = RuleContext {
            tokens: 99,
            images: true,
            effort: Some("high"),
            agent: Some("claude"),
            ..RuleContext::default()
        };
        let got = store
            .resolve_in_registry_with_context(&reg, "group/g", None, &base)
            .unwrap()
            .unwrap()
            .0;
        assert_eq!(got[0].provider.name, "one");
        let hit = RuleContext {
            tokens: 100,
            ..base
        };
        let got = store
            .resolve_in_registry_with_context(&reg, "group/g", None, &hit)
            .unwrap()
            .unwrap()
            .0;
        assert_eq!(got[0].provider.name, "two");
    }

    fn test_provider_named(name: &str) -> Provider {
        Provider {
            name: name.into(),
            protocol: Protocol::Anthropic,
            base_url: "http://127.0.0.1".into(),
            auth: AuthMode::Passthrough,
            magpie_user_agent: false,
            user_agent: None,
            api_key: None,
            api_keys: Vec::new(),
            api_key_env: None,
            oauth: None,
            models: Vec::new(),
            model_caps: BTreeMap::new(),
            priority: 100,
            weight: 1,
            enabled: true,
            quota_limit: None,
            quota_reset: None,
            quota_groups: Vec::new(),
            privacy: ProviderPrivacy::Inherit,
        }
    }

    #[test]
    fn route_cursor_allocates_a_child_turn_only_on_entry() {
        let mut reg = Registry::default();
        for name in ["a", "b", "c"] {
            let mut p = test_provider_named(name);
            p.models = vec!["m".into()];
            reg.providers.insert(name.into(), p);
        }
        let target = |provider: &str, model: &str| GroupTarget {
            provider: provider.into(),
            model: model.into(),
        };
        let group = |name: &str, strategy, targets| Group {
            name: name.into(),
            strategy,
            reserve_ceiling: None,
            rules: Vec::new(),
            classifier: None,
            intent_sure: None,
            agent_models: Vec::new(),
            targets,
        };
        reg.groups.insert(
            "child".into(),
            group(
                "child",
                GroupStrategy::RoundRobin,
                vec![target("a", "m"), target("b", "m")],
            ),
        );
        reg.groups.insert(
            "parent".into(),
            group(
                "parent",
                GroupStrategy::Failover,
                vec![target("c", "m"), target("group", "child")],
            ),
        );
        let store = RegistryStore::open(None).unwrap();
        let names = |cursor: &RouteCursor| -> Vec<String> {
            cursor
                .order(&store)
                .into_iter()
                .map(|leaf| cursor.leaves()[leaf].provider.name.clone())
                .collect()
        };
        let plan = || {
            let plan = store
                .resolve_plan(&reg, "group/parent", None, &RuleContext::default())
                .unwrap()
                .unwrap();
            RouteCursor::new(plan)
        };
        // Previewing and serving from C never enter the child.
        for _ in 0..3 {
            let mut cursor = plan();
            assert_eq!(names(&cursor), ["c", "a", "b"]);
            let first = cursor.order(&store)[0];
            assert!(!cursor.enter_leaf(first, &store));
        }
        assert_eq!(store.peek_rotation("child"), 0);
        // Entering the child allocates exactly one turn, cached for the request.
        let mut cursor = plan();
        let a = cursor.order(&store)[1];
        assert!(cursor.enter_leaf(a, &store));
        assert!(!cursor.enter_leaf(a, &store));
        assert_eq!(store.peek_rotation("child"), 1);
        // A concurrent request takes the next turn; the first keeps its order.
        let mut other = plan();
        assert_eq!(names(&other), ["c", "b", "a"]);
        let b = other.order(&store)[1];
        assert!(other.enter_leaf(b, &store));
        assert_eq!(names(&cursor), ["c", "a", "b"]);
        assert_eq!(names(&other), ["c", "b", "a"]);
        assert_eq!(store.peek_rotation("child"), 2);
    }

    #[test]
    fn provider_editor_create_is_single_lock_atomic_and_preserves_duplicates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("magpie.json");

        // 1) Normal atomic creation persists record and inline key in one write (0o600 on Unix).
        let created = edit::editor_for_test(
            &path,
            json!({
                "action": "create",
                "preset": "deepseek",
                "name": "deepseek",
                "api_key": "sk-original-secret-111",
                "models": ["deepseek-v4"],
            }),
        );
        assert_eq!(created["ok"], true);
        assert_eq!(created["name"], "deepseek");
        assert_eq!(created["created"], true);
        let raw_before = fs::read_to_string(&path).unwrap();
        assert!(raw_before.contains("sk-original-secret-111"));
        assert!(raw_before.contains("https://api.deepseek.com"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "magpie.json must be written with 0600 mode");
        }

        // 2) Duplicate create MUST reject with providerExists and keep existing config + key 100% intact.
        let dup = edit::editor_for_test(
            &path,
            json!({
                "action": "create",
                "preset": "openai",
                "name": "deepseek",
                "api_key": "sk-attacker-overwrite-222",
                "models": ["gpt-5.5"],
            }),
        );
        assert_eq!(dup["error"], "providerExists");
        let raw_after_dup = fs::read_to_string(&path).unwrap();
        assert_eq!(
            raw_after_dup, raw_before,
            "duplicate create must neither overwrite nor delete existing provider"
        );
        assert!(raw_after_dup.contains("sk-original-secret-111"));
        assert!(!raw_after_dup.contains("sk-attacker-overwrite-222"));

        // 3) Pre-write validation failure leaves 0 partial/orphan records.
        let bad_cred = edit::editor_for_test(
            &path,
            json!({
                "action": "create",
                "preset": "openai",
                "name": "orphan-candidate",
                "api_key": "env:OPENAI_API_KEY",
            }),
        );
        assert_eq!(bad_cred["error"], "providerCredentials");
        let raw_after_bad = fs::read_to_string(&path).unwrap();
        assert!(!raw_after_bad.contains("orphan-candidate"));
        assert_eq!(raw_after_bad, raw_before);

        // 4) Read-only directory write failure leaves 0 partial/orphan files.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let ro_dir = dir.path().join("readonly-reg");
            fs::create_dir(&ro_dir).unwrap();
            let ro_path = ro_dir.join("magpie.json");
            fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o555)).unwrap();
            let write_fail = edit::editor_for_test(
                &ro_path,
                json!({
                    "action": "create",
                    "preset": "deepseek",
                    "name": "ro-provider",
                    "api_key": "sk-readonly-333",
                }),
            );
            fs::set_permissions(&ro_dir, fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!(write_fail["error"], "providerWriteError");
            assert!(
                !ro_path.exists(),
                "failed write must not leave behind a partial magpie.json"
            );
        }

        // 5) Oversized stdin payload (>256 KiB) is rejected with providerInvalid without touching disk.
        let oversized = vec![b' '; 256 * 1024 + 16];
        let over_res = edit::editor_bytes_for_test(&path, &oversized);
        assert_eq!(over_res["error"], "providerInvalid");
        assert_eq!(fs::read_to_string(&path).unwrap(), raw_before);

        // 6) `list` with unknown extra fields is rejected with providerInvalid.
        let bad_list = edit::editor_for_test(&path, json!({ "action": "list", "extra": 1 }));
        assert_eq!(bad_list["error"], "providerInvalid");
    }
}
