use anyhow::Result;
use zen_agent_app::RuntimeBuilder;
use zen_agent_domain::{SemanticFoldRuntimeConfig, SemanticRouteAllowlistEntry};

#[tokio::test]
async fn runtime_snapshot_is_default_off_and_never_release_default() -> Result<()> {
    let app = RuntimeBuilder::sqlite_defaults().build().await?;
    let snapshot = app.runtime_options_for_test();
    assert!(!snapshot.semantic_fold_enabled);
    assert!(!snapshot.semantic_fold_kill_switch);
    assert_eq!(snapshot.semantic_fold_allowlisted_workspace_count, 0);
    assert_eq!(snapshot.semantic_fold_allowlisted_route_count, 0);
    assert!(!snapshot.semantic_fold_release_default_enabled);
    Ok(())
}

#[tokio::test]
async fn exact_canary_and_kill_switch_are_visible_without_secret_material() -> Result<()> {
    let config = SemanticFoldRuntimeConfig {
        enabled: true,
        kill_switch: true,
        workspace_allowlist: vec!["workspace-a".into()],
        route_allowlist: vec![SemanticRouteAllowlistEntry {
            route_id: "primary".into(),
            provider_id: "stub".into(),
            model_id: "stub".into(),
            data_processing_policy_id: "shareable-v1".into(),
            data_processing_policy_revision: 1,
        }],
    };
    let app = RuntimeBuilder::sqlite_defaults()
        .with_semantic_fold_runtime_config(config)
        .build()
        .await?;
    let snapshot = app.runtime_options_for_test();
    assert!(snapshot.semantic_fold_enabled);
    assert!(snapshot.semantic_fold_kill_switch);
    assert_eq!(snapshot.semantic_fold_allowlisted_workspace_count, 1);
    assert_eq!(snapshot.semantic_fold_allowlisted_route_count, 1);
    assert!(!snapshot.semantic_fold_release_default_enabled);
    Ok(())
}
