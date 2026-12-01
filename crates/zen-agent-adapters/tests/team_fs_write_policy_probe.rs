//! Phase 4 reverse probe: team fs.write is allowed by the fixed team policy,
//! so it never enters the personal workspace-session approval path.

use anyhow::Result;
use zen_agent_adapters::TomlRiskPolicyEvaluator;
use zen_agent_domain::{
    PolicyDecisionOutcome, ToolApprovalMode, ToolInputSchema, ToolPolicyRequest, ToolRiskClass,
    ToolSpec,
};
use zen_agent_ports::PolicyEvaluatorPort;

const POLICY: &str = include_str!("../../../packaging/policies/team-risk-policy.toml");

#[tokio::test]
async fn team_policy_allows_native_fs_write_without_approval() -> Result<()> {
    let tool = ToolSpec::native(
        "native.fs.write",
        "write a workspace file",
        ToolInputSchema::object(vec![("path".into(), "string".into())]),
    )
    .with_risk_class(ToolRiskClass::WriteWorkspace);
    let publish = ToolSpec::native(
        "workspace.publish_document",
        "publish a project document",
        ToolInputSchema::object(vec![("path".into(), "string".into())]),
    )
    .with_risk_class(ToolRiskClass::ExternalMutation);
    let policy = TomlRiskPolicyEvaluator::from_toml(POLICY, &[tool.clone(), publish])?;
    let mut request = ToolPolicyRequest::test_tool("native.fs.write").with_registered_tool(&tool);
    request.execution_config_digest = Some("a".repeat(64));
    let decision = policy.evaluate_tool_request(request).await?;
    assert_eq!(decision.outcome, PolicyDecisionOutcome::Allow);
    assert_eq!(decision.risk_class, Some(ToolRiskClass::WriteWorkspace));
    assert_eq!(decision.approval_mode, Some(ToolApprovalMode::Allow));
    Ok(())
}
