use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ApprovalRequestId, ApprovalRequestRecord, ApprovalRequestState, RememberedApprovalDecision,
    SessionId, TaskId, ToolCallId, ToolCallLifecycleState, ToolCallRecord,
};
use zen_agent_ports::{
    ApprovalRequestStorePort, ApprovalResolutionAttempt, ToolCallStorePort, ToolExecutionContext,
    ToolExecutionRequest, ToolExecutionResult, ToolExecutorPort,
};

struct NoopToolApprovalPorts;

#[async_trait]
impl ToolCallStorePort for NoopToolApprovalPorts {
    async fn create_tool_call(&self, tool_call: ToolCallRecord) -> Result<ToolCallRecord> {
        Ok(tool_call)
    }

    async fn get_tool_call(&self, tool_call_id: &ToolCallId) -> Result<Option<ToolCallRecord>> {
        Ok(Some(make_tool_call(tool_call_id.clone())))
    }

    async fn update_tool_call(&self, tool_call: ToolCallRecord) -> Result<ToolCallRecord> {
        Ok(tool_call)
    }

    async fn list_task_tool_calls(&self, task_id: &TaskId) -> Result<Vec<ToolCallRecord>> {
        Ok(vec![make_tool_call(ToolCallId(Uuid::from_u128(
            task_id.0.as_u128() + 1,
        )))])
    }
}

#[async_trait]
impl ApprovalRequestStorePort for NoopToolApprovalPorts {
    async fn create_approval_request(
        &self,
        approval: ApprovalRequestRecord,
    ) -> Result<ApprovalRequestRecord> {
        Ok(approval)
    }

    async fn get_approval_request(
        &self,
        approval_request_id: &ApprovalRequestId,
    ) -> Result<Option<ApprovalRequestRecord>> {
        Ok(Some(make_approval_request(approval_request_id.clone())))
    }

    async fn update_approval_request(
        &self,
        approval: ApprovalRequestRecord,
    ) -> Result<ApprovalRequestRecord> {
        Ok(approval)
    }

    async fn list_expired_pending_approvals(
        &self,
        _now: OffsetDateTime,
        _limit: usize,
    ) -> Result<Vec<ApprovalRequestRecord>> {
        Ok(Vec::new())
    }

    async fn list_fail_closed_denied_approvals_needing_completion(
        &self,
        _limit: usize,
    ) -> Result<Vec<ApprovalRequestRecord>> {
        Ok(Vec::new())
    }

    async fn resolve_pending_approval(
        &self,
        approval_request_id: &ApprovalRequestId,
        decision: ApprovalRequestState,
        note: &str,
        now: OffsetDateTime,
    ) -> Result<ApprovalResolutionAttempt> {
        let mut approval = make_approval_request(approval_request_id.clone());
        approval.approval_state = decision;
        approval.resolution_note = Some(note.to_owned());
        approval.updated_at = now;
        approval.resolved_at = Some(now);
        Ok(ApprovalResolutionAttempt::Resolved(approval))
    }

    async fn get_latest_approval_for_task(
        &self,
        task_id: &TaskId,
    ) -> Result<Option<ApprovalRequestRecord>> {
        Ok(Some(ApprovalRequestRecord {
            task_id: task_id.clone(),
            ..make_approval_request(ApprovalRequestId(Uuid::from_u128(task_id.0.as_u128() + 3)))
        }))
    }

    async fn get_latest_approval_for_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<ApprovalRequestRecord>> {
        Ok(Some(ApprovalRequestRecord {
            session_id: session_id.clone(),
            ..make_approval_request(ApprovalRequestId(Uuid::from_u128(
                session_id.0.as_u128() + 2,
            )))
        }))
    }

    async fn remember_approval_decision(
        &self,
        decision: RememberedApprovalDecision,
    ) -> Result<RememberedApprovalDecision> {
        Ok(decision)
    }

    async fn find_remembered_approval_decision(
        &self,
        _profile_id: &str,
        _pattern_key: &str,
    ) -> Result<Vec<RememberedApprovalDecision>> {
        Ok(Vec::new())
    }

    async fn list_remembered_approval_decisions(
        &self,
        _profile_id: &str,
    ) -> Result<Vec<RememberedApprovalDecision>> {
        Ok(Vec::new())
    }

    async fn revoke_remembered_approval_decision(
        &self,
        _profile_id: &str,
        _remembered_approval_id: &str,
    ) -> Result<bool> {
        Ok(false)
    }
}

#[async_trait]
impl ToolExecutorPort for NoopToolApprovalPorts {
    async fn execute_tool(&self, request: ToolExecutionRequest) -> Result<ToolExecutionResult> {
        Ok(ToolExecutionResult::succeeded(format!(
            r#"{{"tool":"{}","input":{}}}"#,
            request.tool_name, request.input_json
        )))
    }
}

#[tokio::test]
async fn tool_and_approval_ports_smoke() -> Result<()> {
    let ports = NoopToolApprovalPorts;
    let task_id = TaskId(Uuid::nil());
    let tool_call_id = ToolCallId(Uuid::from_u128(11));
    let approval_request_id = ApprovalRequestId(Uuid::from_u128(13));
    let session_id = SessionId(Uuid::from_u128(7));

    let tool_call = ports
        .get_tool_call(&tool_call_id)
        .await?
        .expect("tool call should exist");
    let tool_calls = ports.list_task_tool_calls(&task_id).await?;
    let approval = ports
        .get_approval_request(&approval_request_id)
        .await?
        .expect("approval should exist");
    let task_approval = ports
        .get_latest_approval_for_task(&task_id)
        .await?
        .expect("task approval should exist");
    let latest_approval = ports
        .get_latest_approval_for_session(&session_id)
        .await?
        .expect("latest approval should exist");
    let execution = ports
        .execute_tool(ToolExecutionRequest {
            max_result_bytes: None,
            tool_name: "echo".to_owned(),
            input_json: r#"{"text":"hello"}"#.to_owned(),
            context: ToolExecutionContext::test_default(),
            backend: None,
        })
        .await?;

    assert_eq!(tool_call.tool_call_id, tool_call_id);
    assert_eq!(tool_calls.len(), 1);
    assert_eq!(
        tool_calls[0].lifecycle_state,
        ToolCallLifecycleState::Requested
    );
    assert_eq!(approval.approval_request_id, approval_request_id);
    assert_eq!(task_approval.task_id, task_id);
    assert_eq!(
        latest_approval.approval_state,
        ApprovalRequestState::Pending
    );
    assert!(execution.output_json.contains("\"tool\":\"echo\""));
    Ok(())
}

fn make_tool_call(tool_call_id: ToolCallId) -> ToolCallRecord {
    ToolCallRecord {
        tool_call_id,
        task_id: TaskId(Uuid::nil()),
        session_id: SessionId(Uuid::from_u128(7)),
        tool_name: "echo".to_owned(),
        input_json: r#"{"text":"hello"}"#.to_owned(),
        lifecycle_state: ToolCallLifecycleState::Requested,
        output_json: None,
        created_at: OffsetDateTime::UNIX_EPOCH,
        updated_at: OffsetDateTime::UNIX_EPOCH,
    }
}

fn make_approval_request(approval_request_id: ApprovalRequestId) -> ApprovalRequestRecord {
    ApprovalRequestRecord {
        approval_request_id,
        task_id: TaskId(Uuid::nil()),
        session_id: SessionId(Uuid::from_u128(7)),
        tool_call_id: String::new(),
        source: zen_agent_domain::ApprovalSource::ExistingClient,
        expires_at: None,
        requested_action: "deploy prod".to_owned(),
        reason: "needs operator approval".to_owned(),
        safety_context: None,
        approval_pattern_key: None,
        operator_explanation: None,
        approval_state: ApprovalRequestState::Pending,
        resolution_note: None,
        created_at: OffsetDateTime::UNIX_EPOCH,
        updated_at: OffsetDateTime::UNIX_EPOCH,
        resolved_at: None,
    }
}
