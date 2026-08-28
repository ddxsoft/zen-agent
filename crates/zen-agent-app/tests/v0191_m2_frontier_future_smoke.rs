#[test]
fn m3_atomic_compare_and_advance_port_exists() {
    let source = include_str!("../../zen-agent-ports/src/context_projection_store.rs");
    assert!(source.contains("compare_and_advance_session_frontier"));
    assert!(source.contains("compare_and_repair_session_projection"));
    assert!(source.contains("get_frontier_checkpoint_by_projection_id"));
}

#[test]
#[ignore = "enabled in M4 when both hot paths use bounded frontier planning"]
fn m4_submit_and_tool_loop_are_frontier_wired() {
    let submit = include_str!("../src/session/workflow/submit_prompt.rs");
    let tool_loop = include_str!("../src/app/services/model_loop_context.rs");
    assert!(
        submit.contains("plan_frontier(") && tool_loop.contains("plan_frontier("),
        "both SubmitPrompt and ToolLoopRecheck must use frontier planning"
    );
}
