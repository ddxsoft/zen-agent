use anyhow::Result;
use zen_agent_adapters::StaticPersonalPolicyEvaluator;
use zen_agent_domain::PolicyDecisionOutcome;
use zen_agent_ports::PolicyEvaluatorPort;

#[tokio::test]
async fn static_personal_policy_allows_native_echo_and_requires_legacy_approval() -> Result<()> {
    let evaluator = StaticPersonalPolicyEvaluator::for_p4_m4();

    let native = evaluator
        .evaluate_tool_request(test_request("native.echo"))
        .await?;
    let legacy = evaluator
        .evaluate_tool_request(test_request("legacy.echo"))
        .await?;
    let alias = evaluator
        .evaluate_tool_request(test_request("echo"))
        .await?;
    let unknown = evaluator
        .evaluate_tool_request(test_request("unknown.tool"))
        .await?;

    assert_eq!(native.outcome, PolicyDecisionOutcome::Allow);
    assert_eq!(legacy.outcome, PolicyDecisionOutcome::RequireApproval);
    assert_eq!(alias.outcome, PolicyDecisionOutcome::Deny);
    assert!(alias.reason.contains("retired"));
    assert_eq!(unknown.outcome, PolicyDecisionOutcome::Deny);
    assert_eq!(native.sandbox_profile_name, "NO_EXTERNAL_ACCESS");
    Ok(())
}

fn test_request(tool_name: &str) -> zen_agent_domain::ToolPolicyRequest {
    zen_agent_domain::ToolPolicyRequest::for_tool(
        "workspace-1",
        "session-1",
        "task-1",
        tool_name,
        1,
    )
}
