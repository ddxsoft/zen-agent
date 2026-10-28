use async_trait::async_trait;
use zen_agent_domain::{document_delivery::*, mobile_access::*, BrokeredOutputCandidateEvidence};

#[async_trait]
pub trait DocumentExportStorePort: Send + Sync {
    async fn find(
        &self,
        owner: &OwnerKey,
        client_export_id: &str,
    ) -> AccessResult<Option<DocumentExportRecord>>;
    async fn claim(
        &self,
        owner: &OwnerKey,
        output: &OutputRecord,
        command: &DocumentExportCommand,
        input: &DocumentEngineInput,
    ) -> AccessResult<DocumentExportClaim>;
    async fn get(&self, owner: &OwnerKey, id: &str) -> AccessResult<Option<DocumentExportRecord>>;
    async fn list(
        &self,
        owner: &OwnerKey,
        output_id: &str,
        page: &PageQuery,
    ) -> AccessResult<Page<DocumentExportView>>;
    async fn transition(
        &self,
        owner: &OwnerKey,
        id: &str,
        expected: u64,
        update: &DocumentExportUpdate,
    ) -> AccessResult<DocumentExportRecord>;
    async fn commit_ready(
        &self,
        owner: &OwnerKey,
        id: &str,
        expected: u64,
        bundle: &DocumentBundle,
    ) -> AccessResult<DocumentExportRecord>;
    async fn blob(
        &self,
        owner: &OwnerKey,
        id: &str,
        kind: DocumentBlobKind,
        page: u16,
    ) -> AccessResult<Vec<u8>>;
    async fn delete_terminal(&self, owner: &OwnerKey, id: &str) -> AccessResult<()>;
    async fn reconcile(&self, owner: &OwnerKey) -> AccessResult<usize>;
    async fn recovery_records(&self, owner: &OwnerKey) -> AccessResult<Vec<DocumentExportRecord>>;
    async fn interrupt_document_epoch(&self, owner: &OwnerKey) -> AccessResult<usize>;
}
#[async_trait]
pub trait DocumentEnginePort: Send + Sync {
    async fn cancel_pending(&self, _input: &DocumentEngineInput) -> AccessResult<()> {
        Ok(())
    }
    fn identity(&self) -> AccessResult<DocumentEngineIdentity>;
    async fn execute(
        &self,
        input: DocumentEngineInput,
        cancellation: tokio_util::sync::CancellationToken,
    ) -> AccessResult<DocumentEngineOutcome>;
}
#[async_trait]
pub trait DocumentBundleReadPort: Send + Sync {
    async fn read_sealed(
        &self,
        candidate: &BrokeredOutputCandidateEvidence,
        expected: &DocumentEngineInput,
    ) -> AccessResult<DocumentBundle>;
    async fn read_sealed_result(
        &self,
        candidate: &BrokeredOutputCandidateEvidence,
        expected: &DocumentEngineInput,
    ) -> AccessResult<DocumentSealedOutcome> {
        self.read_sealed(candidate, expected)
            .await
            .map(DocumentSealedOutcome::Completed)
    }
}

/// Server composition implements this with the original scoped handoff and coordinator.
/// It cannot accept authority, origin, executable or paths from the HTTP request.
#[async_trait]
pub trait DocumentExecutionPort: Send + Sync {
    async fn cancel_pending(&self, _input: &DocumentEngineInput) -> AccessResult<()> {
        Ok(())
    }
    fn identity(&self) -> AccessResult<DocumentEngineIdentity>;
    async fn execute(
        &self,
        input: DocumentEngineInput,
        cancellation: tokio_util::sync::CancellationToken,
    ) -> AccessResult<DocumentExecutionOutcome>;
    async fn discard(&self, candidate: &BrokeredOutputCandidateEvidence) -> AccessResult<()>;
}
#[derive(Debug)]
pub enum DocumentExecutionOutcome {
    AwaitingApproval(DocumentApproval),
    Candidate(BrokeredOutputCandidateEvidence),
    Stopped {
        execution_blocked: bool,
        cancelled: bool,
        error_code: String,
    },
}
