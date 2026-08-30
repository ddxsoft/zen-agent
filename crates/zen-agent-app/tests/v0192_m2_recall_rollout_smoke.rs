use zen_agent_app::{
    resolve_recall_runtime_decision, RecallProductionPath, RecallRuntimeDecisionReason,
};
use zen_agent_domain::{RecallRolloutMode, RecallRolloutPolicy};

#[test]
fn rollout_matrix_is_deterministic_and_kill_switch_is_fail_closed() {
    let cases = [
        (
            policy(RecallRolloutMode::Legacy, 0, false),
            RecallProductionPath::Legacy,
            false,
            RecallRuntimeDecisionReason::LegacyConfigured,
        ),
        (
            policy(RecallRolloutMode::Shadow, 0, false),
            RecallProductionPath::Legacy,
            true,
            RecallRuntimeDecisionReason::ShadowConfigured,
        ),
        (
            policy(RecallRolloutMode::Canary, 10_000, false),
            RecallProductionPath::Normalized,
            false,
            RecallRuntimeDecisionReason::CanarySelected,
        ),
        (
            policy(RecallRolloutMode::Canary, 0, false),
            RecallProductionPath::Legacy,
            false,
            RecallRuntimeDecisionReason::CanaryNotSelected,
        ),
        (
            policy(RecallRolloutMode::ReleaseDefault, 0, false),
            RecallProductionPath::Normalized,
            false,
            RecallRuntimeDecisionReason::ReleaseDefault,
        ),
    ];

    for (policy, production, shadow_compare, reason) in cases {
        let first = resolve_recall_runtime_decision(&policy, "workspace-a").unwrap();
        let second = resolve_recall_runtime_decision(&policy, "workspace-a").unwrap();
        assert_eq!(first, second);
        assert_eq!(first.effective_production, production);
        assert_eq!(first.shadow_compare, shadow_compare);
        assert_eq!(first.reason, reason);
        assert!(!first.kill_switch_applied);
        assert_eq!(
            first.canary_bucket.is_some(),
            policy.configured_mode == RecallRolloutMode::Canary
        );
    }

    for mode in [
        RecallRolloutMode::Legacy,
        RecallRolloutMode::Shadow,
        RecallRolloutMode::Canary,
        RecallRolloutMode::ReleaseDefault,
    ] {
        let decision =
            resolve_recall_runtime_decision(&policy(mode, 5_000, true), "workspace-a").unwrap();
        assert_eq!(decision.effective_production, RecallProductionPath::Legacy);
        assert!(!decision.shadow_compare);
        assert!(decision.kill_switch_applied);
        assert_eq!(decision.reason, RecallRuntimeDecisionReason::KillSwitch);
        assert_eq!(decision.canary_bucket, None);
    }
}

#[test]
fn rollout_evidence_is_sanitized_and_workspace_sensitive_only_for_canary() {
    let policy = policy(RecallRolloutMode::Canary, 5_000, false);
    let first = resolve_recall_runtime_decision(&policy, "workspace-a").unwrap();
    let second = resolve_recall_runtime_decision(&policy, "workspace-b").unwrap();
    let rendered = serde_json::to_string(&first).unwrap();

    assert!(first.canary_bucket.is_some());
    assert!(second.canary_bucket.is_some());
    assert!(!rendered.contains("workspace-a"));
    assert!(!rendered.contains("prompt"));
    assert!(!rendered.contains("memory"));
}

#[tokio::test]
async fn runtime_builder_defaults_to_promoted_policy_and_override_is_isolated() {
    let default_root = tempfile::tempdir().unwrap();
    let default_app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_database_url("sqlite::memory:")
        .with_workspace_root(default_root.path().to_path_buf())
        .build()
        .await
        .unwrap();
    let default_snapshot = default_app.runtime_options_for_test();
    assert_eq!(
        default_snapshot.recall_rollout_configured_mode,
        RecallRolloutMode::ReleaseDefault
    );
    assert_eq!(
        default_snapshot.recall_rollout_effective_default,
        RecallProductionPath::Normalized
    );

    let rollback_root = tempfile::tempdir().unwrap();
    let rollback_app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_database_url("sqlite::memory:")
        .with_workspace_root(rollback_root.path().to_path_buf())
        .with_recall_rollout_policy(policy(RecallRolloutMode::ReleaseDefault, 0, true))
        .build()
        .await
        .unwrap();
    let rollback_snapshot = rollback_app.runtime_options_for_test();
    assert_eq!(
        rollback_snapshot.recall_rollout_effective_default,
        RecallProductionPath::Legacy
    );
    assert!(rollback_snapshot.recall_rollout_kill_switch);
    assert_eq!(
        rollback_snapshot.frontier_release_default,
        default_snapshot.frontier_release_default
    );
    assert_eq!(
        rollback_snapshot.frontier_kill_switch,
        default_snapshot.frontier_kill_switch
    );
    assert_eq!(
        rollback_snapshot.llm_compaction_enabled,
        default_snapshot.llm_compaction_enabled
    );
}

fn policy(
    mode: RecallRolloutMode,
    canary_basis_points: u16,
    kill_switch: bool,
) -> RecallRolloutPolicy {
    RecallRolloutPolicy {
        configured_mode: mode,
        canary_basis_points: if mode == RecallRolloutMode::Canary {
            canary_basis_points
        } else {
            0
        },
        kill_switch,
    }
}
