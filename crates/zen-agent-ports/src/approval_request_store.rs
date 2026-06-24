use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ApprovalRequestId, ApprovalRequestRecord, McpApprovalBindingDigest,
    McpApprovalConsumeOutcome, RememberedApprovalDecision, SessionId, TaskId,
};

#[async_trait]
pub trait ApprovalRequestStorePort: Send + Sync {
    async fn create_approval_request(
        &self,
        approval: ApprovalRequestRecord,
    ) -> Result<ApprovalRequestRecord>;

    async fn get_approval_request(
        &self,
        approval_request_id: &ApprovalRequestId,
    ) -> Result<Option<ApprovalRequestRecord>>;

    async fn update_approval_request(
        &self,
        approval: ApprovalRequestRecord,
    ) -> Result<ApprovalRequestRecord>;

    async fn get_latest_approval_for_task(
        &self,
        task_id: &TaskId,
    ) -> Result<Option<ApprovalRequestRecord>>;

    async fn get_latest_approval_for_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<ApprovalRequestRecord>>;

    async fn remember_approval_decision(
        &self,
        decision: RememberedApprovalDecision,
    ) -> Result<RememberedApprovalDecision>;

    async fn find_remembered_approval_decision(
        &self,
        profile_id: &str,
        pattern_key: &str,
    ) -> Result<Vec<RememberedApprovalDecision>>;

    async fn list_remembered_approval_decisions(
        &self,
        profile_id: &str,
    ) -> Result<Vec<RememberedApprovalDecision>>;

    async fn revoke_remembered_approval_decision(
        &self,
        profile_id: &str,
        remembered_approval_id: &str,
    ) -> Result<bool>;

    /// Atomically consumes an approved, unexpired MCP mutation approval once.
    /// It accepts no bearer token or raw tool payload.
    async fn consume_mcp_approval_if_pending(
        &self,
        approval_request_id: &ApprovalRequestId,
        binding_digest: &McpApprovalBindingDigest,
        now: time::OffsetDateTime,
    ) -> Result<McpApprovalConsumeOutcome> {
        let _ = (approval_request_id, binding_digest, now);
        Err(anyhow::anyhow!(
            "MCP approval consumption is not supported by this approval store"
        ))
    }
}
