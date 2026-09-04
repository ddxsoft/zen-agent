use anyhow::Result;
use zen_agent_app::{RecallProductionPath, RuntimeTestBuilder};
use zen_agent_domain::{
    resolve_semantic_fold_runtime, CalibrationProductionPath, CalibrationRolloutMode,
    RecallRolloutMode, SemanticFoldRuntimeConfig, SemanticFoldRuntimeInput,
};

#[tokio::test]
async fn default_runtime_composition_preserves_v0192_release_policy_boundaries() -> Result<()> {
    let app = RuntimeTestBuilder::sqlite().build_app().await?;
    let snapshot = app.runtime_options_for_test();

    assert_eq!(
        snapshot.recall_rollout_configured_mode,
        RecallRolloutMode::ReleaseDefault
    );
    assert_eq!(
        snapshot.recall_rollout_effective_default,
        RecallProductionPath::Normalized
    );
    assert_eq!(
        snapshot.calibration_rollout_configured_mode,
        CalibrationRolloutMode::ReleaseDefault
    );
    assert_eq!(
        snapshot.calibration_rollout_effective_default,
        CalibrationProductionPath::Calibrated
    );
    assert!(!snapshot.semantic_fold_enabled);
    assert!(!snapshot.semantic_fold_release_default_enabled);

    let semantic = SemanticFoldRuntimeConfig::default();
    let decision = resolve_semantic_fold_runtime(SemanticFoldRuntimeInput {
        globally_enabled: semantic.enabled,
        kill_switch: semantic.kill_switch,
        workspace_id: "runtime-default",
        workspace_allowlist: &semantic.workspace_allowlist,
        route_id: "runtime-default",
        provider_id: "runtime-default",
        model_id: "runtime-default",
        route_allowlist: &semantic.route_allowlist,
        policy_id: None,
        policy_revision: None,
        fallback_route_index: None,
    });
    assert!(decision.semantic_final_guard_required);
    assert!(decision.main_final_guard_required);
    Ok(())
}
