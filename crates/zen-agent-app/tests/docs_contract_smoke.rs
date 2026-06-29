const V0_10_2_OPERATOR_GUIDE: &str =
    include_str!("../../../docs/operations/2026-06-29-zen-agent-v0.10.2-operator-guide.md");
const V0_10_2_REPLAY_CONTRACT: &str = include_str!(
    "../../../docs/operations/2026-06-29-zen-agent-v0.10.2-replay-call-time-contract.md"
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
