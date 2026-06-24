use anyhow::{anyhow, Result};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use zen_agent_domain::CredentialReference;
use zen_agent_ports::{CredentialLookupRequest, CredentialPoolPort};

use crate::McpHeaderBinding;

pub async fn resolve_mcp_request_headers(
    pool: &dyn CredentialPoolPort,
    bindings: &[McpHeaderBinding],
) -> Result<HeaderMap> {
    let mut headers = HeaderMap::new();
    for binding in bindings {
        let credential_ref =
            CredentialReference::new(binding.credential_ref.clone()).map_err(|_| {
                anyhow!(
                    "mcp.operator.credential.missing: {}",
                    binding.credential_ref
                )
            })?;
        let secret = pool
            .resolve_secret(CredentialLookupRequest { credential_ref })
            .await?;
        let value = match binding.value_format.as_str() {
            "bearer" => format!("Bearer {}", secret.expose()),
            "raw" => secret.expose().to_owned(),
            _ => {
                return Err(anyhow!(
                    "mcp.operator.credential.missing: {}",
                    binding.credential_ref
                ))
            }
        };
        let name = HeaderName::from_bytes(binding.name.as_bytes()).map_err(|_| {
            anyhow!(
                "mcp.operator.credential.missing: {}",
                binding.credential_ref
            )
        })?;
        let value = HeaderValue::from_str(&value).map_err(|_| {
            anyhow!(
                "mcp.operator.credential.missing: {}",
                binding.credential_ref
            )
        })?;
        headers.insert(name, value);
    }
    Ok(headers)
}
