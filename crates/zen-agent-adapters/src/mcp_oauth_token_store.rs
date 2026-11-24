use anyhow::{anyhow, Result};
use async_trait::async_trait;
#[cfg(feature = "core-runtime")]
use serde::Serialize;
#[cfg(feature = "core-runtime")]
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex};
#[cfg(feature = "core-runtime")]
use zen_agent_domain::{McpOAuthTokenBinding, McpOAuthTokenMaterial};
#[cfg(feature = "core-runtime")]
use zen_agent_ports::{McpOAuthAccessToken, McpOAuthRefreshToken, McpOAuthTokenStorePort};

#[cfg(feature = "desktop-keyring")]
const SERVICE: &str = "zen-agent.mcp-oauth.v1";

#[async_trait]
pub trait ProtectedSecretBackend: Clone + Send + Sync + 'static {
    async fn set_secret(&self, account: &str, secret: &str) -> Result<()>;
    async fn get_secret(&self, account: &str) -> Result<Option<String>>;
    async fn delete_secret(&self, account: &str) -> Result<()>;
}

#[derive(Clone, Default)]
pub struct InMemoryProtectedSecretBackend {
    secrets: Arc<Mutex<BTreeMap<String, String>>>,
}

impl fmt::Debug for InMemoryProtectedSecretBackend {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("InMemoryProtectedSecretBackend")
            .field(
                "secret_count",
                &self
                    .secrets
                    .lock()
                    .map(|secrets| secrets.len())
                    .unwrap_or(0),
            )
            .finish()
    }
}

#[async_trait]
impl ProtectedSecretBackend for InMemoryProtectedSecretBackend {
    async fn set_secret(&self, account: &str, secret: &str) -> Result<()> {
        self.secrets
            .lock()
            .expect("protected secret backend lock poisoned")
            .insert(account.to_owned(), secret.to_owned());
        Ok(())
    }

    async fn get_secret(&self, account: &str) -> Result<Option<String>> {
        Ok(self
            .secrets
            .lock()
            .expect("protected secret backend lock poisoned")
            .get(account)
            .cloned())
    }

    async fn delete_secret(&self, account: &str) -> Result<()> {
        self.secrets
            .lock()
            .expect("protected secret backend lock poisoned")
            .remove(account);
        Ok(())
    }
}

#[cfg(feature = "desktop-keyring")]
#[derive(Clone, Debug, Default)]
pub struct KeyringProtectedSecretBackend;

#[cfg(feature = "desktop-keyring")]
#[async_trait]
impl ProtectedSecretBackend for KeyringProtectedSecretBackend {
    async fn set_secret(&self, account: &str, secret: &str) -> Result<()> {
        let entry = keyring_entry(account)?;
        entry.set_password(secret).map_err(setup_needed_error)?;
        Ok(())
    }

    async fn get_secret(&self, account: &str) -> Result<Option<String>> {
        let entry = keyring_entry(account)?;
        match entry.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(error) if is_missing_secret(&error) => Ok(None),
            Err(error) => Err(setup_needed_error(error)),
        }
    }

    async fn delete_secret(&self, account: &str) -> Result<()> {
        let entry = keyring_entry(account)?;
        match entry.delete_credential() {
            Ok(()) => Ok(()),
            Err(error) if is_missing_secret(&error) => Ok(()),
            Err(error) => Err(setup_needed_error(error)),
        }
    }
}

#[cfg(all(feature = "core-runtime", feature = "desktop-keyring"))]
#[derive(Clone, Debug)]
pub struct McpOAuthProtectedTokenStore<B = KeyringProtectedSecretBackend>
where
    B: ProtectedSecretBackend,
{
    backend: B,
}

#[cfg(all(feature = "core-runtime", not(feature = "desktop-keyring")))]
#[derive(Clone, Debug)]
pub struct McpOAuthProtectedTokenStore<B>
where
    B: ProtectedSecretBackend,
{
    backend: B,
}

#[cfg(all(feature = "core-runtime", feature = "desktop-keyring"))]
impl McpOAuthProtectedTokenStore<KeyringProtectedSecretBackend> {
    pub fn production() -> Self {
        Self {
            backend: KeyringProtectedSecretBackend,
        }
    }
}

#[cfg(feature = "core-runtime")]
impl<B> McpOAuthProtectedTokenStore<B>
where
    B: ProtectedSecretBackend,
{
    pub fn new(backend: B) -> Self {
        Self { backend }
    }
}

#[cfg(feature = "core-runtime")]
#[async_trait]
impl<B> McpOAuthTokenStorePort for McpOAuthProtectedTokenStore<B>
where
    B: ProtectedSecretBackend,
{
    async fn store_tokens(
        &self,
        binding: &McpOAuthTokenBinding,
        material: McpOAuthTokenMaterial,
    ) -> Result<()> {
        let access_account = account_name(binding, "access")?;
        let refresh_account = account_name(binding, "refresh")?;
        self.backend
            .set_secret(&access_account, material.access_token())
            .await
            .map_err(redacted_setup_needed_error)?;
        if let Some(refresh_token) = material.refresh_token() {
            self.backend
                .set_secret(&refresh_account, refresh_token)
                .await
                .map_err(redacted_setup_needed_error)?;
        }
        Ok(())
    }

    async fn resolve_access_token(
        &self,
        binding: &McpOAuthTokenBinding,
    ) -> Result<Option<McpOAuthAccessToken>> {
        Ok(self
            .backend
            .get_secret(&account_name(binding, "access")?)
            .await
            .map_err(redacted_setup_needed_error)?
            .map(McpOAuthAccessToken::new))
    }

    async fn take_refresh_token_for_authorization(
        &self,
        binding: &McpOAuthTokenBinding,
    ) -> Result<Option<McpOAuthRefreshToken>> {
        Ok(self
            .backend
            .get_secret(&account_name(binding, "refresh")?)
            .await
            .map_err(redacted_setup_needed_error)?
            .map(McpOAuthRefreshToken::new))
    }

    async fn delete_tokens(&self, binding: &McpOAuthTokenBinding) -> Result<()> {
        self.backend
            .delete_secret(&account_name(binding, "access")?)
            .await
            .map_err(redacted_setup_needed_error)?;
        self.backend
            .delete_secret(&account_name(binding, "refresh")?)
            .await
            .map_err(redacted_setup_needed_error)?;
        Ok(())
    }
}

#[cfg(feature = "core-runtime")]
fn account_name(binding: &McpOAuthTokenBinding, slot: &str) -> Result<String> {
    let digest = binding_digest(binding)?;
    Ok(format!(
        "{}:{}:{}:{}",
        binding.workspace_id.0,
        binding.server_id.as_str(),
        digest,
        slot
    ))
}

#[cfg(feature = "core-runtime")]
fn binding_digest(binding: &McpOAuthTokenBinding) -> Result<String> {
    #[derive(Serialize)]
    struct StableBinding<'a> {
        workspace_id: &'a str,
        server_id: &'a str,
        issuer: &'a str,
        client_id: &'a str,
        scopes: &'a [String],
        audience: &'a Option<String>,
        config_digest: &'a str,
        metadata_digest: &'a str,
    }

    let payload = serde_json::to_vec(&StableBinding {
        workspace_id: &binding.workspace_id.0,
        server_id: binding.server_id.as_str(),
        issuer: &binding.issuer,
        client_id: &binding.client_id,
        scopes: &binding.scopes,
        audience: &binding.audience,
        config_digest: &binding.config_digest,
        metadata_digest: &binding.metadata_digest,
    })?;
    Ok(format!("{:x}", Sha256::digest(payload)))
}

#[cfg(feature = "desktop-keyring")]
fn keyring_entry(account: &str) -> Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, account).map_err(setup_needed_error)
}

#[cfg(feature = "desktop-keyring")]
fn is_missing_secret(error: &keyring::Error) -> bool {
    matches!(error, keyring::Error::NoEntry)
}

#[cfg(feature = "desktop-keyring")]
fn setup_needed_error(error: keyring::Error) -> anyhow::Error {
    anyhow!("credential.setup_needed: protected credential backend unavailable ({error})")
}

#[cfg(feature = "core-runtime")]
fn redacted_setup_needed_error(_error: anyhow::Error) -> anyhow::Error {
    anyhow!("credential.setup_needed: protected credential backend unavailable")
}

#[cfg(all(test, feature = "desktop-keyring"))]
mod tests {
    use super::*;

    #[test]
    fn keyring_missing_and_setup_needed_mapping_matches_contract() {
        assert_eq!(SERVICE, "zen-agent.mcp-oauth.v1");
        assert!(is_missing_secret(&keyring::Error::NoEntry));
        let unavailable = keyring::Error::NoStorageAccess(Box::new(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "keyring locked",
        )));
        assert!(!is_missing_secret(&unavailable));
        assert!(setup_needed_error(unavailable)
            .to_string()
            .contains("credential.setup_needed"));
    }
}
