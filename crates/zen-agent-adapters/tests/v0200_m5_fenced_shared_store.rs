use anyhow::Result;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{ApprovalTtlPolicy, AuditBreakerHealth};
use zen_agent_ports::{ApprovalAuthorityStorePort, BreakerMutationOutcome};

#[tokio::test]
async fn fenced_runtime_store_reuses_its_pool_for_typed_authority() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let configured_path = directory.path().join("runtime-state.sqlite3");
    let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
    let runtime =
        SqliteRuntimeStateStore::connect_v0200_fenced(&configured_path, ttl.clone()).await?;
    let authority = runtime.v0200_approval_authority_store(ttl).await?;

    assert!(runtime.busy_timeout_ms().await? > 0);
    assert!(matches!(
        authority
            .verify_startup_audit_health(0, time::OffsetDateTime::now_utc())
            .await?,
        BreakerMutationOutcome::AlreadyApplied(ref snapshot)
            if snapshot.health == AuditBreakerHealth::Closed && snapshot.epoch == 0
    ));

    // The configured legacy path is fenced into a v0.20 directory layout.
    assert!(configured_path.is_dir());
    Ok(())
}
