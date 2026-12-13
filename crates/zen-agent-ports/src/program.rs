use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ProgramRegistration, ProgramRegistrySnapshot};
use zeroize::Zeroizing;

/// Read-only access to the validated managed fixed-program registry.
#[async_trait]
pub trait ProgramRegistryPort: Send + Sync {
    async fn snapshot(&self) -> Result<ProgramRegistrySnapshot>;
    async fn get_program(&self, program_id: &str) -> Result<Option<ProgramRegistration>>;
}

/// Memory-only credential lookup boundary keyed by logical `secret_ref`.
#[async_trait]
pub trait SecretResolutionPort: Send + Sync {
    async fn resolve_secret(&self, secret_ref: &str) -> Result<Zeroizing<String>>;
}
