const V0_10_2_OPERATOR_GUIDE: &str =
    include_str!("../../../docs/operations/2026-06-29-zen-agent-v0.10.2-operator-guide.md");
const V0_10_2_REPLAY_CONTRACT: &str = include_str!(
    "../../../docs/operations/2026-06-29-zen-agent-v0.10.2-replay-call-time-contract.md"
);
const V0_10_3_OPERATOR_GUIDE: &str =
    include_str!("../../../docs/operations/2026-06-30-zen-agent-v0.10.3-operator-guide.md");
const V0_10_3_CANARY_SLO: &str = include_str!(
    "../../../docs/operations/2026-06-30-zen-agent-v0.10.3-canary-slo-contract.md"
);
const V0_10_3_APPLY_CONTRACT: &str = include_str!(
    "../../../docs/operations/2026-06-30-zen-agent-v0.10.3-replay-call-time-apply-contract.md"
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
