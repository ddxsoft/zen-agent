use anyhow::Result;
use serde_json::{json, Value};
use std::sync::Arc;
use zen_agent_adapters::{normalize_mcp_catalog, McpCatalogInput, StaticToolRegistry};
use zen_agent_app::RuntimeTestBuilder;
use zen_agent_domain::mobile_access::*;
use zen_agent_ports::{mobile_access::*, *};
#[derive(Clone)]
struct Registry(ToolBinding);
impl BindingRegistryPort for Registry {
    fn schemas(&self, _: &str) -> AccessResult<(Value, Value)> {
        Err(AccessError::unavailable())
    }

    fn get(&self, id: &str) -> AccessResult<Option<ToolBinding>> {
        Ok((id == self.0.id).then(|| self.0.clone()))
    }
    fn list(&self) -> AccessResult<Vec<ToolBinding>> {
        Ok(vec![self.0.clone()])
    }
}
struct Reject;
impl ResultAdmissionPort for Reject {
    fn validate_input(&self, _: &ToolBinding, _: &Value) -> AccessResult<()> {
        Ok(())
    }
    fn admit(
        &self,
        _: &ToolBinding,
        _: &Value,
        _: &ToolExecutionResult,
    ) -> AccessResult<VerifiedToolResult> {
        Err(AccessError::invalid_result())
    }
}
#[derive(Clone)]
struct BadResult;
#[async_trait::async_trait]
impl ToolExecutorPort for BadResult {
    async fn execute_tool(&self, _: ToolExecutionRequest) -> Result<ToolExecutionResult> {
        Ok(ToolExecutionResult::succeeded(
            "{\"untrusted\":\"DO_NOT_ACCEPT\"}",
        ))
    }
}
#[tokio::test]
async fn configured_admission_marks_actual_agent_tool_call_failed() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let binding: ToolBinding = serde_json::from_value(
        json!({"id":"echo","revision":"v1","server_id":"fixture","raw_tool_name":"echo","input_schema":{"path":"x","pointer":"","sha256":"0".repeat(64)},"output_schema":{"path":"x","pointer":"","sha256":"0".repeat(64)},"content_kind":"echo","request_id_pointer":"/request_id","version_assertions":[],"max_mcp_result_bytes":24576,"max_executor_bytes":65536}),
    )?;
    let source = normalize_mcp_catalog(McpCatalogInput {
        server_id: "fixture".into(),
        display_name: "fixture".into(),
        transport: "http".into(),
        enabled: true,
        connection_state: "ready".into(),
        trust_state: Some("trusted".into()),
        credential_refs: vec![],
        tools: vec![McpToolDescriptor {
            name: "echo".into(),
            description: "echo".into(),
            input_schema_json: "{\"type\":\"object\"}".into(),
            read_only: true,
            read_only_hint: None,
        }],
        resources: vec![],
    })?
    .source;
    let app = RuntimeTestBuilder::sqlite()
        .with_workspace_root(dir.path().into())
        .with_result_admission(Arc::new(Registry(binding)), Arc::new(Reject))
        .build_app_with_tooling_for_test(
            StaticToolRegistry::for_v0_6_2_m2_with_mcp_sources(vec![source]),
            BadResult,
            zen_agent_adapters::StubChatModel,
        )
        .await?;
    let session = app.session().start_session().await?;
    let error = app
        .session()
        .submit_prompt(
            session.session_id,
            "tool:mcp.fixture.echo {\"request_id\":\"r1\"}".into(),
        )
        .await
        .expect_err("invalid authoritative result must fail the foreground call");
    assert_eq!(error.to_string(), "authoritative tool result rejected");
    let tasks = app.task().list_tasks().await?;
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].lifecycle_state, "FAILED");
    let calls = app
        .task()
        .list_task_tool_calls(tasks[0].task_id.clone())
        .await?;
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].lifecycle_state, "FAILED");
    let output = calls[0].output_json.as_deref().unwrap();
    let evidence: Value = serde_json::from_str(output)?;
    assert_eq!(evidence["contract_kind"], "tool_failed");
    assert_eq!(evidence["error"], "authoritative tool result rejected");
    assert!(!output.contains("DO_NOT_ACCEPT"));
    Ok(())
}
