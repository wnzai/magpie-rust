//! Browser checks for the keyless, loopback-only proxy.
use axum::http::{HeaderMap, Uri, header};

fn local(authority: &str) -> bool {
    let host = match authority.rsplit_once(':') {
        Some((host, port)) if !authority.ends_with(']') => {
            if !port.bytes().all(|b| b.is_ascii_digit()) || port.parse::<u16>().is_err() {
                return false;
            }
            host
        }
        _ => authority,
    };
    host.eq_ignore_ascii_case("localhost") || matches!(host, "127.0.0.1" | "[::1]")
}

pub fn parse_origin(value: &str) -> Result<String, &'static str> {
    if let Some((_, authority)) = value.split_once("://")
        && !authority.contains(['@', '*', ',', '/', '?', '#'])
        && authority.parse::<axum::http::uri::Authority>().is_ok()
        && reqwest::Url::parse(value).is_ok()
    {
        return Ok(value.to_owned());
    }
    Err("expected an exact origin such as https://app.example, without path or wildcard")
}

fn trusted(origin: &str, extra: &[String]) -> bool {
    matches!(
        origin,
        "tauri://localhost" | "http://tauri.localhost" | "https://tauri.localhost"
    ) || origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"))
        .is_some_and(local)
        || extra.iter().any(|entry| entry == origin)
}

pub fn check(headers: &HeaderMap, uri: &Uri, extra: &[String]) -> Result<(), &'static str> {
    // HTTP/2 can supply :authority instead of Host. Check both when present.
    let mut hosts = headers.get_all(header::HOST).iter();
    let host = hosts.next();
    if hosts.next().is_some()
        || host.is_some_and(|v| !v.to_str().is_ok_and(local))
        || uri.authority().is_some_and(|v| !local(v.as_str()))
        || (host.is_none() && uri.authority().is_none())
    {
        return Err("Untrusted proxy Host. Connect using localhost, 127.0.0.1 or [::1].");
    }
    let mut sites = headers.get_all("sec-fetch-site").iter();
    if let Some(value) = sites.next()
        && (sites.next().is_some()
            || value.to_str().map_or(true, |s| {
                s.split(',')
                    .any(|site| site.trim().eq_ignore_ascii_case("cross-site"))
            }))
    {
        return Err("Cross-site proxy request blocked. Use a local client.");
    }
    let mut origins = headers.get_all(header::ORIGIN).iter();
    if let Some(value) = origins.next()
        && (origins.next().is_some() || !value.to_str().is_ok_and(|s| trusted(s, extra)))
    {
        return Err(
            "Untrusted proxy Origin. Use a local client or add its exact trusted origin to MAGPIE_RUST_PROXY_ORIGINS.",
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_an_unambiguous_local_authority() {
        let mut headers = HeaderMap::new();
        let path = Uri::from_static("/");
        let local_uri = Uri::from_static("http://localhost/");
        assert!(check(&headers, &path, &[]).is_err());
        assert!(check(&headers, &local_uri, &[]).is_ok());
        for bad in [
            "[::1]x",
            "localhost:",
            "127.0.0.2",
            "localhost:65536",
            "evil@localhost",
            "localhost:+1",
        ] {
            headers.insert(header::HOST, bad.parse().unwrap());
            assert!(check(&headers, &local_uri, &[]).is_err());
        }
        headers.insert(header::HOST, "localhost".parse().unwrap());
        assert!(check(&headers, &Uri::from_static("http://example.org/"), &[]).is_err());
        headers.append(header::HOST, "localhost".parse().unwrap());
        assert!(check(&headers, &path, &[]).is_err());
        for bad in [
            "null",
            "*",
            "https://*.example",
            "https://a/b",
            "https://u@a",
        ] {
            assert!(parse_origin(bad).is_err());
        }
    }
}
