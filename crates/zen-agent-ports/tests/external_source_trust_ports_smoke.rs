use std::sync::{Arc, Mutex};

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    CredentialScope, ExternalSourceId, ExternalSourceKind, ExternalSourceTrustPolicy,
    ExternalSourceTrustPolicyId, ExternalSourceTrustReadinessState, SecretInjectionMode,
    SourceDiagnosticsVisibility, SourceTransport, ToolPermissionLevel,
};
use zen_agent_ports::{ExternalSourceTrustPolicyQuery, ExternalSourceTrustPolicyStorePort};

#[derive(Default)]
struct InMemoryTrustPolicyStore {
    policies: Arc<Mutex<Vec<ExternalSourceTrustPolicy>>>,
}

#[async_trait]
impl ExternalSourceTrustPolicyStorePort for InMemoryTrustPolicyStore {
    async fn upsert_trust_policy(
        &self,
        policy: ExternalSourceTrustPolicy,
    ) -> Result<ExternalSourceTrustPolicy> {
        policy.validate()?;
        let mut policies = self.policies.lock().expect("trust policy lock");
        policies.retain(|item| {
            !(item.source_kind == policy.source_kind && item.source_id == policy.source_id)
        });
        policies.push(policy.clone());
        Ok(policy)
    }

    async fn list_trust_policies(
        &self,
        query: ExternalSourceTrustPolicyQuery,
    ) -> Result<Vec<ExternalSourceTrustPolicy>> {
        let policies = self.policies.lock().expect("trust policy lock");
        Ok(policies
            .iter()
            .filter(|policy| {
                query
                    .source_kind
                    .is_none_or(|kind| policy.source_kind == kind)
            })
            .cloned()
            .collect())
    }

    async fn get_trust_policy_for_source(
        &self,
        source_kind: ExternalSourceKind,
        source_id: &ExternalSourceId,
    ) -> Result<Option<ExternalSourceTrustPolicy>> {
        let policies = self.policies.lock().expect("trust policy lock");
        Ok(policies
            .iter()
            .find(|policy| policy.source_kind == source_kind && policy.source_id == *source_id)
            .cloned())
    }
}

#[tokio::test]
async fn trust_policy_store_lists_and_gets_by_source() -> Result<()> {
    let store = InMemoryTrustPolicyStore::default();
    let policy = provider_policy("provider.default")?;

    store.upsert_trust_policy(policy.clone()).await?;
    let listed = store
        .list_trust_policies(ExternalSourceTrustPolicyQuery {
            source_kind: Some(ExternalSourceKind::Provider),
        })
        .await?;
    let fetched = store
        .get_trust_policy_for_source(
            ExternalSourceKind::Provider,
            &ExternalSourceId::new("provider.default")?,
        )
        .await?
        .expect("policy");

    assert_eq!(listed.len(), 1);
    assert_eq!(fetched.source_id.as_str(), "provider.default");
    assert!(fetched.allows_credential_scope(CredentialScope::Provider));
    assert!(!fetched.allows_credential_scope(CredentialScope::Mcp));
    Ok(())
}

fn provider_policy(source_id: &str) -> Result<ExternalSourceTrustPolicy> {
    ExternalSourceTrustPolicy::new(
        ExternalSourceTrustPolicyId::new_for_test("00000000-0000-0000-0000-000000000063")?,
        ExternalSourceKind::Provider,
        ExternalSourceId::new(source_id)?,
        vec![CredentialScope::Provider],
        vec![ToolPermissionLevel::Read],
        vec![SourceTransport::Local],
        false,
        false,
        SecretInjectionMode::EnvReferenceOnly,
        SourceDiagnosticsVisibility::RedactedSummary,
        None,
        Some("default-redaction".to_owned()),
        ExternalSourceTrustReadinessState::Trusted,
    )
}
