use crate::ProtectedSecretBackend;
use anyhow::{ensure, Result};
use async_trait::async_trait;
use zen_agent_ports::RepositorySecretsPort;

pub struct RepositorySecrets<B> {
    backend: B,
}
impl<B: ProtectedSecretBackend> RepositorySecrets<B> {
    pub fn new(backend: B) -> Self {
        Self { backend }
    }
}
fn namespace(reference: &str) -> Result<()> {
    ensure!(
        reference
            .strip_prefix("zen-agent.repository.v1:")
            .is_some_and(|s| uuid::Uuid::parse_str(s).is_ok()),
        "repository.invalid_secret_reference"
    );
    Ok(())
}
#[async_trait]
impl<B: ProtectedSecretBackend> RepositorySecretsPort for RepositorySecrets<B> {
    async fn put(&self, reference: &str, value: &str) -> Result<()> {
        namespace(reference)?;
        self.backend
            .set_secret(reference, value)
            .await
            .map_err(|_| anyhow::anyhow!("repository.protected_secret_unavailable"))
    }
    async fn get(&self, reference: &str) -> Result<String> {
        namespace(reference)?;
        self.backend
            .get_secret(reference)
            .await
            .map_err(|_| anyhow::anyhow!("repository.protected_secret_unavailable"))?
            .ok_or_else(|| anyhow::anyhow!("repository.credential_unavailable"))
    }
    async fn delete(&self, reference: &str) -> Result<()> {
        namespace(reference)?;
        self.backend
            .delete_secret(reference)
            .await
            .map_err(|_| anyhow::anyhow!("repository.protected_secret_unavailable"))
    }
}
