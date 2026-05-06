use zen_agent_domain::{ApprovalRequestState, ToolCallLifecycleState};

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
