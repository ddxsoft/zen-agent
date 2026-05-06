use zen_agent_domain::{
    BudgetScope, PersonalBudgetLimit, PolicyDecision, PolicyDecisionOutcome, SandboxCapability,
    SandboxProfile, ToolPolicyRequest,
};

#[test]
fn policy_decision_freezes_allow_approval_and_deny_contract() {
    let allowed = PolicyDecision::allow("native.echo", "native high-frequency tool");
    let approval = PolicyDecision::require_approval("legacy.echo", "legacy compatibility tool");
    let denied = PolicyDecision::deny("unknown.tool", "tool is not allowlisted");

    assert_eq!(allowed.outcome, PolicyDecisionOutcome::Allow);
    assert_eq!(approval.outcome, PolicyDecisionOutcome::RequireApproval);
    assert_eq!(denied.outcome, PolicyDecisionOutcome::Deny);
    assert!(approval.reason.contains("legacy compatibility"));
}

#[test]
fn personal_budget_limit_tracks_session_tool_units() {
    let limit = PersonalBudgetLimit::session_tool_units(3);

    assert_eq!(limit.scope, BudgetScope::Session);
    assert_eq!(limit.max_tool_units, 3);
    assert!(limit.allows(2, 1));
    assert!(!limit.allows(3, 1));
}

#[test]
fn sandbox_profile_defaults_to_no_external_access() {
    let profile = SandboxProfile::no_external_access();

    assert_eq!(profile.name, "NO_EXTERNAL_ACCESS");
    assert!(!profile.allows(SandboxCapability::Network));
    assert!(!profile.allows(SandboxCapability::FilesystemWrite));
    assert!(!profile.allows(SandboxCapability::Shell));
}

#[test]
fn tool_policy_request_carries_context_and_estimated_budget() {
    let request =
        ToolPolicyRequest::for_tool("workspace-1", "session-1", "task-1", "native.echo", 1);

    assert_eq!(request.tool_name, "native.echo");
    assert_eq!(request.estimated_tool_units, 1);
}

#[test]
fn policy_decision_can_explain_approval_pattern_and_risk() {
    let decision = PolicyDecision::require_approval_with_sandbox(
        "native.shell.run",
        "workspace shell command",
        "WORKSPACE_SHELL",
    )
    .with_risk("shell command can read workspace state")
    .with_pattern_key("profile:local|tool:native.shell.run|sandbox:WORKSPACE_SHELL|command:cargo test -q");

    assert_eq!(
        decision.risk_reason.as_deref(),
        Some("shell command can read workspace state")
    );
    assert!(
        decision
            .approval_pattern_key
            .as_deref()
            .unwrap()
            .contains("native.shell.run")
    );
}
