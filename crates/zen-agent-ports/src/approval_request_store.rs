use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ApprovalRequestId, ApprovalRequestRecord, SessionId, TaskId};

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
}
