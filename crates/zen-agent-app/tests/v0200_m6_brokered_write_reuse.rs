#[test]
fn brokered_write_descriptor_is_closed_and_uses_existing_scoped_authority() {
    let descriptor = include_str!("../src/sandbox_execution/output_broker.rs");
    for required in [
        "BROKERED_OUTPUT_TOOL_NAME: &str = \"brokered.output.apply\"",
        "BackendKind::BrokeredInProcess",
        "RiskClass::WorkspaceWrite",
        "brokered_writeback: true",
        "prepare_apply_plan",
    ] {
        assert!(descriptor.contains(required), "missing {required}");
    }
    assert!(!descriptor.contains("ToolSpec"));
    assert!(!descriptor.contains("generic filesystem"));

    let coordinator = include_str!("../src/sandbox_execution/coordinator.rs");
    assert!(coordinator.contains("begin_execution_intent"));

    let handoff = include_str!("../src/app/scoped_approval_handoff.rs");
    assert!(handoff.contains("find_reusable_grant"));
    assert!(handoff.contains("admit_brokered_output"));
    assert!(handoff.contains("candidate_grant_scope_digest"));
}

#[test]
fn reusable_coverage_excludes_candidate_and_preimage_from_session_scope() {
    let descriptor = include_str!("../src/sandbox_execution/output_broker.rs");
    let coverage = descriptor
        .split("let reusable_coverage = GrantCoverageRequest")
        .nth(1)
        .expect("reusable coverage construction")
        .split("Ok(PreparedBrokeredOutputApproval")
        .next()
        .expect("bounded coverage block");
    assert!(!coverage.contains("candidate_digest"));
    assert!(!coverage.contains("execution_plan_digest"));
    assert!(!coverage.contains("expected_target_digest"));
}
