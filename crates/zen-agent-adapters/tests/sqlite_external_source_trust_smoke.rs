use anyhow::Result;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    CredentialScope, ExternalSourceId, ExternalSourceKind, ExternalSourceTrustPolicy,
    ExternalSourceTrustPolicyId, ExternalSourceTrustReadinessState, SecretInjectionMode,
    SourceDiagnosticsVisibility, SourceTransport, ToolPermissionLevel,
};
use zen_agent_ports::{ExternalSourceTrustPolicyQuery, ExternalSourceTrustPolicyStorePort};

#[tokio::test]
async fn sqlite_trust_policy_store_persists_and_filters_by_source() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("trust-policy")).await?;
    let provider = policy(
        ExternalSourceKind::Provider,
        "provider.default",
        CredentialScope::Provider,
    )?;
    let mcp = policy(ExternalSourceKind::Mcp, "mcp.docs", CredentialScope::Mcp)?;

    store.upsert_trust_policy(provider).await?;
    store.upsert_trust_policy(mcp).await?;

    let providers = store
        .list_trust_policies(ExternalSourceTrustPolicyQuery {
            source_kind: Some(ExternalSourceKind::Provider),
        })
        .await?;
    let fetched = store
        .get_trust_policy_for_source(ExternalSourceKind::Mcp, &ExternalSourceId::new("mcp.docs")?)
        .await?
        .expect("mcp policy");

    assert_eq!(providers.len(), 1);
    assert_eq!(providers[0].source_id.as_str(), "provider.default");
    assert_eq!(fetched.source_kind.as_str(), "mcp");
    assert!(fetched.allows_credential_scope(CredentialScope::Mcp));
    assert!(!fetched.allows_credential_scope(CredentialScope::Provider));
    Ok(())
}

fn policy(
    kind: ExternalSourceKind,
    source_id: &str,
    scope: CredentialScope,
) -> Result<ExternalSourceTrustPolicy> {
    ExternalSourceTrustPolicy::new(
        ExternalSourceTrustPolicyId(Uuid::new_v4()),
        kind,
        ExternalSourceId::new(source_id)?,
        vec![scope],
        vec![ToolPermissionLevel::Read],
        vec![if kind == ExternalSourceKind::Mcp {
            SourceTransport::Stdio
        } else {
            SourceTransport::Local
        }],
        false,
        kind == ExternalSourceKind::Mcp,
        SecretInjectionMode::EnvReferenceOnly,
        SourceDiagnosticsVisibility::RedactedSummary,
        None,
        Some("default-redaction".to_owned()),
        ExternalSourceTrustReadinessState::Trusted,
    )
}

fn temp_sqlite_database_url(prefix: &str) -> String {
    let path = std::env::temp_dir().join(format!(
        "zen-agent-{prefix}-{}.sqlite",
        uuid::Uuid::new_v4()
    ));
    format!("sqlite://{}?mode=rwc", path.display())
}

#[tokio::test]
async fn knowledge_scope_roundtrips_through_serde_and_reopened_sqlite() -> Result<()> {
    let kind = ExternalSourceKind::Knowledge;
    let scope = CredentialScope::Knowledge;
    assert_eq!(kind.as_str(), "knowledge");
    assert_eq!(scope.as_str(), "knowledge");
    assert_eq!(
        serde_json::from_str::<ExternalSourceKind>(&serde_json::to_string(&kind)?)?,
        kind
    );
    assert_eq!(
        serde_json::from_str::<CredentialScope>(&serde_json::to_string(&scope)?)?,
        scope
    );
    let directory = tempfile::tempdir()?;
    let database_url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("trust.sqlite").display()
    );
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    let mut configured = policy(kind, "zenkb-local", scope)?;
    configured.allowed_transports = vec![SourceTransport::Http];
    configured.allow_network_egress = true;
    let expected_id = configured.policy_id.clone();
    store.upsert_trust_policy(configured).await?;
    drop(store);
    let reopened = SqliteRuntimeStateStore::connect(&database_url).await?;
    let loaded = reopened
        .get_trust_policy_for_source(kind, &ExternalSourceId::new("zenkb-local")?)
        .await?
        .expect("persisted knowledge policy");
    assert_eq!(loaded.policy_id, expected_id);
    assert_eq!(loaded.source_kind, kind);
    assert_eq!(loaded.allowed_credential_scopes, vec![scope]);
    assert_eq!(loaded.allowed_transports, vec![SourceTransport::Http]);
    assert!(loaded.allow_network_egress);
    assert!(!loaded.allow_local_process);
    Ok(())
}
