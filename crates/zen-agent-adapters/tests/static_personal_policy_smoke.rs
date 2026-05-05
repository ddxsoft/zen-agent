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
    let fs_read = evaluator
        .evaluate_tool_request(test_request("native.fs.read"))
        .await?;
    let fs_write = evaluator
        .evaluate_tool_request(test_request("native.fs.write"))
        .await?;
    let shell = evaluator
        .evaluate_tool_request(test_request("native.shell.run"))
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
    assert_eq!(fs_read.outcome, PolicyDecisionOutcome::Allow);
    assert_eq!(fs_write.outcome, PolicyDecisionOutcome::RequireApproval);
    assert_eq!(shell.outcome, PolicyDecisionOutcome::RequireApproval);
    assert_eq!(legacy.outcome, PolicyDecisionOutcome::RequireApproval);
    assert_eq!(alias.outcome, PolicyDecisionOutcome::Deny);
    assert!(alias.reason.contains("retired"));
    assert_eq!(unknown.outcome, PolicyDecisionOutcome::Deny);
    assert_eq!(native.sandbox_profile_name, "NO_EXTERNAL_ACCESS");
    assert_eq!(fs_read.sandbox_profile_name, "WORKSPACE_READ");
    assert_eq!(fs_write.sandbox_profile_name, "WORKSPACE_WRITE");
    assert_eq!(shell.sandbox_profile_name, "WORKSPACE_SHELL");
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
