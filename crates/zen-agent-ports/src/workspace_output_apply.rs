use async_trait::async_trait;
use zen_agent_domain::{
    BrokeredOutputCandidateEvidence, BrokeredOutputPreview, BrokeredOutputStartupReconcileReport,
    BrokeredOutputStartupReconcileRequest, SandboxRuntimeError, WorkspaceOutputApplyResult,
    WorkspaceOutputApplyRuntimeRequest,
};

#[async_trait]
pub trait WorkspaceOutputApplyPort: Send + Sync {
    async fn preview(
        &self,
        candidate: &BrokeredOutputCandidateEvidence,
    ) -> Result<BrokeredOutputPreview, SandboxRuntimeError>;

    async fn apply_once(
        &self,
        request: WorkspaceOutputApplyRuntimeRequest,
    ) -> Result<WorkspaceOutputApplyResult, SandboxRuntimeError>;

    async fn discard(
        &self,
        candidate: &BrokeredOutputCandidateEvidence,
    ) -> Result<(), SandboxRuntimeError>;

    async fn reconcile_startup(
        &self,
        request: BrokeredOutputStartupReconcileRequest,
    ) -> Result<BrokeredOutputStartupReconcileReport, SandboxRuntimeError>;
}
