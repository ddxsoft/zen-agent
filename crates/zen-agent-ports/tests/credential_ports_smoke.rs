use anyhow::Result;
use async_trait::async_trait;
use std::sync::{Arc, Mutex};
use zen_agent_domain::{
    CredentialKind, CredentialReference, CredentialScope, CredentialSource, CredentialState,
};
use zen_agent_ports::{
    CredentialLookupRequest, CredentialMetadataSnapshot, CredentialPoolPort,
    CredentialReadinessQuery, CredentialReadinessSnapshot, ResolvedCredentialSecret,
};

#[derive(Clone, Default)]
struct InMemoryCredentialPool {
    metadata: Arc<Mutex<Vec<CredentialMetadataSnapshot>>>,
}

#[async_trait]
impl CredentialPoolPort for InMemoryCredentialPool {
    async fn resolve_secret(
        &self,
        request: CredentialLookupRequest,
    ) -> Result<ResolvedCredentialSecret> {
        anyhow::bail!(
            "mcp.operator.credential.missing: {}",
            request.credential_ref.as_str()
        )
    }

    async fn get_metadata(
        &self,
        request: CredentialLookupRequest,
    ) -> Result<Option<CredentialMetadataSnapshot>> {
        Ok(self
            .metadata
            .lock()
            .expect("credential metadata lock poisoned")
            .iter()
            .find(|item| item.credential_ref == request.credential_ref)
            .cloned())
    }

    async fn list_metadata(
        &self,
        query: CredentialReadinessQuery,
    ) -> Result<Vec<CredentialMetadataSnapshot>> {
        Ok(self
            .metadata
            .lock()
            .expect("credential metadata lock poisoned")
            .iter()
            .filter(|item| query.scope.is_none_or(|scope| item.scope == scope))
            .cloned()
            .collect())
    }

    async fn readiness_snapshot(
        &self,
        query: CredentialReadinessQuery,
    ) -> Result<CredentialReadinessSnapshot> {
        let metadata = self.list_metadata(query).await?;
        Ok(CredentialReadinessSnapshot::from_metadata(metadata))
    }
}

#[tokio::test]
async fn credential_pool_port_returns_redacted_metadata_only() -> Result<()> {
    let pool = InMemoryCredentialPool::default();
    let metadata = CredentialMetadataSnapshot {
        credential_ref: CredentialReference::new("provider.stub.default")?,
        kind: CredentialKind::ApiKey,
        scope: CredentialScope::Provider,
        source: CredentialSource::Env,
        state: CredentialState::Missing,
        redaction_marker: "redacted".to_owned(),
        missing_env_key: Some("OPENAI_API_KEY".to_owned()),
        last_checked_at: None,
        rotation_hint: None,
        reason_code: Some("credential.missing_env_key".to_owned()),
    };
    pool.metadata
        .lock()
        .expect("credential metadata lock poisoned")
        .push(metadata);

    let loaded = pool
        .get_metadata(CredentialLookupRequest {
            credential_ref: CredentialReference::new("provider.stub.default")?,
        })
        .await?
        .expect("credential metadata");
    assert_eq!(loaded.redaction_marker, "redacted");
    assert_eq!(loaded.missing_env_key.as_deref(), Some("OPENAI_API_KEY"));

    let readiness = pool
        .readiness_snapshot(CredentialReadinessQuery {
            scope: Some(CredentialScope::Provider),
        })
        .await?;
    assert_eq!(readiness.total_count, 1);
    assert_eq!(readiness.missing_count, 1);
    assert_eq!(readiness.configured_count, 0);
    assert!(!format!("{readiness:?}").contains("sk-live-secret"));
    Ok(())
}
