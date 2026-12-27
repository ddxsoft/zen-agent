use zen_agent_domain::{
    BudgetScope, McpServerId, McpToolGrant, McpToolRiskClass, PersonalBudgetLimit, PolicyDecision,
    PolicyDecisionOutcome, PromptGuardReasonCode, PromptGuardSourceKind, PromptGuardVerdict,
    PromptGuardVerdictOutcome, SandboxCapability, SandboxProfile, ToolPolicyRequest,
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
fn omitted_session_tool_budget_allows_further_tool_units() {
    let limit = PersonalBudgetLimit::from_configured_session_cap(None);

    assert!(limit.is_unlimited());
    assert!(limit.allows(16, 1));
    assert!(limit.enforced_max_tool_units().is_none());
}

#[test]
fn configured_session_tool_budget_still_stops_at_the_cap() {
    let limit = PersonalBudgetLimit::from_configured_session_cap(Some(16));

    assert!(!limit.is_unlimited());
    assert!(limit.allows(15, 1));
    assert!(!limit.allows(16, 1));
    assert_eq!(limit.enforced_max_tool_units(), Some(16));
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
fn sandbox_profile_external_mutation_allows_only_network() {
    let profile = SandboxProfile::external_mutation();

    assert_eq!(profile.name, "EXTERNAL_MUTATION");
    assert!(profile.allows(SandboxCapability::Network));
    assert!(!profile.allows(SandboxCapability::FilesystemRead));
    assert!(!profile.allows(SandboxCapability::FilesystemWrite));
    assert!(!profile.allows(SandboxCapability::Shell));
    assert!(!profile.allows(SandboxCapability::LocalProcess));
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
    .with_pattern_key(
        "profile:local|tool:native.shell.run|sandbox:WORKSPACE_SHELL|command:cargo test -q",
    );

    assert_eq!(
        decision.risk_reason.as_deref(),
        Some("shell command can read workspace state")
    );
    assert!(decision
        .approval_pattern_key
        .as_deref()
        .unwrap()
        .contains("native.shell.run"));
}

#[test]
fn mcp_tool_grant_requires_exact_tool_scope_and_sandbox_for_mutation() -> anyhow::Result<()> {
    let server_id = McpServerId::new("patcher")?;
    let grant = McpToolGrant::new(
        server_id.clone(),
        "mcp.patcher.apply_patch".to_owned(),
        McpToolRiskClass::WriteWorkspace,
        Some("WORKSPACE_WRITE".to_owned()),
    )?;

    assert_eq!(grant.normalized_tool_name(), "mcp.patcher.apply_patch");
    assert_eq!(grant.risk_class(), McpToolRiskClass::WriteWorkspace);

    let prefix_only = McpToolGrant::new(
        server_id.clone(),
        "mcp.patcher".to_owned(),
        McpToolRiskClass::WriteWorkspace,
        Some("WORKSPACE_WRITE".to_owned()),
    );
    assert!(prefix_only.is_err());

    let no_sandbox = McpToolGrant::new(
        server_id,
        "mcp.patcher.apply_patch".to_owned(),
        McpToolRiskClass::WriteWorkspace,
        None,
    );
    assert!(no_sandbox.is_err());
    Ok(())
}

#[test]
fn mcp_tool_grant_rejects_external_and_unknown_risk_classes() -> anyhow::Result<()> {
    let server_id = McpServerId::new("patcher")?;

    let external = McpToolGrant::new(
        server_id.clone(),
        "mcp.patcher.apply_patch".to_owned(),
        McpToolRiskClass::WriteExternal,
        Some("WORKSPACE_WRITE".to_owned()),
    );
    assert!(external.is_err());

    let unknown = McpToolGrant::mutation(
        server_id,
        "mcp.patcher.apply_patch".to_owned(),
        McpToolRiskClass::Unknown,
        Some("WORKSPACE_WRITE".to_owned()),
        "workspace",
        "none",
        4096,
        16384,
        "single_use",
        Some("2026-06-24T00:00:00Z".to_owned()),
        "policy-v1",
    );
    assert!(unknown.is_err());
    assert_eq!(McpToolRiskClass::Unknown.as_str(), "unknown");
    Ok(())
}

#[test]
fn prompt_guard_verdict_serializes_stable_reason_codes() {
    let verdict = PromptGuardVerdict::new(
        PromptGuardVerdictOutcome::Review,
        PromptGuardReasonCode::PossiblePromptInjection,
        PromptGuardSourceKind::UserPrompt,
        82,
        "contains instruction hierarchy override",
    )
    .expect("valid verdict");

    assert_eq!(verdict.outcome.as_str(), "REVIEW");
    assert_eq!(verdict.reason_code.as_str(), "possible_prompt_injection");
    assert_eq!(verdict.source_kind.as_str(), "USER_PROMPT");
    assert_eq!(verdict.score, 82);
}

#[test]
fn prompt_guard_verdict_rejects_invalid_score_and_empty_detail() {
    let score_error = PromptGuardVerdict::new(
        PromptGuardVerdictOutcome::Allow,
        PromptGuardReasonCode::Safe,
        PromptGuardSourceKind::UserPrompt,
        101,
        "safe",
    )
    .expect_err("score above 100 should fail");
    assert!(score_error.to_string().contains("score"));

    let detail_error = PromptGuardVerdict::new(
        PromptGuardVerdictOutcome::Block,
        PromptGuardReasonCode::InstructionOverride,
        PromptGuardSourceKind::ToolResultReentry,
        100,
        "   ",
    )
    .expect_err("blank detail should fail");
    assert!(detail_error.to_string().contains("detail"));
}
