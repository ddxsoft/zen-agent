//! Ports consumed by generic mobile access use cases.
use crate::ToolExecutionResult;
use async_trait::async_trait;
use serde_json::Value;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::mobile_access::*;

#[async_trait]
pub trait IdentityVerifierPort: Send + Sync {
    async fn verify_bearer(&self, bearer: &str) -> AccessResult<AuthenticatedPrincipal>;
}
#[async_trait]
pub trait OwnerStatusPort: Send + Sync {
    async fn is_enabled(&self, owner: &OwnerKey) -> AccessResult<bool>;
}
pub trait BindingRegistryPort: Send + Sync {
    fn schemas(&self, id: &str) -> AccessResult<(Value, Value)>;
    fn get(&self, id: &str) -> AccessResult<Option<ToolBinding>>;
    fn list(&self) -> AccessResult<Vec<ToolBinding>>;
}
pub trait ResultAdmissionPort: Send + Sync {
    fn admit(
        &self,
        binding: &ToolBinding,
        arguments: &Value,
        executed: &ToolExecutionResult,
    ) -> AccessResult<VerifiedToolResult>;
    fn validate_input(&self, binding: &ToolBinding, arguments: &Value) -> AccessResult<()>;
}
#[async_trait]
pub trait ReadonlyToolDispatchPort: Send + Sync {
    async fn execute(
        &self,
        binding: &ToolBinding,
        arguments: Value,
        ingress: TrustedReadonlyIngress,
    ) -> AccessResult<ToolExecutionResult>;
}
#[async_trait]
pub trait AccessStorePort: Send + Sync {
    async fn list_history_records(
        &self,
        owner: &OwnerKey,
        session_id: &str,
        query: &PageQuery,
    ) -> AccessResult<Page<StoredMessageRecord>>;

    async fn commit_receipt(
        &self,
        owner: &OwnerKey,
        binding: &ToolBinding,
        request_id: &str,
        input_digest: &str,
        result: &VerifiedToolResult,
    ) -> AccessResult<Receipt>;
    async fn get_receipt(
        &self,
        owner: &OwnerKey,
        id: &str,
        now: OffsetDateTime,
    ) -> AccessResult<Option<Receipt>>;
    async fn find_receipt(
        &self,
        owner: &OwnerKey,
        binding_id: &str,
        request_id: &str,
        input_digest: &str,
        now: OffsetDateTime,
    ) -> AccessResult<Option<Receipt>>;
    async fn save_artifact(
        &self,
        owner: &OwnerKey,
        result_id: &str,
        title: Option<&str>,
        now: OffsetDateTime,
    ) -> AccessResult<ArtifactSaveOutcome>;
    async fn get_artifact(&self, owner: &OwnerKey, id: &str) -> AccessResult<Option<Artifact>>;
    async fn list_artifacts(
        &self,
        owner: &OwnerKey,
        query: &PageQuery,
    ) -> AccessResult<Page<Artifact>>;
    async fn bind_session(
        &self,
        owner: &OwnerKey,
        session_id: &str,
        title: Option<&str>,
    ) -> AccessResult<OwnedSession>;
    async fn get_owned_session(
        &self,
        owner: &OwnerKey,
        session_id: &str,
    ) -> AccessResult<Option<OwnedSession>>;
    async fn list_owned_sessions(
        &self,
        owner: &OwnerKey,
        query: &PageQuery,
    ) -> AccessResult<Page<OwnedSession>>;
    async fn claim_message(
        &self,
        owner: &OwnerKey,
        session_id: &str,
        command: &MessageCommand,
        input_digest: &str,
        turn_id: &str,
    ) -> AccessResult<AdmissionClaim>;
    async fn get_admission(
        &self,
        owner: &OwnerKey,
        session_id: &str,
        turn_id: &str,
    ) -> AccessResult<Option<MessageAdmission>>;
    async fn list_admissions(
        &self,
        owner: &OwnerKey,
        session_id: &str,
        query: &PageQuery,
    ) -> AccessResult<Page<MessageAdmission>>;
    async fn compare_and_set_turn(
        &self,
        owner: &OwnerKey,
        turn_id: &str,
        expected_revision: u64,
        update: &TurnUpdate,
    ) -> AccessResult<MessageAdmission>;
    async fn recover_unfinished(
        &self,
        owner: &OwnerKey,
        previous_epoch: Uuid,
        now: OffsetDateTime,
    ) -> AccessResult<usize>;
    async fn confirm_stopped(
        &self,
        owner: &OwnerKey,
        turn_id: &str,
        reason: &str,
    ) -> AccessResult<MessageAdmission>;
    async fn cleanup_expired(
        &self,
        owner: &OwnerKey,
        now: OffsetDateTime,
        limit: usize,
    ) -> AccessResult<usize>;
}

/// Read-only bridge for retained data. The old OIDC tuple is never a credential here.
#[derive(Clone, Copy)]
pub enum TeamStoredResourceKind {
    Artifact,
    Output,
    DocumentExport,
}
pub struct TeamStoredResource {
    pub session_id: Option<zen_agent_domain::SessionId>,
    pub payload: Value,
}
#[async_trait]
pub trait TeamAccessStorePort: Send + Sync {
    async fn team_resource(
        &self,
        owner: &zen_agent_domain::UserId,
        kind: TeamStoredResourceKind,
        id: &str,
    ) -> AccessResult<Option<TeamStoredResource>>;
    async fn team_document_blob(
        &self,
        owner: &zen_agent_domain::UserId,
        id: &str,
        kind: zen_agent_domain::document_delivery::DocumentBlobKind,
        page: u16,
    ) -> AccessResult<Vec<u8>>;
}
