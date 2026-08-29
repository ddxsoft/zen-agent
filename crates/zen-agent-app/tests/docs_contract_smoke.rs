const V0_10_2_OPERATOR_GUIDE: &str =
    include_str!("../../../docs/operations/2026-06-29-zen-agent-v0.10.2-operator-guide.md");
const V0_10_2_REPLAY_CONTRACT: &str = include_str!(
    "../../../docs/operations/2026-06-29-zen-agent-v0.10.2-replay-call-time-contract.md"
);
const V0_10_3_OPERATOR_GUIDE: &str =
    include_str!("../../../docs/operations/2026-06-30-zen-agent-v0.10.3-operator-guide.md");
const V0_10_3_CANARY_SLO: &str =
    include_str!("../../../docs/operations/2026-06-30-zen-agent-v0.10.3-canary-slo-contract.md");
const V0_10_3_APPLY_CONTRACT: &str = include_str!(
    "../../../docs/operations/2026-06-30-zen-agent-v0.10.3-replay-call-time-apply-contract.md"
);
const V0_10_4_CANARY_PROMOTION_WORKFLOW: &str = include_str!(
    "../../../docs/operations/2026-07-01-zen-agent-v0.10.4-canary-promotion-workflow.md"
);
const V0_10_5_OPERATOR_GUIDE: &str =
    include_str!("../../../docs/operations/2026-07-02-zen-agent-v0.10.5-operator-guide.md");
const V0_10_5_LLM_CANARY_SLO: &str = include_str!(
    "../../../docs/operations/2026-07-02-zen-agent-v0.10.5-llm-canary-slo-contract.md"
);
const V0_19_1_FRONTIER_OPERATOR_GUIDE: &str = include_str!(
    "../../../docs/operations/2026-08-29-zen-agent-v0.19.1-frontier-operator-guide.md"
);
const V0_19_1_KNOWN_LIMITATIONS: &str =
    include_str!("../../../docs/operations/2026-08-29-zen-agent-v0.19.1-known-limitations.md");
const V0_19_1_DEVELOPMENT_VALIDATION_NOTES: &str = include_str!(
    "../../../docs/operations/2026-08-29-zen-agent-v0.19.1-development-validation-notes.md"
);
const V0_19_1_ROLLBACK_BOUNDARY: &str =
    include_str!("../../../docs/operations/2026-08-29-zen-agent-v0.19.1-rollback-boundary.md");
const V0_19_1_M5_EVIDENCE: &str = include_str!(
    "../../../docs/plans/v0.19.1/2026-08-29-zen-agent-v0.19.1-m5-implementation-evidence.md"
);
const V0_19_1_DEVELOPMENT_CLOSURE: &str =
    include_str!("../../../docs/plans/v0.19.1/2026-08-29-zen-agent-v0.19.1-development-closure.md");
const V0_19_2_HANDOFF: &str = include_str!(
    "../../../docs/plans/v0.19.1/2026-08-29-zen-agent-v0.19.2-formal-qualification-handoff.md"
);

#[test]
fn v0_10_2_m4_docs_capture_rollout_and_replay_contracts() {
    assert!(V0_10_2_OPERATOR_GUIDE.contains("new_reduction_stages_enabled"));
    assert!(V0_10_2_OPERATOR_GUIDE.contains("explicit opt-in"));
    assert!(V0_10_2_OPERATOR_GUIDE.contains("rollback"));
    assert!(V0_10_2_OPERATOR_GUIDE.contains("ContextStatsSnapshot"));

    assert!(V0_10_2_REPLAY_CONTRACT.contains("replay_baseline_prevents_double_microcompact"));
    assert!(V0_10_2_REPLAY_CONTRACT.contains("submit_prompt"));
    assert!(V0_10_2_REPLAY_CONTRACT.contains("tool_loop_recheck"));
    assert!(V0_10_2_REPLAY_CONTRACT.contains("raw prompt"));
    assert!(V0_10_2_REPLAY_CONTRACT.contains("raw tool payload"));
    assert!(V0_10_2_REPLAY_CONTRACT.contains("embedding vector"));
    assert!(V0_10_2_REPLAY_CONTRACT.contains("query vector"));
}

#[test]
fn v0_10_3_m4_docs_capture_canary_slo_apply_contract_and_non_goals() {
    assert!(V0_10_3_OPERATOR_GUIDE.contains("effective_units_before"));
    assert!(V0_10_3_OPERATOR_GUIDE.contains("effective_units_after"));
    assert!(V0_10_3_OPERATOR_GUIDE.contains("reduction_apply_mode"));
    assert!(V0_10_3_OPERATOR_GUIDE.contains("explicit opt-in"));
    assert!(V0_10_3_OPERATOR_GUIDE.contains("new_reduction_stages_enabled=false"));

    for required in [
        "minimum eligible invocation count",
        "baseline window",
        "p95",
        "insufficient_data",
        "rollback owner",
        "degraded_reason",
        "apply_units_mismatch",
    ] {
        assert!(V0_10_3_CANARY_SLO.contains(required), "missing {required}");
    }

    for required in [
        "Call-time Prompt View [B]",
        "ReductionApplyMetadata",
        "InPlaceMutate",
        "ProjectionReload",
        "NoApply",
        "replay_baseline_prevents_double_microcompact",
        "raw prompt",
        "raw tool payload",
        "embedding vector",
        "query vector",
    ] {
        assert!(
            V0_10_3_APPLY_CONTRACT.contains(required),
            "missing {required}"
        );
    }

    let combined =
        format!("{V0_10_3_OPERATOR_GUIDE}\n{V0_10_3_CANARY_SLO}\n{V0_10_3_APPLY_CONTRACT}");
    for forbidden_claim in [
        "default-on optional LLM",
        "vector production ready",
        "memory tree production",
        "automatic memory rewrite",
        "client-side reduction apply",
    ] {
        assert!(
            !combined.contains(forbidden_claim),
            "forbidden claim {forbidden_claim}"
        );
    }
}

#[test]
fn v0_10_4_m4_docs_capture_promotion_boundary_and_non_goals() {
    for required in [
        "M4 records assessment evidence only",
        "diagnostics reduction-metrics",
        "diagnostics canary-promotion record",
        "diagnostics canary-promotion get",
        "diagnostics canary-promotion list",
        "Pass permits discussion of wider explicit opt-in; it does not widen rollout",
        "Stopped is explicit evidence; rollback is a separate operator action",
        "rollback owner is required",
        "minimum eligible invocation count is 50",
        "5% p95 pressure improvement",
        "clear the workspace override",
        "v0.10.3 rollback flags",
    ] {
        assert!(
            V0_10_4_CANARY_PROMOTION_WORKFLOW.contains(required),
            "missing {required}"
        );
    }

    for non_goal in [
        "no default-on",
        "no auto-promote",
        "no optional LLM",
        "no vector production",
    ] {
        assert!(
            V0_10_4_CANARY_PROMOTION_WORKFLOW.contains(non_goal),
            "missing non-goal {non_goal}"
        );
    }

    for forbidden_claim in [
        "Pass automatically widens rollout",
        "Pass applies promotion",
        "default-on reduction",
        "auto-promote on pass",
    ] {
        assert!(
            !V0_10_4_CANARY_PROMOTION_WORKFLOW.contains(forbidden_claim),
            "forbidden claim {forbidden_claim}"
        );
    }
}

#[test]
fn v0_10_5_m4_docs_capture_llm_canary_boundary_and_non_goals() {
    let combined = format!("{V0_10_5_OPERATOR_GUIDE}\n{V0_10_5_LLM_CANARY_SLO}");
    for required in [
        "ContextReductionPolicyOverride.llm",
        "ContextReductionLlmCanaryOverride",
        "tool_llm_summarizer_enabled",
        "transcript_llm_autocompact_enabled",
        "llm_breaker_open",
        "llm_validation_failed",
        "llm_provider_timeout",
        "no default-on LLM",
        "no automatic LLM promotion",
        "full serialized regression remains M5",
        "raw summarizer payloads are never exposed",
    ] {
        assert!(combined.contains(required), "missing {required}");
    }
}

#[test]
fn v0191_m5_operations_docs_match_rollout_boundary() {
    let combined = format!(
        "{V0_19_1_FRONTIER_OPERATOR_GUIDE}\n{V0_19_1_KNOWN_LIMITATIONS}\n{V0_19_1_DEVELOPMENT_VALIDATION_NOTES}\n{V0_19_1_ROLLBACK_BOUNDARY}"
    );
    for required in [
        "kill-switch > workspace override > release default",
        "projection/checkpoint/frontier/truth",
        "mandatory final guard",
        "OWNER_EXCEPTION",
        "NOT_RECERTIFIED",
        "BLOCKED",
        "release_ready=false",
        "v0.19.2",
        "LLM fold default-off",
    ] {
        assert!(combined.contains(required), "missing {required}");
    }
}

#[test]
fn v0191_m5_closure_docs_preserve_development_only_boundary() {
    let combined =
        format!("{V0_19_1_M5_EVIDENCE}\n{V0_19_1_DEVELOPMENT_CLOSURE}\n{V0_19_2_HANDOFF}");
    for required in [
        "Implemented / Development-closed",
        "technical_integrated_qualification = BLOCKED",
        "serialized_workspace_regression = NOT_RECERTIFIED",
        "release_ready = false",
        "formal_release_target = v0.19.2",
        "current-candidate serialized workspace PASS",
    ] {
        assert!(combined.contains(required), "missing {required}");
    }
    for forbidden in [
        "release_ready = true",
        "technical_integrated_qualification = PASS",
        "serialized_workspace_regression = PASS",
    ] {
        assert!(!combined.contains(forbidden), "forbidden {forbidden}");
    }
}
