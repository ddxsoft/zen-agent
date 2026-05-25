use zen_agent_app::{
    build_sqlite_backed_app_service_with_local_plugin_executable_catalog_for_test,
    ExecutableSourceRollbackEvidenceRequest,
};

#[tokio::test]
async fn executable_source_lifecycle_inspects_plugin_source() -> anyhow::Result<()> {
    let service =
        build_sqlite_backed_app_service_with_local_plugin_executable_catalog_for_test().await?;

    let snapshot = service
        .extensions()
        .inspect_executable_source_lifecycle(
            "plugin.local".to_owned(),
            "plugin.local.echo".to_owned(),
        )
        .await?;

    assert_eq!(snapshot.source_kind, "plugin.local");
    assert_eq!(snapshot.source_id, "plugin.local.echo");
    assert_eq!(snapshot.state, "catalog_visible");
    assert!(!snapshot.recoverable);
    assert_eq!(snapshot.rollback_posture, "none");
    assert!(snapshot.latest_transition.is_none());

    Ok(())
}

#[tokio::test]
async fn executable_source_lifecycle_enable_disable_records_evidence() -> anyhow::Result<()> {
    let service =
        build_sqlite_backed_app_service_with_local_plugin_executable_catalog_for_test().await?;

    let disabled = service
        .extensions()
        .disable_executable_source(
            "plugin.local".to_owned(),
            "plugin.local.echo".to_owned(),
            Some("maintenance".to_owned()),
        )
        .await?;

    assert_eq!(disabled.action, "disable");
    assert_eq!(
        disabled.reason_code,
        "executable_source.lifecycle.operator_disabled"
    );
    assert_eq!(disabled.next_state, "disabled");
    assert_eq!(disabled.next_action.as_deref(), Some("enable"));
    assert!(disabled.manifest_digest.starts_with("sha256:"));
    assert_eq!(disabled.credential_refs, vec!["ECHO_TOKEN".to_owned()]);

    let enabled = service
        .extensions()
        .enable_executable_source("plugin.local".to_owned(), "plugin.local.echo".to_owned())
        .await?;
    assert_eq!(enabled.action, "enable");
    assert_eq!(enabled.previous_state, "disabled");
    assert_eq!(enabled.next_state, "catalog_visible");

    Ok(())
}

#[tokio::test]
async fn executable_source_lifecycle_degrade_recover_and_rollback_are_evidenced(
) -> anyhow::Result<()> {
    let service =
        build_sqlite_backed_app_service_with_local_plugin_executable_catalog_for_test().await?;

    let degraded = service
        .extensions()
        .degrade_executable_source(
            "plugin.local".to_owned(),
            "plugin.local.echo".to_owned(),
            "runtime probe failed".to_owned(),
        )
        .await?;
    assert_eq!(degraded.next_state, "degraded");
    assert_eq!(degraded.rollback_posture, "recoverable");

    let snapshot = service
        .extensions()
        .inspect_executable_source_lifecycle(
            "plugin.local".to_owned(),
            "plugin.local.echo".to_owned(),
        )
        .await?;
    assert_eq!(snapshot.state, "degraded");
    assert!(snapshot.recoverable);

    let recovered = service
        .extensions()
        .recover_executable_source("plugin.local".to_owned(), "plugin.local.echo".to_owned())
        .await?;
    assert_eq!(recovered.action, "recover");
    assert_eq!(recovered.next_state, "catalog_visible");

    let rollback = service
        .extensions()
        .record_executable_source_rollback_evidence(ExecutableSourceRollbackEvidenceRequest {
            source_kind: "plugin.local".to_owned(),
            source_id: "plugin.local.echo".to_owned(),
            reason: "rollback requires operator review".to_owned(),
            rollback_posture: "blocked".to_owned(),
            operator_intent_id: Some("intent-1".to_owned()),
        })
        .await?;
    assert_eq!(rollback.action, "record_rollback");
    assert_eq!(rollback.next_state, "rollback_blocked");
    assert_eq!(rollback.next_action.as_deref(), Some("manual_review"));

    Ok(())
}
