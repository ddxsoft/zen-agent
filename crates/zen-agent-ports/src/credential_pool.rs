use anyhow::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use zen_agent_domain::{
    CredentialKind, CredentialReference, CredentialScope, CredentialSource, CredentialState,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialLookupRequest {
    pub credential_ref: CredentialReference,
}

/// Opaque credential material for transport adapters.
///
/// This type deliberately does not implement `Debug`, `Serialize`, or `Deserialize` so
/// resolved secrets cannot accidentally be included in diagnostics or snapshots.
pub struct ResolvedCredentialSecret(String);

impl ResolvedCredentialSecret {
    pub fn new(value: String) -> Self {
        Self(value)
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialReadinessQuery {
    pub scope: Option<CredentialScope>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialMetadataSnapshot {
    pub credential_ref: CredentialReference,
    pub kind: CredentialKind,
    pub scope: CredentialScope,
    pub source: CredentialSource,
    pub state: CredentialState,
    pub redaction_marker: String,
    pub missing_env_key: Option<String>,
    pub last_checked_at: Option<String>,
    pub rotation_hint: Option<String>,
    pub reason_code: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialReadinessSnapshot {
    pub total_count: usize,
    pub configured_count: usize,
    pub missing_count: usize,
    pub invalid_count: usize,
    pub disabled_count: usize,
    pub setup_needed_count: usize,
    pub references: Vec<CredentialMetadataSnapshot>,
}

impl CredentialReadinessSnapshot {
    pub fn from_metadata(references: Vec<CredentialMetadataSnapshot>) -> Self {
        Self {
            total_count: references.len(),
            configured_count: references
                .iter()
                .filter(|item| item.state == CredentialState::Configured)
                .count(),
            missing_count: references
                .iter()
                .filter(|item| item.state == CredentialState::Missing)
                .count(),
            invalid_count: references
                .iter()
                .filter(|item| item.state == CredentialState::Invalid)
                .count(),
            disabled_count: references
                .iter()
                .filter(|item| item.state == CredentialState::Disabled)
                .count(),
            setup_needed_count: references
                .iter()
                .filter(|item| item.state == CredentialState::SetupNeeded)
                .count(),
            references,
        }
    }
}

#[async_trait]
pub trait CredentialPoolPort: Send + Sync {
    async fn resolve_secret(
        &self,
        request: CredentialLookupRequest,
    ) -> Result<ResolvedCredentialSecret>;

    async fn get_metadata(
        &self,
        request: CredentialLookupRequest,
    ) -> Result<Option<CredentialMetadataSnapshot>>;

    async fn list_metadata(
        &self,
        query: CredentialReadinessQuery,
    ) -> Result<Vec<CredentialMetadataSnapshot>>;

    async fn readiness_snapshot(
        &self,
        query: CredentialReadinessQuery,
    ) -> Result<CredentialReadinessSnapshot>;
}
