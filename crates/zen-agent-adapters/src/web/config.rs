use anyhow::{anyhow, bail, Result};
use zen_agent_core::WebRetrievalProfileConfig;
use zen_agent_domain::RetrievalError;

/// Normalize a workbench-configured web search endpoint (e.g. `https://api.tavily.com`
/// or a local loopback test mock `http://127.0.0.1:8080`). Rejects userinfo, query strings,
/// fragments, backslashes, port 0, non-http(s) schemes, and non-loopback plain HTTP.
pub fn normalize_workbench_web_search_endpoint(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed != raw
        || trimmed.len() > 2048
        || trimmed
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace())
        || trimmed.contains(['\\', '?', '#'])
    {
        bail!("web.endpoint_rejected");
    }
    let authority_and_path = trimmed
        .strip_prefix("http://")
        .or_else(|| trimmed.strip_prefix("https://"))
        .ok_or_else(|| anyhow!("web.endpoint_rejected"))?;
    let authority = authority_and_path.split('/').next().unwrap_or_default();
    if authority.is_empty() || authority.contains(['@', '%']) {
        bail!("web.endpoint_rejected");
    }
    let url = url::Url::parse(trimmed).map_err(|_| anyhow!("web.endpoint_rejected"))?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.port_or_known_default() == Some(0)
    {
        bail!("web.endpoint_rejected");
    }
    match url.host().ok_or_else(|| anyhow!("web.endpoint_rejected"))? {
        url::Host::Ipv4(ip) => {
            let ip = std::net::IpAddr::V4(ip);
            if ip.is_unspecified() || ip.is_multicast() {
                bail!("web.endpoint_rejected");
            }
            if url.scheme() == "http" && !ip.is_loopback() {
                bail!("web.endpoint_rejected");
            }
        }
        url::Host::Ipv6(ip) => {
            let ip = std::net::IpAddr::V6(ip);
            if ip.is_unspecified() || ip.is_multicast() {
                bail!("web.endpoint_rejected");
            }
            if url.scheme() == "http" && !ip.is_loopback() {
                bail!("web.endpoint_rejected");
            }
        }
        url::Host::Domain(host) => {
            if url.scheme() == "http" && host != "localhost" {
                bail!("web.endpoint_rejected");
            }
        }
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

#[derive(Debug, Clone)]
pub struct ValidatedWebConfig {
    profile: WebRetrievalProfileConfig,
}
impl TryFrom<&WebRetrievalProfileConfig> for ValidatedWebConfig {
    type Error = RetrievalError;
    fn try_from(profile: &WebRetrievalProfileConfig) -> Result<Self, Self::Error> {
        profile
            .validate()
            .map_err(|_| RetrievalError::new("retrieval.invalid_argument"))?;
        Ok(Self {
            profile: profile.clone(),
        })
    }
}
impl ValidatedWebConfig {
    pub fn profile(&self) -> &WebRetrievalProfileConfig {
        &self.profile
    }
}
pub fn normalize_web_url(raw: &str) -> Result<String, RetrievalError> {
    let invalid = zen_agent_domain::invalid_argument;
    if raw.is_empty()
        || raw.len() > 2048
        || raw.chars().any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return Err(invalid());
    }
    let mut url = url::Url::parse(raw).map_err(|_| invalid())?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || url.port_or_known_default() != Some(if url.scheme() == "https" { 443 } else { 80 })
    {
        return Err(invalid());
    }
    // Empty userinfo can disappear during URL normalization; reject it as supplied.
    if raw.split_once(':').is_some_and(|(_, rest)| {
        rest.trim_start_matches(['/', '\\'])
            .split(['/', '?', '#', '\\'])
            .next()
            .is_some_and(|authority| authority.contains('@'))
    }) {
        return Err(invalid());
    }
    match url.host().ok_or_else(invalid)? {
        url::Host::Ipv4(ip) if public_v4(ip) => (),
        url::Host::Ipv6(ip) if public_v6(ip) => (),
        url::Host::Domain(host) => {
            let host = zen_agent_domain::normalize_retrieval_domain(host)?;
            if host.ends_with(".home.arpa") || host.ends_with(".test") || host.ends_with(".invalid")
            {
                return Err(invalid());
            }
            url.set_host(Some(&host)).map_err(|_| invalid())?;
        }
        _ => return Err(invalid()),
    }
    let normalized = url.to_string();
    if normalized.len() > 2048 {
        return Err(invalid());
    }
    Ok(normalized)
}
// Conservative public-unicast policy, reviewed against IANA special registries
// (2026-10-10). Special protocol anycast is excluded even when globally reachable.
// This validates supplied IP literals; it does not pin Tavily's DNS or redirects.
pub(crate) fn public_v4(ip: std::net::Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !matches!(a, 0 | 10 | 127 | 224..=255)
        && !(a == 100 && (64..=127).contains(&b))
        && !(a == 169 && b == 254)
        && !(a == 172 && (16..=31).contains(&b))
        && !(a == 192
            && ((b == 0 && (c == 0 || c == 2))
                || (b == 31 && c == 196)
                || (b == 52 && c == 193)
                || (b == 88 && c == 99)
                || b == 168
                || (b == 175 && c == 48)))
        && !(a == 198 && ((b == 18 || b == 19) || (b == 51 && c == 100)))
        && !(a == 203 && b == 0 && c == 113)
}
pub(crate) fn public_v6(ip: std::net::Ipv6Addr) -> bool {
    let segments = ip.segments();
    // Only ordinary 2000::/3 global unicast; mapped/translation, multicast,
    // unassigned, local and protocol-special prefixes are deliberately excluded.
    (segments[0] & 0xe000) == 0x2000
        && !(segments[0] == 0x2001 && (segments[1] < 0x0200 || segments[1] == 0x0db8))
        && segments[0] != 0x2002
        && !(segments[0] == 0x3fff && (segments[1] & 0xf000) == 0)
        && !(segments[0] == 0x2620 && segments[1] == 0x004f && segments[2] == 0x8000)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn web_url_rejects_empty_userinfo_before_parser_erases_it() {
        for raw in [
            "https://@example.com/",
            "https:////@example.com/",
            "https:@example.com/",
        ] {
            let parsed = url::Url::parse(raw).unwrap();
            assert_eq!(parsed.username(), "");
            assert!(
                normalize_web_url(raw).is_err(),
                "empty userinfo was erased into {parsed}"
            );
        }
    }
    #[test]
    fn web_url_rejects_local_reserved_and_ambiguous_inputs() {
        for url in [
            "http://127.1/",
            "http://2130706433/",
            "http://0x7f000001/",
            "http://[::ffff:127.0.0.1]/",
            "http://169.254.169.254/",
            "https://user:pass@example.com/",
            "file:///etc/passwd",
            "https://example.com:8443/",
            "https://localhost/",
            "https://a.localhost/",
            "https://a.local/",
            "https://a.internal/",
            "https://LOCALHOST./",
            "https://example.com/#fragment",
            "https://example.com/#",
            "https://10.0.0.1/",
            "https://100.64.0.1/",
            "https://172.16.0.1/",
            "https://192.168.1.1/",
            "https://192.0.0.9/",
            "https://192.0.2.1/",
            "https://192.88.99.1/",
            "https://198.18.0.1/",
            "https://198.51.100.1/",
            "https://203.0.113.1/",
            "https://224.0.0.1/",
            "https://240.0.0.1/",
            "https://[::]/",
            "https://[::1]/",
            "https://[fc00::1]/",
            "https://[fe80::1]/",
            "https://[ff02::1]/",
            "https://[2001:db8::1]/",
            "https://[2001:2::1]/",
            "https://[2002:7f00:1::1]/",
            "https://[3fff::1]/",
            "https://[64:ff9b::7f00:1]/",
            "https://[4000::1]/",
            "https://intranet/",
            "https://exa_mple.com/",
        ] {
            assert!(normalize_web_url(url).is_err(), "accepted {url}");
        }
    }
    #[test]
    fn web_url_normalizes_public_targets() {
        assert_eq!(
            normalize_web_url("HTTPS://DOCS.RS:443/serde/").unwrap(),
            "https://docs.rs/serde/"
        );
        assert_eq!(
            normalize_web_url("https://docs.rs./").unwrap(),
            "https://docs.rs/"
        );
        for url in [
            "http://8.8.8.8/",
            "https://[2606:4700:4700::1111]/",
            "https://example.com/path?q=中文",
        ] {
            assert!(normalize_web_url(url).is_ok());
        }
    }

    #[test]
    fn normalize_workbench_web_search_endpoint_validates_schemes_and_hosts() {
        assert_eq!(
            normalize_workbench_web_search_endpoint("https://api.tavily.com/").unwrap(),
            "https://api.tavily.com"
        );
        assert_eq!(
            normalize_workbench_web_search_endpoint("http://127.0.0.1:8080/").unwrap(),
            "http://127.0.0.1:8080"
        );
        assert_eq!(
            normalize_workbench_web_search_endpoint("http://localhost:9000/v1/").unwrap(),
            "http://localhost:9000/v1"
        );
        assert_eq!(
            normalize_workbench_web_search_endpoint("http://[::1]:7070").unwrap(),
            "http://[::1]:7070"
        );
        for bad in [
            "",
            "http://example.com",
            "https://user:pass@api.tavily.com",
            "https://api.tavily.com?api_key=123",
            "https://api.tavily.com#frag",
            "ftp://api.tavily.com",
            "http://0.0.0.0:8080",
        ] {
            assert!(
                normalize_workbench_web_search_endpoint(bad).is_err(),
                "expected rejection for {bad}"
            );
        }
    }
}
