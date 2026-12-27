use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ToolBackend, ToolOutputCompactionEvidence, ToolOutputCompactionRule};
use zen_agent_ports::ToolOutputCompactorPort;

#[test]
fn tool_execution_context_carries_authorization_root_and_working_directory() {
    let context = zen_agent_ports::ToolExecutionContext::test_default();

    assert_eq!(context.workspace_id, "default");
    assert!(context.authorization_root.ends_with("workspace-root"));
    assert_eq!(context.working_directory, context.authorization_root);
}

#[test]
fn tool_execution_request_can_carry_resolved_backend() {
    let request = zen_agent_ports::ToolExecutionRequest {
        max_result_bytes: None,
        tool_name: "native.echo".to_owned(),
        input_json: "{}".to_owned(),
        context: zen_agent_ports::ToolExecutionContext::test_default(),
        backend: Some(ToolBackend::NativeBuiltin),
    };

    assert_eq!(request.backend, Some(ToolBackend::NativeBuiltin));
}

#[tokio::test]
async fn tool_output_compactor_port_returns_compacted_output_and_evidence() -> Result<()> {
    let compactor = NoopToolOutputCompactor;
    let result = compactor
        .compact_tool_output(zen_agent_ports::ToolOutputCompactionRequest {
            workspace_id: "default".to_owned(),
            session_id: "session-1".to_owned(),
            task_id: "task-1".to_owned(),
            tool_call_id: "tool-call-1".to_owned(),
            tool_name: "native.echo".to_owned(),
            original_output_json: "{}".to_owned(),
            reduction_policy: zen_agent_domain::ContextReductionPolicy::default(),
        })
        .await?;

    assert_eq!(result.compacted_output_json, "{}");
    assert_eq!(result.evidence.rule, ToolOutputCompactionRule::None);
    Ok(())
}

struct NoopToolOutputCompactor;

#[async_trait]
impl zen_agent_ports::ToolOutputCompactorPort for NoopToolOutputCompactor {
    async fn compact_tool_output(
        &self,
        request: zen_agent_ports::ToolOutputCompactionRequest,
    ) -> Result<zen_agent_ports::ToolOutputCompactionResult> {
        Ok(zen_agent_ports::ToolOutputCompactionResult {
            compacted_output_json: request.original_output_json,
            evidence: ToolOutputCompactionEvidence::new(
                "tool-call-1",
                &request.tool_name,
                ToolOutputCompactionRule::None,
                2,
                2,
                None,
            )?,
        })
    }
}
