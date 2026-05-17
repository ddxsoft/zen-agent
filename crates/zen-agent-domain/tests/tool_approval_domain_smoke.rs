use zen_agent_domain::{
    ApprovalRequestState, ToolCallLifecycleState, ToolRuntimeContractKind, ToolRuntimeMatrixRow,
    ToolOutputCompactionEvidence, ToolOutputCompactionRule, ToolRuntimeOutcome,
};

#[test]
fn tool_and_approval_lifecycle_contracts_hold() {
    assert!(ToolCallLifecycleState::Requested.can_transition_to(ToolCallLifecycleState::Running));
    assert!(ToolCallLifecycleState::Running.can_transition_to(ToolCallLifecycleState::Succeeded));
    assert!(ToolCallLifecycleState::Running.can_transition_to(ToolCallLifecycleState::Failed));
    assert!(ApprovalRequestState::Pending.can_transition_to(ApprovalRequestState::Approved));
    assert!(ApprovalRequestState::Pending.can_transition_to(ApprovalRequestState::Denied));
    assert!(!ApprovalRequestState::Approved.can_transition_to(ApprovalRequestState::Pending));
}

#[test]
fn approval_request_carries_operator_visible_safety_context() {
    let context = zen_agent_domain::ApprovalSafetyContext {
        command: Some("cargo test -q".to_owned()),
        path: None,
        workspace_root: Some("E:/taiyi-soft/zen-agent".to_owned()),
        sandbox_profile_name: "WORKSPACE_SHELL".to_owned(),
        estimated_tool_units: 3,
        risk_reason: "workspace shell command requires approval".to_owned(),
        pattern_key:
            "profile:local|tool:native.shell.run|sandbox:WORKSPACE_SHELL|command:cargo test -q"
                .to_owned(),
        operator_explanation: "Runs a shell command inside the configured workspace.".to_owned(),
    };

    assert_eq!(context.sandbox_profile_name, "WORKSPACE_SHELL");
    assert!(context.pattern_key.contains("native.shell.run"));
    assert!(context.operator_explanation.contains("workspace"));
}

#[test]
fn tool_runtime_outcome_contract_names_are_stable() {
    assert_eq!(ToolRuntimeOutcome::Succeeded.as_str(), "SUCCEEDED");
    assert_eq!(ToolRuntimeOutcome::Denied.as_str(), "DENIED");
    assert_eq!(ToolRuntimeOutcome::Rejected.as_str(), "REJECTED");
    assert_eq!(ToolRuntimeOutcome::Failed.as_str(), "FAILED");

    assert_eq!(
        ToolRuntimeContractKind::ApprovalDenied.as_str(),
        "approval_denied"
    );
    assert_eq!(
        ToolRuntimeContractKind::PolicyRejected.as_str(),
        "policy_rejected"
    );
    assert_eq!(
        ToolRuntimeContractKind::SandboxRejected.as_str(),
        "sandbox_rejected"
    );
    assert_eq!(ToolRuntimeContractKind::ToolFailed.as_str(), "tool_failed");
    assert_eq!(
        ToolRuntimeContractKind::ToolSucceeded.as_str(),
        "tool_succeeded"
    );
}

#[test]
fn tool_runtime_matrix_rows_expose_operator_contract() {
    let denied = ToolRuntimeMatrixRow::approval_denied();
    assert_eq!(denied.outcome, ToolRuntimeOutcome::Denied);
    assert_eq!(
        denied.contract_kind,
        ToolRuntimeContractKind::ApprovalDenied
    );
    assert!(denied.not_executed);
    assert_eq!(denied.task_terminal_state, "CANCELED");
    assert_eq!(denied.assistant_continuation, "denial_only");

    let timeout = ToolRuntimeMatrixRow::tool_timeout();
    assert_eq!(timeout.outcome, ToolRuntimeOutcome::Failed);
    assert_eq!(timeout.contract_kind, ToolRuntimeContractKind::ToolFailed);
    assert!(!timeout.not_executed);
    assert_eq!(timeout.task_terminal_state, "FAILED");
    assert_eq!(timeout.assistant_continuation, "terminal_error");

    let partial = ToolRuntimeMatrixRow::partial_output();
    assert_eq!(partial.outcome, ToolRuntimeOutcome::Succeeded);
    assert_eq!(
        partial.contract_kind,
        ToolRuntimeContractKind::ToolSucceeded
    );
    assert!(!partial.not_executed);
    assert_eq!(partial.assistant_continuation, "normal_with_partial_flag");
}

#[test]
fn tool_output_compaction_evidence_preserves_original_and_compacted_sizes() {
    let evidence = ToolOutputCompactionEvidence::new(
        "call-1",
        "native.shell.run",
        ToolOutputCompactionRule::ShellOutputHeadTail,
        4096,
        512,
        Some("stdout exceeded replay budget".to_owned()),
    )
    .expect("valid evidence");

    assert_eq!(evidence.rule.as_str(), "shell_output_head_tail");
    assert_eq!(evidence.original_byte_count, 4096);
    assert_eq!(evidence.compacted_byte_count, 512);
}

#[test]
fn tool_output_compaction_evidence_validates_ids_and_byte_relationships() {
    let empty_id = ToolOutputCompactionEvidence::new(
        "",
        "native.shell.run",
        ToolOutputCompactionRule::ShellOutputHeadTail,
        10,
        5,
        None,
    )
    .expect_err("empty id should fail");
    assert!(empty_id.to_string().contains("tool_call_id"));

    let byte_error = ToolOutputCompactionEvidence::new(
        "call-1",
        "native.shell.run",
        ToolOutputCompactionRule::ShellOutputHeadTail,
        10,
        11,
        None,
    )
    .expect_err("compacted bytes above original should fail");
    assert!(byte_error.to_string().contains("compacted_byte_count"));

    ToolOutputCompactionEvidence::new(
        "call-1",
        "native.echo",
        ToolOutputCompactionRule::None,
        10,
        10,
        None,
    )
    .expect("rule none may preserve original size");
}
