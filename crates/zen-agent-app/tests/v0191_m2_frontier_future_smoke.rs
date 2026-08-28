#[test]
fn m3_atomic_compare_and_advance_port_exists() {
    let source = include_str!("../../zen-agent-ports/src/context_projection_store.rs");
    assert!(source.contains("compare_and_advance_session_frontier"));
    assert!(source.contains("compare_and_repair_session_projection"));
    assert!(source.contains("get_frontier_checkpoint_by_projection_id"));
}

#[test]
#[ignore = "enabled in M4-T7 after both hot paths use the shared bounded workflow"]
fn m4_submit_and_tool_loop_are_frontier_wired() {
    let shared = include_str!("../src/session/workflow/bounded_frontier.rs");
    let submit = include_str!("../src/session/workflow/submit_prompt.rs");
    let tool_loop = include_str!("../src/app/services/model_loop_context.rs");
    assert!(shared.contains("plan_frontier("));
    assert!(shared.contains("commit_frontier_with_recompute("));
    assert!(submit.contains("run_bounded_frontier("));
    assert!(tool_loop.contains("run_bounded_frontier("));
}
