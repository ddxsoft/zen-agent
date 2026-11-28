use anyhow::{anyhow, ensure, Result};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::Url;
use std::{
    collections::BTreeSet,
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
};

pub const MCP_SSRF_BLOCKED_REASON: &str = "mcp.ssrf.blocked_address";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpOutboundPolicy {
    pub block_private_networks: bool,
    pub allow_loopback: bool,
    pub allowed_private_hosts: BTreeSet<String>,
}

impl Default for McpOutboundPolicy {
    fn default() -> Self {
        Self {
            block_private_networks: true,
            allow_loopback: true,
            allowed_private_hosts: env_allowed_private_hosts(),
        }
    }
}

impl McpOutboundPolicy {
    /// Strict production cloud policy for `zen-team`: blocks loopback, RFC1918
    /// private ranges, cloud IMDS (`169.254.0.0/16`), CGNAT / Alibaba metadata
    /// (`100.64.0.0/10`), IPv6 ULA/link-local, and multicast unless explicitly
    /// allowlisted via `ZEN_AGENT_MCP_ALLOWED_PRIVATE_HOSTS`.
    pub fn team_enforced() -> Self {
        Self {
            block_private_networks: true,
            allow_loopback: false,
            allowed_private_hosts: env_allowed_private_hosts(),
        }
    }

    pub fn with_allowed_hosts<I, S>(mut self, hosts: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        for host in hosts {
            let normalized = normalize_host(&host.into());
            if !normalized.is_empty() {
                self.allowed_private_hosts.insert(normalized);
            }
        }
        self
    }

    pub fn is_host_allowlisted(&self, host: &str) -> bool {
        let normalized = normalize_host(host);
        self.allowed_private_hosts.contains(&normalized)
    }

    pub fn check_ip(&self, host: &str, ip: IpAddr) -> Result<()> {
        if !self.block_private_networks {
            return Ok(());
        }
        // Cloud metadata endpoints (AWS/GCP/Azure/Aliyun IMDS) are NEVER exempt via host allowlist.
        if is_cloud_imds_ip(ip) {
            return Err(anyhow!("{MCP_SSRF_BLOCKED_REASON}"));
        }
        if self.is_host_allowlisted(host) {
            return Ok(());
        }
        if is_blocked_ip(ip, self.allow_loopback) {
            return Err(anyhow!("{MCP_SSRF_BLOCKED_REASON}"));
        }
        Ok(())
    }

    pub fn validate_url_literal(&self, endpoint: &str) -> Result<()> {
        let url = Url::parse(endpoint).map_err(|_| anyhow!("{MCP_SSRF_BLOCKED_REASON}"))?;
        let host = url
            .host_str()
            .ok_or_else(|| anyhow!("{MCP_SSRF_BLOCKED_REASON}"))?;
        let normalized = normalize_host(host);
        if let Ok(ip) = normalized.parse::<IpAddr>() {
            self.check_ip(host, ip)?;
            return Ok(());
        }
        if self.is_host_allowlisted(host) {
            return Ok(());
        }
        if !self.allow_loopback && normalized == "localhost" {
            return Err(anyhow!("{MCP_SSRF_BLOCKED_REASON}"));
        }
        Ok(())
    }

    pub fn dns_resolver(&self) -> Arc<SsrfGuardedDnsResolver> {
        Arc::new(SsrfGuardedDnsResolver {
            policy: self.clone(),
        })
    }
}

#[derive(Debug, Clone)]
pub struct SsrfGuardedDnsResolver {
    policy: McpOutboundPolicy,
}

impl Resolve for SsrfGuardedDnsResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let policy = self.policy.clone();
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let normalized = normalize_host(&host);
            if policy.block_private_networks
                && !policy.allow_loopback
                && !policy.is_host_allowlisted(&host)
                && normalized == "localhost"
            {
                return Err(Box::new(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    MCP_SSRF_BLOCKED_REASON,
                ))
                    as Box<dyn std::error::Error + Send + Sync>);
            }
            if let Ok(ip) = normalized.parse::<IpAddr>() {
                policy.check_ip(&host, ip).map_err(|_| {
                    Box::new(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        MCP_SSRF_BLOCKED_REASON,
                    )) as Box<dyn std::error::Error + Send + Sync>
                })?;
                let addrs: Addrs = Box::new(std::iter::once(SocketAddr::new(ip, 0)));
                return Ok(addrs);
            }
            let resolved: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await
                .map_err(|error| Box::new(error) as Box<dyn std::error::Error + Send + Sync>)?
                .collect();
            if resolved.is_empty() {
                return Err(Box::new(io::Error::new(
                    io::ErrorKind::NotFound,
                    "mcp.ssrf.dns_empty",
                ))
                    as Box<dyn std::error::Error + Send + Sync>);
            }
            // Fail closed if ANY A/AAAA record resolves to a blocked private/IMDS IP.
            for addr in &resolved {
                policy.check_ip(&host, addr.ip()).map_err(|_| {
                    Box::new(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        MCP_SSRF_BLOCKED_REASON,
                    )) as Box<dyn std::error::Error + Send + Sync>
                })?;
            }
            let addrs: Addrs = Box::new(resolved.into_iter());
            Ok(addrs)
        })
    }
}

pub fn is_blocked_ip(ip: IpAddr, allow_loopback: bool) -> bool {
    match ip {
        IpAddr::V4(v4) => is_blocked_ipv4(v4, allow_loopback),
        IpAddr::V6(v6) => is_blocked_ipv6(v6, allow_loopback),
    }
}

fn is_blocked_ipv4(ip: Ipv4Addr, allow_loopback: bool) -> bool {
    if ip.is_loopback() {
        return !allow_loopback;
    }
    let octets = ip.octets();
    let is_cgnat_or_aliyun_imds = octets[0] == 100 && (octets[1] & 0b1100_0000) == 64;
    let is_zero_net = octets[0] == 0;
    let is_reserved_or_broadcast = octets[0] >= 240;
    ip.is_private()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_unspecified()
        || is_cgnat_or_aliyun_imds
        || is_zero_net
        || is_reserved_or_broadcast
}

fn is_cloud_imds_ipv4(ip: Ipv4Addr) -> bool {
    matches!(ip.octets(), [169, 254, 169, 254] | [100, 100, 100, 200])
}

fn is_local_nat64_ipv6(ip: Ipv6Addr) -> bool {
    let segs = ip.segments();
    // RFC 8215 local-use NAT64 prefix 64:ff9b:1::/48 (variable RFC 6052 IPv4 offset).
    segs[0] == 0x0064 && segs[1] == 0xff9b && segs[2] == 0x0001
}

pub fn is_cloud_imds_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_cloud_imds_ipv4(v4),
        IpAddr::V6(v6) => {
            if is_local_nat64_ipv6(v6) {
                return true;
            }
            if let Some(mapped) = v6.to_ipv4_mapped().or_else(|| extract_embedded_ipv4(v6)) {
                return is_cloud_imds_ipv4(mapped);
            }
            // AWS EC2 IPv6 IMDS: fd00:ec2::254
            v6.segments() == [0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254]
        }
    }
}

fn extract_embedded_ipv4(ip: Ipv6Addr) -> Option<Ipv4Addr> {
    let segs = ip.segments();
    // Well-known NAT64 prefix 64:ff9b::/96 (RFC 6052: IPv4 in low 32 bits)
    if segs[0..6] == [0x0064, 0xff9b, 0, 0, 0, 0] {
        return Some(Ipv4Addr::new(
            (segs[6] >> 8) as u8,
            segs[6] as u8,
            (segs[7] >> 8) as u8,
            segs[7] as u8,
        ));
    }
    // RFC 2765 SIIT IPv4-translated IPv6 ::ffff:0:0:0/96
    if segs[0..6] == [0, 0, 0, 0, 0xffff, 0] {
        return Some(Ipv4Addr::new(
            (segs[6] >> 8) as u8,
            segs[6] as u8,
            (segs[7] >> 8) as u8,
            segs[7] as u8,
        ));
    }
    // Deprecated IPv4-compatible IPv6 ::/96 (excluding :: and ::1)
    if segs[0..6] == [0, 0, 0, 0, 0, 0] && !(segs[6] == 0 && segs[7] <= 1) {
        return Some(Ipv4Addr::new(
            (segs[6] >> 8) as u8,
            segs[6] as u8,
            (segs[7] >> 8) as u8,
            segs[7] as u8,
        ));
    }
    // 6to4 prefix 2002::/16 (embeds IPv4 in segments[1..=2])
    if segs[0] == 0x2002 {
        return Some(Ipv4Addr::new(
            (segs[1] >> 8) as u8,
            segs[1] as u8,
            (segs[2] >> 8) as u8,
            segs[2] as u8,
        ));
    }
    // Teredo tunneling 2001:0000::/32 (RFC 4380 obfuscated client IPv4 in !segs[6..=7])
    if segs[0] == 0x2001 && segs[1] == 0x0000 {
        let hi = !segs[6];
        let lo = !segs[7];
        return Some(Ipv4Addr::new(
            (hi >> 8) as u8,
            hi as u8,
            (lo >> 8) as u8,
            lo as u8,
        ));
    }
    None
}

fn is_blocked_ipv6(ip: Ipv6Addr, allow_loopback: bool) -> bool {
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return is_blocked_ipv4(mapped, allow_loopback);
    }
    if ip.is_loopback() {
        return !allow_loopback;
    }
    if is_local_nat64_ipv6(ip) {
        return true;
    }
    let segs = ip.segments();
    // Block Teredo tunneling (2001::/32) unconditionally in SSRF policy as it encapsulates IPv4.
    let is_teredo = segs[0] == 0x2001 && segs[1] == 0x0000;
    if is_teredo {
        return true;
    }
    if let Some(embedded) = extract_embedded_ipv4(ip) {
        return is_blocked_ipv4(embedded, allow_loopback);
    }
    let is_ula = (segs[0] & 0xfe00) == 0xfc00;
    let is_link_local = (segs[0] & 0xffc0) == 0xfe80;
    ip.is_unspecified() || ip.is_multicast() || is_ula || is_link_local
}

pub fn error_contains_ssrf_block(error: &reqwest::Error) -> bool {
    let mut current: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(source) = current {
        if source.to_string().contains(MCP_SSRF_BLOCKED_REASON) {
            return true;
        }
        current = source.source();
    }
    false
}

fn env_allowed_private_hosts() -> BTreeSet<String> {
    std::env::var("ZEN_AGENT_MCP_ALLOWED_PRIVATE_HOSTS")
        .ok()
        .map(|raw| {
            raw.split(',')
                .map(normalize_host)
                .filter(|item| !item.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn normalize_host(host: &str) -> String {
    host.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase()
}

pub fn validate_http_endpoint_with_policy(
    endpoint: &str,
    policy: &McpOutboundPolicy,
) -> Result<()> {
    let url = Url::parse(endpoint).map_err(|_| anyhow!("mcp.operator.transport.connect_failed"))?;
    ensure!(
        matches!(url.scheme(), "https" | "http"),
        "mcp.operator.transport.connect_failed"
    );
    policy.validate_url_literal(endpoint)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn team_policy_blocks_imds_cgnat_private_loopback_and_ipv6_ula() {
        let policy = McpOutboundPolicy::team_enforced();
        let blocked = [
            "http://169.254.169.254/latest/meta-data/",
            "http://100.100.100.200/latest/meta-data/",
            "http://127.0.0.1:8089/mcp",
            "http://localhost:8089/mcp",
            "https://10.0.0.5/mcp",
            "https://172.16.1.2/mcp",
            "https://192.168.1.10/mcp",
            "https://[fc00::1]/mcp",
            "https://[fe80::1]/mcp",
            "https://[::ffff:169.254.169.254]/mcp",
            "https://[::1]/mcp",
        ];
        for url in blocked {
            assert_eq!(
                policy.validate_url_literal(url).unwrap_err().to_string(),
                MCP_SSRF_BLOCKED_REASON,
                "expected SSRF block for {url}"
            );
        }
        assert!(policy
            .validate_url_literal("https://93.184.216.34/mcp")
            .is_ok());
        assert!(policy
            .validate_url_literal("https://mcp.example.com/sse")
            .is_ok());
    }

    #[test]
    fn allowlist_permits_explicit_internal_host_without_weakening_imds_block() {
        let policy = McpOutboundPolicy::team_enforced().with_allowed_hosts(["10.20.30.40"]);
        assert!(policy
            .validate_url_literal("https://10.20.30.40/mcp")
            .is_ok());
        assert!(policy
            .validate_url_literal("http://169.254.169.254/latest/meta-data/")
            .is_err());
    }
}
