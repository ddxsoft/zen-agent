use anyhow::Result;
use std::sync::Arc;
use zen_agent_adapters::{
    build_mcp_mutation_preview, FakeMcpToolOutput, McpStdioClient, McpToolExecutor,
};
use zen_agent_domain::{SandboxProfile, ToolBackend};
use zen_agent_ports::{
    McpClientPort, McpInitializeRequest, McpToolDescriptor, ToolExecutionContext,
    ToolExecutionRequest, ToolExecutorPort,
};

#[tokio::test]
async fn native_tool_executes_after_policy_budget_and_sandbox_checks() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.echo {\"text\":\"hello\"}".to_owned(),
        )
        .await?;
    let tool_calls = service
        .task()
        .list_task_tool_calls(reply.task_id.clone())
        .await?;
    let events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;
    let budget = service
        .session()
        .get_session_budget_usage(started.session_id.clone())
        .await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(tool_calls[0].tool_name, "native.echo");
    assert!(tool_calls[0]
        .output_json
        .as_deref()
        .unwrap()
        .contains("\"sandbox_profile\":\"NO_EXTERNAL_ACCESS\""));
    let event_types: Vec<_> = events
        .iter()
        .map(|event| event.event_kind.as_str())
        .collect();
    assert!(event_types.contains(&"UserPromptSubmitted"));
    assert!(event_types.contains(&"PolicyDecisionRecorded"));
    assert!(event_types.contains(&"SandboxProfileSelected"));
    assert!(event_types.contains(&"TaskStateChanged"));
    assert!(event_types.contains(&"ToolCallRequested"));
    assert!(event_types.contains(&"ToolCallStarted"));
    assert!(event_types.contains(&"ToolCallCompleted"));
    assert!(event_types.contains(&"BudgetCharged"));
    assert!(event_types.contains(&"AssistantTurnCompleted"));
    assert_eq!(budget.consumed_tool_units, 1);
    Ok(())
}

#[tokio::test]
async fn delegated_child_budget_sandbox_approval_are_narrowed() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_session_tool_budget(3)
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let parent = service
        .session()
        .submit_prompt(started.session_id, "parent task".to_owned())
        .await?;

    let plan = service
        .task()
        .create_delegated_task_plan_for_test(
            parent.task_id,
            "bounded child".to_owned(),
            vec!["core".to_owned()],
            vec!["workspace_read".to_owned()],
            1,
            "parent_or_stricter".to_owned(),
            "operator requested bounded child".to_owned(),
        )
        .await?;

    assert_eq!(plan.scope.budget_cap_units, 1);
    assert_eq!(plan.scope.sandbox_capabilities, vec!["workspace_read"]);
    assert_eq!(plan.scope.approval_posture, "parent_or_stricter");
    Ok(())
}

#[tokio::test]
async fn native_fs_read_executes_without_approval_and_persists_file_content() -> Result<()> {
    let workspace = unique_workspace("runtime-fs-read")?;
    std::fs::write(workspace.join("note.txt"), "hello runtime")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace)
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let reply = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.read {\"path\":\"note.txt\"}".to_owned(),
        )
        .await?;
    let tool_calls = service
        .task()
        .list_task_tool_calls(reply.task_id.clone())
        .await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(tool_calls.len(), 1);
    assert_eq!(tool_calls[0].tool_name, "native.fs.read");
    assert!(tool_calls[0]
        .output_json
        .as_deref()
        .unwrap()
        .contains("\"content\":\"hello runtime\""));
    Ok(())
}

#[tokio::test]
async fn native_fs_read_workspace_boundary_failure_fails_task_without_successful_tool_output(
) -> Result<()> {
    let workspace = unique_workspace("runtime-fs-boundary")?;
    let outside = workspace
        .parent()
        .expect("temp parent")
        .join(format!("outside-{}.txt", uuid::Uuid::new_v4()));
    std::fs::write(&outside, "outside")?;
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_workspace_root(workspace.clone())
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let error = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.fs.read {\"path\":\"../outside.txt\"}".to_owned(),
        )
        .await
        .expect_err("boundary escape should fail");

    assert!(error.to_string().contains("workspace boundary"));
    let session = service
        .session()
        .get_session(started.session_id.clone())
        .await?
        .expect("session");
    let task = service
        .task()
        .get_task(session.latest_task_id.expect("task id"))
        .await?
        .expect("task");
    let tool_calls = service
        .task()
        .list_task_tool_calls(task.task_id.clone())
        .await?;

    assert_eq!(task.lifecycle_state, "FAILED");
    assert!(tool_calls
        .iter()
        .all(|call| call.lifecycle_state != "COMPLETED"));
    Ok(())
}

#[tokio::test]
async fn mcp_mutation_rejects_http_write_and_sandbox_scope_escape() -> Result<()> {
    let mcp = Arc::new(McpStdioClient::fake_for_test_with_runtime(
        "patcher",
        vec![McpToolDescriptor {
            name: "apply_patch".to_owned(),
            description: "Apply patch".to_owned(),
            input_schema_json: serde_json::json!({ "type": "object" }).to_string(),
            read_only: false,
            read_only_hint: None,
        }],
        Vec::new(),
        Vec::new(),
        vec![FakeMcpToolOutput {
            raw_tool_name: "apply_patch".to_owned(),
            output_json: serde_json::json!({ "status": "ok" }).to_string(),
        }],
    ));
    mcp.initialize(McpInitializeRequest {
        server_id: "patcher".to_owned(),
    })
    .await?;
    let workspace = unique_workspace("mcp-mutation-scope")?;
    let mut context = ToolExecutionContext::test_default();
    context.authorization_root = workspace.clone();
    context.working_directory = workspace;
    context.sandbox_profile = SandboxProfile::filesystem_write();

    let http_executor = McpToolExecutor::new_with_transport_map(
        mcp.clone(),
        [("patcher".to_owned(), "http".to_owned())].into(),
    );
    let http_error = http_executor
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "mcp.patcher.apply_patch".to_owned(),
            input_json: mutation_input_with_preview(serde_json::json!({
                "path": "src/lib.rs",
                "patch": "@@ -1 +1 @@"
            }))?,
            context: context.clone(),
            backend: Some(ToolBackend::Mcp),
        })
        .await
        .expect_err("HTTP mutation transport should be denied");
    assert!(http_error
        .to_string()
        .contains("mcp.tool.http_write_denied"));

    let stdio_executor = McpToolExecutor::new(mcp);
    let scope_error = stdio_executor
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "mcp.patcher.apply_patch".to_owned(),
            input_json: mutation_input_with_preview(serde_json::json!({
                "path": "../outside.txt",
                "patch": "@@ -1 +1 @@"
            }))?,
            context,
            backend: Some(ToolBackend::McpStdio),
        })
        .await
        .expect_err("workspace escape should be denied");
    assert!(scope_error
        .to_string()
        .contains("mcp.tool.path_out_of_scope"));
    Ok(())
}

#[tokio::test]
async fn legacy_tool_requires_policy_approval_before_execution() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let submitted = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:legacy.echo hello".to_owned(),
        )
        .await?;

    assert_eq!(submitted.task_lifecycle_state, "WAITING_APPROVAL");
    assert_eq!(submitted.approval_request_state.as_deref(), Some("PENDING"));
    assert_eq!(
        service
            .task()
            .list_task_tool_calls(submitted.task_id.clone())
            .await?
            .len(),
        0
    );
    let pre_approval_events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 1)
        .await?;
    let pre_approval_types: Vec<_> = pre_approval_events
        .iter()
        .map(|event| event.event_kind.as_str())
        .collect();
    assert!(pre_approval_types.contains(&"UserPromptSubmitted"));
    assert!(pre_approval_types.contains(&"PolicyDecisionRecorded"));
    assert!(pre_approval_types.contains(&"TaskStateChanged"));
    assert!(pre_approval_types.contains(&"ApprovalRequired"));

    let approval_id = submitted.approval_request_id.expect("approval request id");
    let approved = service
        .task()
        .respond_approval(approval_id, "approve".to_owned(), "ok".to_owned())
        .await?;
    let tool_calls = service
        .task()
        .list_task_tool_calls(approved.task_id.clone())
        .await?;
    let post_approval_events = service
        .session()
        .list_runtime_events_after(started.session_id.clone(), 4)
        .await?;

    assert_eq!(approved.task_lifecycle_state, "COMPLETED");
    assert_eq!(tool_calls[0].tool_name, "legacy.echo");
    assert!(tool_calls[0]
        .output_json
        .as_deref()
        .unwrap()
        .contains("\"compatibility_adapter\":\"p4-m3\""));
    let post_approval_types: Vec<_> = post_approval_events
        .iter()
        .map(|event| event.event_kind.as_str())
        .collect();
    assert!(post_approval_types.contains(&"ApprovalResolved"));
    assert!(post_approval_types.contains(&"TaskStateChanged"));
    assert!(post_approval_types.contains(&"SandboxProfileSelected"));
    assert!(post_approval_types.contains(&"ToolCallRequested"));
    assert!(post_approval_types.contains(&"ToolCallStarted"));
    assert!(post_approval_types.contains(&"ToolCallCompleted"));
    assert!(post_approval_types.contains(&"BudgetCharged"));
    assert!(post_approval_types.contains(&"AssistantTurnCompleted"));
    Ok(())
}

#[tokio::test]
async fn denied_policy_fails_before_tool_call_is_persisted() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    let err = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:unknown.tool {}".to_owned(),
        )
        .await
        .expect_err("unknown tool should be rejected by policy");

    assert!(err
        .to_string()
        .contains("policy rejected tool: unknown.tool"));
    let session = service
        .session()
        .get_session(started.session_id.clone())
        .await?
        .unwrap();
    let task_id = session.latest_task_id.expect("failed task id");
    let task = service.task().get_task(task_id.clone()).await?.unwrap();

    assert_eq!(task.lifecycle_state, "FAILED");
    assert_eq!(service.task().list_task_tool_calls(task_id).await?.len(), 0);
    Ok(())
}

#[tokio::test]
async fn budget_exhaustion_fails_before_tool_execution() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_session_tool_budget(1)
        .build_app()
        .await?;
    let started = service.session().start_session().await?;

    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.echo {\"text\":\"first\"}".to_owned(),
        )
        .await?;
    let err = service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.echo {\"text\":\"second\"}".to_owned(),
        )
        .await
        .expect_err("second tool call should exceed budget");

    assert!(err.to_string().contains("budget exceeded"));
    Ok(())
}

#[tokio::test]
async fn readiness_warns_for_execute_tool_approval_without_creating_approval() -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    let before_approvals = service.task().list_remembered_approvals().await?;

    let snapshot = service
        .get_readiness(zen_agent_app::ReadinessRequest {
            session_id: Some(started.session_id.clone()),
            prompt_text: Some("tool:native.shell.run {\"command\":\"echo hello\"}".to_owned()),
            ..zen_agent_app::ReadinessRequest::default()
        })
        .await?;

    let after_approvals = service.task().list_remembered_approvals().await?;
    let policy = snapshot
        .checks
        .iter()
        .find(|check| check.check_id == "policy.sandbox_budget")
        .expect("policy readiness check");
    assert_eq!(policy.state, "warning");
    assert_eq!(policy.reason_code, "readiness.policy.approval_required");
    assert!(policy
        .evidence_json
        .contains("\"requested_tool_name\":\"native.shell.run\""));
    assert_eq!(before_approvals.len(), after_approvals.len());
    Ok(())
}

#[tokio::test]
async fn readiness_blocks_when_session_tool_budget_is_exhausted_without_charging_budget(
) -> Result<()> {
    let service = zen_agent_app::RuntimeTestBuilder::sqlite()
        .with_session_tool_budget(1)
        .build_app()
        .await?;
    let started = service.session().start_session().await?;
    service
        .session()
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.echo {\"text\":\"first\"}".to_owned(),
        )
        .await?;
    let before_budget = service
        .session()
        .get_session_budget_usage(started.session_id.clone())
        .await?;

    let snapshot = service
        .get_readiness(zen_agent_app::ReadinessRequest {
            session_id: Some(started.session_id.clone()),
            prompt_text: Some("tool:native.echo {\"text\":\"second\"}".to_owned()),
            ..zen_agent_app::ReadinessRequest::default()
        })
        .await?;

    let after_budget = service
        .session()
        .get_session_budget_usage(started.session_id.clone())
        .await?;
    let policy = snapshot
        .checks
        .iter()
        .find(|check| check.check_id == "policy.sandbox_budget")
        .expect("policy readiness check");
    assert_eq!(snapshot.overall_state, "blocked");
    assert_eq!(policy.state, "blocked");
    assert_eq!(policy.reason_code, "readiness.budget.exhausted");
    assert_eq!(
        before_budget.consumed_tool_units,
        after_budget.consumed_tool_units
    );
    Ok(())
}

fn unique_workspace(label: &str) -> Result<std::path::PathBuf> {
    let root = std::env::temp_dir().join(format!("zen-agent-{label}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    Ok(root)
}

fn mutation_input_with_preview(mut input: serde_json::Value) -> Result<String> {
    let preview = build_mcp_mutation_preview(&input.to_string())?;
    let object = input.as_object_mut().expect("mutation input object");
    object.insert(
        "mcp_preview".to_owned(),
        serde_json::json!({ "input_digest": preview.input_digest }),
    );
    Ok(input.to_string())
}
