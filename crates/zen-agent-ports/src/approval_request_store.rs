use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ApprovalRequestId, ApprovalRequestRecord, ApprovalRequestState, McpApprovalBindingDigest,
    McpApprovalConsumeOutcome, RememberedApprovalDecision, SessionId, TaskId,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalResolutionAttempt {
    Resolved(ApprovalRequestRecord),
    AlreadyResolved(ApprovalRequestRecord),
    ExpiredPending(ApprovalRequestRecord),
}

/// Read-only view over legacy `approval_requests` history. It intentionally
/// exposes no create/update/resolve/remember/consume path, so production
/// composition can surface historical approvals without re-opening the retired
/// legacy authorization port.
#[async_trait]
pub trait LegacyApprovalHistoryReader: Send + Sync {
    async fn get_approval_request(
        &self,
        approval_request_id: &ApprovalRequestId,
    ) -> Result<Option<ApprovalRequestRecord>>;

    async fn get_latest_approval_for_task(
        &self,
        task_id: &TaskId,
    ) -> Result<Option<ApprovalRequestRecord>>;

    async fn get_latest_approval_for_session(
        &self,
        session_id: &SessionId,
    ) -> Result<Option<ApprovalRequestRecord>>;

    async fn list_remembered_approval_decisions(
        &self,
        profile_id: &str,
    ) -> Result<Vec<RememberedApprovalDecision>>;

    async fn list_fail_closed_denied_approvals_needing_completion(
        &self,
        limit: usize,
    ) -> Result<Vec<ApprovalRequestRecord>>;

    async fn list_legacy_inactive_denied_approvals_needing_completion(
        &self,
        limit: usize,
    ) -> Result<Vec<ApprovalRequestRecord>>;
}

/// Explicit revoker for legacy remembered approval decisions. Kept separate
/// from the read-only history reader so revocation is epoch-aware and auditable.
#[async_trait]
pub trait RememberedApprovalRevokerPort: Send + Sync {
    async fn revoke_remembered_approval_decision(
        &self,
        profile_id: &str,
        remembered_approval_id: &str,
    ) -> Result<bool>;
}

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

    async fn list_expired_pending_approvals(
        &self,
        now: time::OffsetDateTime,
        limit: usize,
    ) -> Result<Vec<ApprovalRequestRecord>>;

    async fn list_fail_closed_denied_approvals_needing_completion(
        &self,
        limit: usize,
    ) -> Result<Vec<ApprovalRequestRecord>>;

    /// Legacy approvals deauthorized by the v0.20 migration
    /// (`resolution_note = v0200_legacy_inactive`) whose task is still waiting.
    /// This is a read of already-denied rows, so it is not epoch-gated; the only
    /// effect is task reconciliation, which never rewrites the approval.
    async fn list_legacy_inactive_denied_approvals_needing_completion(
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
        now: time::OffsetDateTime,
    ) -> Result<ApprovalResolutionAttempt>;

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
