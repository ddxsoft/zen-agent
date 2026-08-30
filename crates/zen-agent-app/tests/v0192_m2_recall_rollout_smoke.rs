use std::collections::BTreeMap;
use zen_agent_app::{
    resolve_recall_runtime_decision, RecallProductionPath, RecallRuntimeDecisionReason,
};

use time::OffsetDateTime;
use zen_agent_domain::{
    ContextBudgetEnvelope, ContextCandidate, ContextCandidateId, ContextDecisionKind,
    ContextDecisionReason, ContextOrigin, ContextSectionPriority, ContextSourceKind,
    ContextTrimStrategy, GlobalBudgetPlanInput, MemoryIdentity, MemoryRecord, RecallCandidate,
    RecallDecisionReason, RecallGatedCandidate, RecallRolloutMode, RecallRolloutPolicy,
    RecallScoringPolicyV1, RecallSelectionPolicy,
};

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

#[test]
fn global_planner_drop_keeps_planner_reason_separate_from_retrieval_reasons() {
    let record = MemoryRecord::new_workspace(
        "workspace-a".to_owned(),
        String::new(),
        "abcdefgh".to_owned(),
        OffsetDateTime::UNIX_EPOCH,
    );
    let identity = MemoryIdentity(record.memory_id.clone());
    let selection = zen_agent_app::finalize_recall_selection(
        vec![RecallGatedCandidate {
            candidate: RecallCandidate {
                identity,
                record,
                channel_scores: Vec::new(),
                base_relevance_millis: 20,
                scope_boost_millis: 0,
                final_relevance_millis: 20,
            },
            base_relevance_millis: 20,
        }],
        &BTreeMap::new(),
        &RecallScoringPolicyV1::release_default(),
        RecallSelectionPolicy {
            top_k: 1,
            char_budget: 64,
        },
    );
    assert_eq!(selection.selected.len(), 1);
    assert!(selection.reason_counts.iter().all(|item| !matches!(
        item.reason,
        RecallDecisionReason::RetrievalBudgetExceeded | RecallDecisionReason::TopKExceeded
    )));

    let plan = zen_agent_app::plan_context(GlobalBudgetPlanInput {
        envelope: ContextBudgetEnvelope {
            provider_window_units: 101,
            effective_window_units: 101,
            requested_output_units: 100,
            output_reserve_units: 100,
            provider_input_capacity_units: 1,
            tool_schema_reserve_units: 0,
            protocol_overhead_units: 0,
            safety_margin_units: 0,
            hard_input_limit_units: 1,
            candidate_capacity_units: 1,
            soft_trigger_units: 1,
            estimator_revision: 1,
            degraded_reason: None,
        },
        candidates: vec![ContextCandidate {
            id: ContextCandidateId::new("memory:admitted").unwrap(),
            source: ContextSourceKind::Memory,
            content: "abcdefgh".to_owned(),
            estimated_units: 2,
            rendered_bytes: 8,
            priority: ContextSectionPriority::Medium,
            min_units: 0,
            max_units: None,
            max_rendered_bytes: None,
            required: false,
            freshness: None,
            relevance_millis: Some(20),
            origin: ContextOrigin {
                source_item_id: Some("memory:admitted".to_owned()),
                source_sequence_start: None,
                source_sequence_end: None,
            },
            trim_strategy: ContextTrimStrategy::RejectIfOversized,
        }],
    })
    .unwrap();
    let decision = plan
        .decisions
        .iter()
        .find(|item| item.candidate_id.as_str() == "memory:admitted")
        .unwrap();
    assert_eq!(decision.kind, ContextDecisionKind::Dropped);
    assert_eq!(decision.reason, ContextDecisionReason::BudgetExhausted);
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
