use zen_agent_adapters::{NativeToolExecutor, StaticPersonalPolicyEvaluator};
use zen_agent_domain::{
    PolicyDecisionOutcome, SandboxProfile, ToolBackend, ToolPolicyRequest,
};
use zen_agent_ports::{
    PolicyEvaluatorPort, ToolExecutionContext, ToolExecutionRequest, ToolExecutorPort,
};

#[tokio::test]
async fn workspace_shell_label_does_not_prevent_sibling_write_yet() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    let outside = temp.path().join("outside.txt");
    std::fs::create_dir_all(&root)?;

    let path = outside.to_string_lossy();
    let command = if cfg!(windows) {
        let quoted = path.replace('\'', "''");
        format!("Set-Content -LiteralPath '{quoted}' -Value m0")
    } else {
        let quoted = path.replace('\'', "'\"'\"'");
        format!("printf m0 > '{quoted}'")
    };

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            tool_name: "native.shell.run".to_owned(),
            input_json: serde_json::json!({"command": command}).to_string(),
            context: ToolExecutionContext {
                workspace_id: "m0".to_owned(),
                session_id: "m0-session".to_owned(),
                task_id: "m0-task".to_owned(),
                authorization_root: root.clone(),
                working_directory: root,
                sandbox_profile: SandboxProfile::workspace_shell(),
            },
            backend: Some(ToolBackend::NativeBuiltin),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["exit_code"], 0);
    assert!(output["elapsed_ms"].as_u64().is_some());
    assert!(
        outside.is_file(),
        "characterization only: WORKSPACE_SHELL is still a capability label and host writes can escape the authorization root"
    );
    Ok(())
}

#[tokio::test]
async fn policy_only_four_effect_corpus_requires_four_approval_decisions() -> anyhow::Result<()> {
    let evaluator = StaticPersonalPolicyEvaluator::for_p4_m4();
    let tools = [
        "native.fs.write",
        "native.fs.write",
        "native.shell.run",
        "native.shell.run",
    ];
    let mut approval_count = 0;
    for (index, tool) in tools.into_iter().enumerate() {
        let request = ToolPolicyRequest::for_tool(
            "m0-workspace",
            "m0-session",
            &format!("m0-task-{index}"),
            tool,
            1,
        );
        let decision = evaluator.evaluate_tool_request(request).await?;
        if decision.outcome == PolicyDecisionOutcome::RequireApproval {
            approval_count += 1;
        }
    }
    assert_eq!(
        approval_count, 4,
        "policy-only characterization excludes remembered-grant matching"
    );
    Ok(())
}
