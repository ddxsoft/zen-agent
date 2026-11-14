use anyhow::Result;
use zen_agent_adapters::TomlRiskPolicyEvaluator;
use zen_agent_domain::{
    PolicyDecisionOutcome, ToolApprovalMode, ToolBackend, ToolInputSchema, ToolPolicyRequest,
    ToolRiskClass, ToolSpec,
};
use zen_agent_ports::PolicyEvaluatorPort;

const POLICY: &str = include_str!("../../../packaging/policies/team-risk-policy.toml");

fn tool(name: &str, risk: ToolRiskClass) -> ToolSpec {
    ToolSpec::native(
        name,
        "registered test tool",
        ToolInputSchema::object(vec![("input".into(), "string".into())]),
    )
    .with_risk_class(risk)
}

#[tokio::test]
async fn table_driven_r0_r4_decisions() -> Result<()> {
    use ToolApprovalMode as Approval;
    use ToolRiskClass as Risk;
    let tools = vec![
        tool("native.fs.read", Risk::ReadWorkspace),
        tool("workspace.save_artifact", Risk::WriteWorkspace),
        tool("native.shell.run", Risk::ExecuteProcess),
        tool("repository.publish_branch", Risk::ExternalMutation),
        tool("workspace.publish_document", Risk::ExternalMutation),
    ];
    let source = format!("{POLICY}\n[tools.\"workspace.publish_document\"]\nrisk_class = \"sensitive_shared\"\ndecision = \"approve_maintainer\"\n");
    let policy = TomlRiskPolicyEvaluator::from_toml(&source, &tools)?;
    for (tool, expected, mode) in tools
        .iter()
        .zip([
            (Risk::ReadWorkspace, Approval::Allow),
            (Risk::WriteWorkspace, Approval::Allow),
            (Risk::ExecuteProcess, Approval::ApproveSession),
            (Risk::ExternalMutation, Approval::ApproveOnce),
            (Risk::SensitiveShared, Approval::ApproveMaintainer),
        ])
        .map(|(tool, (risk, mode))| (tool, risk, mode))
    {
        let mut request = ToolPolicyRequest::test_tool(&tool.name).with_registered_tool(tool);
        request.execution_config_digest = Some("a".repeat(64));
        let result = policy.evaluate_tool_request(request).await?;
        assert_eq!(result.risk_class, Some(expected));
        assert_eq!(result.approval_mode, Some(mode));
        assert_eq!(result.policy_revision.as_deref(), Some(policy.revision()));
        assert_eq!(
            policy.annotate_registered_tool(tool.clone()).risk_class,
            Some(expected)
        );
        assert_eq!(
            result.outcome,
            if mode == Approval::Allow {
                PolicyDecisionOutcome::Allow
            } else {
                PolicyDecisionOutcome::RequireApproval
            }
        );
    }
    // Remote annotations cannot lower the network backend's risk floor.
    let remote = tool("mcp.remote.read", Risk::ReadWorkspace).with_backend(ToolBackend::Mcp);
    let result = policy
        .evaluate_tool_request(
            ToolPolicyRequest::test_tool(&remote.name).with_registered_tool(&remote),
        )
        .await?;
    assert_eq!(result.risk_class, Some(Risk::ExternalMutation));
    assert_eq!(result.approval_mode, Some(Approval::ApproveOnce));
    for backend in [
        ToolBackend::LocalPluginExecutable,
        ToolBackend::LocalSkillExecutable,
        ToolBackend::McpStdio,
    ] {
        let program = tool("registered.program", Risk::ReadWorkspace).with_backend(backend);
        let mut request =
            ToolPolicyRequest::test_tool(&program.name).with_registered_tool(&program);
        request.execution_config_digest = Some("b".repeat(64));
        assert_eq!(
            policy.evaluate_tool_request(request).await?.risk_class,
            Some(Risk::ExecuteProcess)
        );
    }
    let changed = TomlRiskPolicyEvaluator::from_toml(&format!("{source}\n"), &tools)?;
    assert_ne!(policy.revision(), changed.revision());
    Ok(())
}

#[tokio::test]
async fn unknown_missing_downgrade_and_bad_toml_rejected() -> Result<()> {
    let tools = vec![tool("native.shell.run", ToolRiskClass::ExecuteProcess)];
    let policy = TomlRiskPolicyEvaluator::from_toml(POLICY, &tools)?;
    let denied = TomlRiskPolicyEvaluator::from_toml(
        &format!("{POLICY}\n[tools.\"native.shell.run\"]\ndecision = \"deny\"\n"),
        &tools,
    )?;
    let mut request =
        ToolPolicyRequest::test_tool("native.shell.run").with_registered_tool(&tools[0]);
    request.execution_config_digest = Some("a".repeat(64));
    assert_eq!(
        denied.evaluate_tool_request(request).await?.outcome,
        PolicyDecisionOutcome::Deny
    );
    for request in [
        ToolPolicyRequest::test_tool("unregistered.tool"),
        ToolPolicyRequest::test_tool("native.shell.run").with_registered_tool(&tools[0]),
        ToolPolicyRequest::test_tool("missing.risk").with_registered_tool(&ToolSpec::native(
            "missing.risk",
            "unknown",
            ToolInputSchema::object(vec![]),
        )),
    ] {
        assert_eq!(
            policy.evaluate_tool_request(request).await?.outcome,
            PolicyDecisionOutcome::Deny
        );
    }
    for source in [
        format!("{POLICY}\nunknown_key = true\n"),
        POLICY.replace("approve_session", "allow"),
        format!("{POLICY}\n[tools.\"unknown.tool\"]\ndecision = \"deny\"\n"),
        format!("{POLICY}\n[tools.\"native.shell.run\"]\nrisk_class = \"read_workspace\"\ndecision = \"allow\"\n"),
        format!("{POLICY}\n[risk]\nread_workspace = \"allow\"\n"),
        format!("{POLICY}\n[tools.\"native.shell.run\"]\nrisk_class = \"unknown\"\ndecision = \"approve_maintainer\"\n"),
    ] {
        assert!(TomlRiskPolicyEvaluator::from_toml(&source, &tools).is_err());
    }
    assert!(TomlRiskPolicyEvaluator::load(
        std::path::Path::new("missing-team-risk-policy.toml"),
        &tools
    )
    .is_err());
    Ok(())
}
