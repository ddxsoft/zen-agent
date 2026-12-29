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
async fn research_reuse_requires_the_current_policy_opt_in_and_web_approval() -> Result<()> {
    let web = tool("native.web.search", ToolRiskClass::ExternalMutation);
    let changed = tool("repository.publish_branch", ToolRiskClass::ExternalMutation);
    let tools = [
        web.clone(),
        changed.clone(),
        tool(
            "workspace.publish_document",
            ToolRiskClass::ExternalMutation,
        ),
    ];
    let standard = TomlRiskPolicyEvaluator::from_toml(POLICY, &tools)?;
    let enabled_source = format!("{POLICY}\n[web_research]\nallow_grants = true\n");
    let enabled = TomlRiskPolicyEvaluator::from_toml(&enabled_source, &tools)?;
    let denied = TomlRiskPolicyEvaluator::from_toml(
        &format!("{enabled_source}\n[tools.\"native.web.search\"]\ndecision = \"deny\"\n"),
        &tools,
    )?;
    let request =
        |tool: &ToolSpec| ToolPolicyRequest::test_tool(&tool.name).with_registered_tool(tool);
    let original = standard.evaluate_tool_request(request(&web)).await?;
    let reusable = enabled.evaluate_tool_request(request(&web)).await?;
    let denied_decision = denied.evaluate_tool_request(request(&web)).await?;
    let publishing = enabled.evaluate_tool_request(request(&changed)).await?;
    assert_eq!(standard.web_research_policy_revision(&original), None);
    assert_eq!(enabled.web_research_policy_revision(&original), None);
    assert_eq!(
        enabled.web_research_policy_revision(&reusable),
        Some(enabled.revision())
    );
    assert_eq!(denied.web_research_policy_revision(&denied_decision), None);
    assert_eq!(enabled.web_research_policy_revision(&publishing), None);
    Ok(())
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
    let policy = TomlRiskPolicyEvaluator::from_toml(POLICY, &tools)?;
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
    let changed = TomlRiskPolicyEvaluator::from_toml(&format!("{POLICY}\n"), &tools)?;
    assert_ne!(policy.revision(), changed.revision());
    Ok(())
}

#[tokio::test]
async fn unknown_missing_downgrade_and_bad_toml_rejected() -> Result<()> {
    let tools = vec![
        tool("native.shell.run", ToolRiskClass::ExecuteProcess),
        tool("workspace.publish_document", ToolRiskClass::ExternalMutation),
    ];
    assert!(TomlRiskPolicyEvaluator::from_toml(POLICY, &tools[..1])
        .unwrap_err()
        .to_string()
        .contains("policy.override_unknown_tool: workspace.publish_document"));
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

#[tokio::test]
async fn fixed_program_is_denied_in_team_risk_policy() -> Result<()> {
    let tools = vec![
        tool("native.shell.run", ToolRiskClass::ExecuteProcess),
        tool(
            "workspace.publish_document",
            ToolRiskClass::ExternalMutation,
        ),
        tool("native.program.run", ToolRiskClass::ExecuteProcess),
    ];
    let policy = TomlRiskPolicyEvaluator::from_toml(POLICY, &tools)?;
    let mut req = ToolPolicyRequest::test_tool("native.program.run")
        .with_registered_tool(&tools[2]);
    req.execution_config_digest = Some("a".repeat(64));
    let decision = policy.evaluate_tool_request(req).await?;
    assert_eq!(decision.outcome, PolicyDecisionOutcome::Deny);
    assert_eq!(decision.reason, "program.team_edition_denied");
    Ok(())
}

#[tokio::test]
async fn shell_output_read_is_denied_in_team_risk_policy() -> Result<()> {
    let tools = vec![
        tool("native.shell.output_read", ToolRiskClass::ReadWorkspace),
        tool(
            "workspace.publish_document",
            ToolRiskClass::ExternalMutation,
        ),
    ];
    let policy = TomlRiskPolicyEvaluator::from_toml(POLICY, &tools)?;
    let req = ToolPolicyRequest::test_tool("native.shell.output_read")
        .with_registered_tool(&tools[0]);
    let decision = policy.evaluate_tool_request(req).await?;
    assert_eq!(decision.outcome, PolicyDecisionOutcome::Deny);
    assert_eq!(decision.reason, "program.team_edition_denied");
    Ok(())
}
