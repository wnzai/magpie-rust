//! Explicit upstream HTTP/HTTPS proxy configuration with mandatory loopback bypass
//! and credential redaction.
//!
//! By default Magpie-Rust connects directly to upstreams (`.no_proxy()`) so a stale
//! shell proxy variable never silently breaks the local gateway. Users who need an
//! upstream proxy can opt in explicitly via `--upstream-proxy <url|env>` or
//! `MAGPIE_RUST_UPSTREAM_PROXY`.

use std::{
    env,
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
};

use reqwest::Url;

pub const ENV_VAR: &str = "MAGPIE_RUST_UPSTREAM_PROXY";

const SHELL_PROXY_VAR_PAIRS: &[(&str, &str)] = &[
    ("HTTPS_PROXY", "https_proxy"),
    ("HTTP_PROXY", "http_proxy"),
    ("ALL_PROXY", "all_proxy"),
];

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum UpstreamProxy {
    /// Default: always connect directly (ignore shell proxy environment variables).
    #[default]
    Off,
    /// Opt in to standard `HTTPS_PROXY`/`HTTP_PROXY`/`ALL_PROXY`/`NO_PROXY` env vars
    /// (loopback addresses are still always bypassed).
    Env,
    /// Route non-loopback upstream traffic through an explicit `http://` or `https://` proxy URL.
    Url(Url),
}

impl UpstreamProxy {
    pub fn is_enabled(&self) -> bool {
        !matches!(self, Self::Off)
    }

    /// Parses a CLI flag / environment / config value.
    /// Accepts `off` | `none` | `direct` | `""`, `env`, or an `http://` / `https://` proxy URL.
    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("off")
            || trimmed.eq_ignore_ascii_case("none")
            || trimmed.eq_ignore_ascii_case("direct")
        {
            return Ok(Self::Off);
        }
        if trimmed.eq_ignore_ascii_case("env") {
            return Ok(Self::Env);
        }
        let url = Url::parse(trimmed).map_err(|err| {
            format!(
                "invalid upstream proxy: expected 'env', 'off', or an http:// or https:// URL ({err})"
            )
        })?;
        match url.scheme() {
            "http" | "https" => {}
            scheme if scheme.starts_with("socks") => {
                return Err(format!(
                    "unsupported upstream proxy scheme '{scheme}': only http:// and https:// proxy URLs (or 'env') are supported"
                ));
            }
            scheme => {
                return Err(format!(
                    "unsupported upstream proxy scheme '{scheme}': expected http://, https://, 'env', or 'off'"
                ));
            }
        }
        if url.host_str().is_none() || url.query().is_some() || url.fragment().is_some() {
            return Err(
                "invalid upstream proxy URL: expected http:// or https:// with a host and no query or fragment"
                    .to_owned(),
            );
        }
        Ok(Self::Url(url))
    }

    /// Loads the effective upstream proxy from `MAGPIE_RUST_UPSTREAM_PROXY` (which includes
    /// `magpie-rust.env` when loaded by `run_cli`) or the persisted `magpie.json` setting.
    pub fn load_effective() -> Result<Self, String> {
        if let Some(raw) = env::var_os(ENV_VAR) {
            let s = raw
                .to_str()
                .ok_or_else(|| format!("{ENV_VAR} is not valid UTF-8"))?;
            return Self::parse(s);
        }
        if let Ok(reg) = crate::registry::load()
            && let Some(raw) = reg.upstream_proxy.as_deref()
        {
            return Self::parse(raw);
        }
        Ok(Self::Off)
    }

    /// Value suitable for persistence in `magpie.json` (`None` when disabled).
    pub fn persist_value(&self) -> Option<String> {
        match self {
            Self::Off => None,
            Self::Env => Some("env".to_owned()),
            Self::Url(url) => Some(url.as_str().to_owned()),
        }
    }

    /// Safe display representation with any proxy credentials stripped.
    pub fn redacted_display(&self) -> Option<String> {
        match self {
            Self::Off => None,
            Self::Env => Some("env".to_owned()),
            Self::Url(url) => Some(redact_proxy_url(url)),
        }
    }

    /// Resolves the proxy URL that applies to `target`, or `None` if `target` must be
    /// contacted directly (including all loopback addresses).
    pub fn proxy_for_url(&self, target: &Url) -> Option<Url> {
        if is_loopback_url(target) {
            return None;
        }
        match self {
            Self::Off => None,
            Self::Url(url) => Some(url.clone()),
            Self::Env => resolve_env_proxy_for_url(target),
        }
    }

    /// Applies this proxy policy to a `reqwest::ClientBuilder`.
    /// Always disables implicit system/env proxies first, then installs a custom
    /// resolver that enforces loopback bypass when enabled.
    pub fn apply_to_builder(&self, builder: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
        let builder = builder.no_proxy();
        match self {
            Self::Off => builder,
            Self::Env | Self::Url(_) => {
                let cfg = self.clone();
                builder.proxy(reqwest::Proxy::custom(move |url| cfg.proxy_for_url(url)))
            }
        }
    }
}

/// Returns true for `localhost`, `*.localhost`, `127.0.0.0/8`, `::1`, and IPv4-mapped loopback.
pub fn is_loopback_url(url: &Url) -> bool {
    let Some(raw_host) = url.host_str() else {
        return false;
    };
    let host = raw_host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.');
    if host.eq_ignore_ascii_case("localhost")
        || host
            .len()
            .checked_sub(".localhost".len())
            .is_some_and(|idx| host[idx..].eq_ignore_ascii_case(".localhost"))
    {
        return true;
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return is_loopback_ip(ip);
    }
    false
}

fn is_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
    }
}

/// Formats a proxy URL without userinfo (username/password), query, or fragment.
pub fn redact_proxy_url(url: &Url) -> String {
    let mut clean = url.clone();
    let _ = clean.set_username("");
    let _ = clean.set_password(None);
    clean.set_query(None);
    clean.set_fragment(None);
    let rendered = clean.to_string();
    if clean.path() == "/" {
        rendered.trim_end_matches('/').to_owned()
    } else {
        rendered
    }
}

/// Lists shell proxy environment variable names currently set to a non-empty value.
/// Never returns variable values so proxy credentials cannot leak.
/// On Windows (where env var names are case-insensitive), each proxy variable is reported
/// once under its canonical uppercase name instead of duplicating upper/lowercase forms.
pub fn detected_shell_proxy_vars() -> Vec<&'static str> {
    let mut found = Vec::new();
    for &(upper, lower) in SHELL_PROXY_VAR_PAIRS {
        let upper_set = env::var_os(upper).is_some_and(|v| !v.is_empty());
        if upper_set {
            found.push(upper);
        }
        #[cfg(not(windows))]
        if env::var_os(lower).is_some_and(|v| !v.is_empty()) {
            found.push(lower);
        }
        #[cfg(windows)]
        let _ = lower;
    }
    found
}

/// Returns true when a `reqwest::Error` indicates failure to connect to the configured proxy
/// itself (as opposed to an HTTP error response from a reachable proxy's CONNECT tunnel).
pub fn is_proxy_connect_error(err: &reqwest::Error) -> bool {
    if !err.is_connect() {
        return false;
    }
    let mut cur: Option<&(dyn std::error::Error + 'static)> = Some(err);
    while let Some(source) = cur {
        let lower = source.to_string().to_ascii_lowercase();
        if lower.contains("unsuccessful tunnel") || lower.contains("proxy authentication required")
        {
            return false;
        }
        cur = source.source();
    }
    true
}

fn non_empty_env(keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Ok(val) = env::var(key) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

fn parse_env_proxy_url(raw: &str) -> Option<Url> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = if trimmed.contains("://") {
        Url::parse(trimmed).ok()?
    } else {
        Url::parse(&format!("http://{trimmed}")).ok()?
    };
    if matches!(parsed.scheme(), "http" | "https") && parsed.host_str().is_some() {
        Some(parsed)
    } else {
        None
    }
}

fn resolve_env_proxy_for_url(target: &Url) -> Option<Url> {
    for key in ["NO_PROXY", "no_proxy"] {
        if let Ok(no_proxy) = env::var(key)
            && !no_proxy.trim().is_empty()
            && matches_no_proxy(&no_proxy, target)
        {
            return None;
        }
    }
    let raw = match target.scheme() {
        "https" => non_empty_env(&["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy"]),
        "http" => non_empty_env(&["HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy"]),
        _ => non_empty_env(&["ALL_PROXY", "all_proxy"]),
    }?;
    parse_env_proxy_url(&raw)
}

fn matches_no_proxy(no_proxy: &str, target: &Url) -> bool {
    let Some(raw_host) = target.host_str() else {
        return false;
    };
    let target_host = raw_host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let target_ip = target_host.parse::<IpAddr>().ok();
    let target_port = target.port_or_known_default();

    for entry in no_proxy.split(',') {
        let token = entry.trim();
        if token.is_empty() {
            continue;
        }
        if token == "*" {
            return true;
        }
        // CIDR matching (e.g. 10.0.0.0/8, fd00::/8)
        if let Some((net_raw, prefix_raw)) = token.split_once('/') {
            if let (Some(ip), Ok(net_ip), Ok(prefix)) = (
                target_ip,
                net_raw
                    .trim_start_matches('[')
                    .trim_end_matches(']')
                    .parse::<IpAddr>(),
                prefix_raw.parse::<u8>(),
            ) && ip_in_cidr(ip, net_ip, prefix)
            {
                return true;
            }
            continue;
        }
        let (rule_host_raw, rule_port) = split_host_port(token);
        if let Some(port) = rule_port
            && target_port != Some(port)
        {
            continue;
        }
        let rule_host = rule_host_raw
            .trim_start_matches('[')
            .trim_end_matches(']')
            .trim_end_matches('.')
            .to_ascii_lowercase();
        if rule_host.is_empty() {
            continue;
        }
        if let (Some(t_ip), Ok(r_ip)) = (target_ip, rule_host.parse::<IpAddr>()) {
            if t_ip == r_ip {
                return true;
            }
            continue;
        }
        let bare_rule = rule_host.trim_start_matches('.');
        if bare_rule.is_empty() {
            continue;
        }
        if target_host == bare_rule
            || target_host
                .strip_suffix(bare_rule)
                .is_some_and(|prefix| prefix.ends_with('.'))
        {
            return true;
        }
    }
    false
}

fn split_host_port(token: &str) -> (&str, Option<u16>) {
    if let Some(rest) = token.strip_prefix('[') {
        if let Some((host, after)) = rest.split_once(']') {
            let port = after.strip_prefix(':').and_then(|p| p.parse::<u16>().ok());
            return (host, port);
        }
        return (token, None);
    }
    // Only treat as host:port when there is a single colon (so bare IPv6 literals stay intact).
    if let Some((host, port_str)) = token.rsplit_once(':')
        && !host.contains(':')
        && let Ok(port) = port_str.parse::<u16>()
    {
        return (host, Some(port));
    }
    (token, None)
}

fn ip_in_cidr(ip: IpAddr, net: IpAddr, prefix: u8) -> bool {
    match (ip, net) {
        (IpAddr::V4(a), IpAddr::V4(b)) => ipv4_in_cidr(a, b, prefix),
        (IpAddr::V6(a), IpAddr::V6(b)) => ipv6_in_cidr(a, b, prefix),
        _ => false,
    }
}

fn ipv4_in_cidr(a: Ipv4Addr, b: Ipv4Addr, prefix: u8) -> bool {
    if prefix > 32 {
        return false;
    }
    if prefix == 0 {
        return true;
    }
    let mask = u32::MAX << (32 - prefix);
    (u32::from(a) & mask) == (u32::from(b) & mask)
}

fn ipv6_in_cidr(a: Ipv6Addr, b: Ipv6Addr, prefix: u8) -> bool {
    if prefix > 128 {
        return false;
    }
    if prefix == 0 {
        return true;
    }
    let mask = u128::MAX << (128 - prefix);
    (u128::from(a) & mask) == (u128::from(b) & mask)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_handles_off_env_http_https_and_rejects_socks() {
        assert_eq!(UpstreamProxy::parse("").unwrap(), UpstreamProxy::Off);
        assert_eq!(UpstreamProxy::parse("off").unwrap(), UpstreamProxy::Off);
        assert_eq!(UpstreamProxy::parse("none").unwrap(), UpstreamProxy::Off);
        assert_eq!(UpstreamProxy::parse("direct").unwrap(), UpstreamProxy::Off);
        assert_eq!(UpstreamProxy::parse("ENV").unwrap(), UpstreamProxy::Env);
        assert!(matches!(
            UpstreamProxy::parse("http://user:secret@127.0.0.1:8080").unwrap(),
            UpstreamProxy::Url(_)
        ));
        assert!(matches!(
            UpstreamProxy::parse("https://proxy.example.com:8443").unwrap(),
            UpstreamProxy::Url(_)
        ));
        let err = UpstreamProxy::parse("socks5://127.0.0.1:1080").unwrap_err();
        assert!(err.contains("unsupported upstream proxy scheme"), "{err}");
    }

    #[test]
    fn redact_proxy_url_strips_userinfo() {
        let u = Url::parse("http://alice:super-secret@proxy.corp:8080/").unwrap();
        let redacted = redact_proxy_url(&u);
        assert_eq!(redacted, "http://proxy.corp:8080");
        assert!(!redacted.contains("alice"));
        assert!(!redacted.contains("super-secret"));

        let token_only = Url::parse("https://tok123@127.0.0.1:19").unwrap();
        assert_eq!(redact_proxy_url(&token_only), "https://127.0.0.1:19");
    }

    #[test]
    fn loopback_urls_always_bypass_proxy() {
        let proxy = UpstreamProxy::parse("http://127.0.0.1:8888").unwrap();
        for local in [
            "http://127.0.0.1:8080/v1/messages",
            "http://127.0.0.2:8080/v1/messages",
            "http://localhost:8080/v1/messages",
            "https://LOCALHOST:8443/v1/messages",
            "http://sub.localhost:8080/v1/messages",
            "http://[::1]:8080/v1/messages",
        ] {
            let url = Url::parse(local).unwrap();
            assert!(is_loopback_url(&url), "expected loopback: {local}");
            assert!(
                proxy.proxy_for_url(&url).is_none(),
                "loopback must never use proxy: {local}"
            );
        }
        let remote = Url::parse("https://api.anthropic.com/v1/messages").unwrap();
        assert!(!is_loopback_url(&remote));
        assert!(proxy.proxy_for_url(&remote).is_some());
    }

    #[tokio::test]
    async fn localhost_bypasses_explicit_proxy_on_the_wire() {
        use axum::{Router, http::HeaderMap, routing::post};
        use tokio::net::TcpListener;

        // Keep the URL and Host as localhost, but don't depend on the OS
        // resolver or another listener owning the same port on ::1.
        let upstream = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = upstream.local_addr().unwrap();
        let proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let policy =
            UpstreamProxy::parse(&format!("http://{}", proxy.local_addr().unwrap())).unwrap();
        let client = policy
            .apply_to_builder(reqwest::Client::builder().resolve("localhost", addr))
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .unwrap();
        let app = Router::new().route(
            "/v1/messages",
            post(|headers: HeaderMap| async move { headers["host"].to_str().unwrap().to_owned() }),
        );
        let server = tokio::spawn(async move { axum::serve(upstream, app).await.unwrap() });
        let host = format!("localhost:{}", addr.port());
        let request = client
            .post(format!("http://{host}/v1/messages"))
            .json(&serde_json::json!({"model":"m"}));
        tokio::select! {
            biased;
            _ = proxy.accept() => panic!("localhost was sent to the proxy"),
            result = request.send() => {
                let response = result.unwrap();
                assert_eq!(response.status(), 200);
                assert_eq!(response.text().await.unwrap(), host);
            }
        }
        server.abort();
    }

    #[test]
    fn no_proxy_matching_handles_domains_ports_and_cidr() {
        let api = Url::parse("https://api.example.com/v1/messages").unwrap();
        assert!(matches_no_proxy("example.com", &api));
        assert!(matches_no_proxy(".example.com", &api));
        assert!(matches_no_proxy("api.example.com:443", &api));
        assert!(!matches_no_proxy("api.example.com:8443", &api));
        assert!(!matches_no_proxy("badexample.com", &api));
        assert!(matches_no_proxy("*", &api));

        let internal = Url::parse("http://10.12.34.56:8080/v1/chat/completions").unwrap();
        assert!(matches_no_proxy("10.0.0.0/8", &internal));
        assert!(!matches_no_proxy("192.168.0.0/16", &internal));
    }
}
