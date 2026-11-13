use anyhow::{ensure, Result};
use zen_agent_domain::RepositoryOrigin;

#[derive(Clone)]
pub struct RepositoryRemotePolicy {
    origins: Vec<RepositoryOrigin>,
}
impl RepositoryRemotePolicy {
    pub fn new(origins: Vec<RepositoryOrigin>) -> Result<Self> {
        for entry in &origins {
            let u = parse(&entry.origin)?;
            ensure!(
                u.path() == "/"
                    && u.origin().ascii_serialization() == entry.origin.trim_end_matches('/'),
                "repository.invalid_origin_policy"
            );
        }
        Ok(Self { origins })
    }
    pub fn validate(&self, raw: &str) -> Result<url::Url> {
        let url = parse(raw)?;
        let origin = url.origin().ascii_serialization();
        let rule = self
            .origins
            .iter()
            .find(|r| r.origin.trim_end_matches('/') == origin)
            .ok_or_else(|| anyhow::anyhow!("repository.remote_not_allowed"))?;
        if let Some(host) = url.host() {
            let ip = match host {
                url::Host::Ipv4(ip) => Some(ip.into()),
                url::Host::Ipv6(ip) => Some(ip.into()),
                _ => None,
            };
            if let Some(ip) = ip {
                ensure!(
                    rule.allow_private || public_address(ip),
                    "repository.private_remote_denied"
                );
            }
        }
        Ok(url)
    }
    pub async fn resolve(&self, raw: &str) -> Result<(url::Url, std::net::SocketAddr)> {
        let url = self.validate(raw)?;
        let rule = self
            .origins
            .iter()
            .find(|r| r.origin.trim_end_matches('/') == url.origin().ascii_serialization())
            .unwrap();
        let host = url
            .host_str()
            .ok_or_else(|| anyhow::anyhow!("repository.invalid_remote"))?
            .trim_matches(['[', ']']);
        let addresses: Vec<_> = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            tokio::net::lookup_host((host, url.port_or_known_default().unwrap())),
        )
        .await
        .map_err(|_| anyhow::anyhow!("repository.dns_failed"))?
        .map_err(|_| anyhow::anyhow!("repository.dns_failed"))?
        .collect();
        ensure!(
            !addresses.is_empty()
                && addresses
                    .iter()
                    .all(|a| rule.allow_private || public_address(a.ip())),
            "repository.private_remote_denied"
        );
        Ok((url, addresses[0]))
    }
}
fn parse(raw: &str) -> Result<url::Url> {
    ensure!(
        !raw.is_empty()
            && raw.len() <= 2048
            && raw.starts_with("https://")
            && !raw.contains(['\\', '@'])
            && !raw.chars().any(|c| c.is_control() || c.is_whitespace()),
        "repository.invalid_remote"
    );
    let u = url::Url::parse(raw).map_err(|_| anyhow::anyhow!("repository.invalid_remote"))?;
    ensure!(
        u.scheme() == "https"
            && u.host().is_some()
            && u.username().is_empty()
            && u.password().is_none()
            && u.query().is_none()
            && u.fragment().is_none(),
        "repository.invalid_remote"
    );
    Ok(u)
}
fn public_address(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(ip) => crate::web::config::public_v4(ip),
        std::net::IpAddr::V6(ip) => crate::web::config::public_v6(ip),
    }
}

mod docker_worker;
pub use docker_worker::DockerRepositoryTransfers;
