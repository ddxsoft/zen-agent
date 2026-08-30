use std::collections::BTreeMap;

use zen_agent_domain::{
    RecallCandidateBoosts, RecallDecisionReason, RecallGateOutput, RecallRolloutMode,
    RecallRolloutPolicy, RecallScoringPolicyV1, RecallSelectionOutput, RecallSelectionPolicy,
    RECALL_NATIVE_SCORE_REVISION_V1, RECALL_RELEVANCE_MAX_MILLIS, RECALL_SCOPE_BOOST_MAX_MILLIS,
    RECALL_SCORING_REVISION_V1,
};

#[test]
fn scoring_policy_v1_is_bounded_revisioned_and_digest_stable() {
    let policy = RecallScoringPolicyV1::release_default();
    assert_eq!(policy.scoring_revision, RECALL_SCORING_REVISION_V1);
    assert_eq!(
        policy.channel_score_revision,
        RECALL_NATIVE_SCORE_REVISION_V1
    );
    assert_eq!(policy.base_relevance_gate_millis, 1);
    assert_eq!(policy.scope_boost_cap_millis, RECALL_SCOPE_BOOST_MAX_MILLIS);
    assert_eq!(
        policy.final_relevance_cap_millis,
        RECALL_RELEVANCE_MAX_MILLIS
    );
    policy.validate().unwrap();
    assert_eq!(policy.digest().unwrap(), policy.digest().unwrap());
    assert_eq!(policy.digest().unwrap().len(), 64);
}

#[test]
fn scoring_policy_rejects_invalid_revisions_and_bounds() {
    let valid = RecallScoringPolicyV1::release_default();
    for invalid in [
        RecallScoringPolicyV1 {
            scoring_revision: 0,
            ..valid.clone()
        },
        RecallScoringPolicyV1 {
            channel_score_revision: 0,
            ..valid.clone()
        },
        RecallScoringPolicyV1 {
            base_relevance_gate_millis: 1_001,
            ..valid.clone()
        },
        RecallScoringPolicyV1 {
            scope_boost_cap_millis: 31,
            ..valid.clone()
        },
        RecallScoringPolicyV1 {
            final_relevance_cap_millis: 999,
            ..valid.clone()
        },
    ] {
        assert!(invalid.validate().is_err());
    }
}

#[test]
fn rollout_is_legacy_compatible_and_release_default_is_explicit() {
    let old: RecallRolloutPolicy = serde_json::from_str("{}").unwrap();
    assert_eq!(old.configured_mode, RecallRolloutMode::Legacy);
    assert_eq!(old.canary_basis_points, 0);
    assert!(!old.kill_switch);

    let release = RecallRolloutPolicy::release_default();
    assert_eq!(release.configured_mode, RecallRolloutMode::ReleaseDefault);
    release.validate().unwrap();

    let invalid = RecallRolloutPolicy {
        configured_mode: RecallRolloutMode::Canary,
        canary_basis_points: 10_001,
        kill_switch: false,
    };
    assert!(invalid.validate().is_err());
}

#[test]
fn two_stage_selection_contracts_are_constructible_without_side_effects() {
    let gate = RecallGateOutput {
        admitted: Vec::new(),
        reason_counts: Vec::new(),
    };
    assert!(gate.admitted.is_empty());
    let boosts = RecallCandidateBoosts {
        scope_millis: 30,
        importance_millis: 8,
        recency_millis: 0,
    };
    assert_eq!(boosts.scope_millis, 30);
    let selection = RecallSelectionPolicy {
        top_k: 12,
        char_budget: 4_096,
    };
    assert_eq!(selection.top_k, 12);
    let output = RecallSelectionOutput {
        selected: Vec::new(),
        reason_counts: Vec::new(),
        selected_chars: 0,
    };
    assert!(output.selected.is_empty());
    let reasons = BTreeMap::from([
        (RecallDecisionReason::KnowledgeIdentityConflict, 1u32),
        (RecallDecisionReason::KnowledgeContentAlias, 2u32),
    ]);
    assert_eq!(reasons.len(), 2);
}
