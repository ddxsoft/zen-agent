use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ProjectId, RepositoryBinding, RepositoryBindingInput, RepositoryCredential, UserId, WorkspaceId,
};

#[async_trait]
pub trait RepositoryStorePort: Send + Sync {
    /// Exact persisted, potentially active jobs for trusted revocation only.
    async fn repository_jobs_for_session(&self, _owner: &zen_agent_domain::UserId,
        _session: &zen_agent_domain::SessionId) -> Result<Vec<String>> {
        anyhow::bail!("repository.governance_unavailable")
    }
    async fn begin_repository_candidate(
        &self,
        owner: &UserId,
        session: &zen_agent_domain::SessionId,
        commit_sha: &str,
        reserve_bytes: u64,
        private_limit: u64,
        now: i64,
    ) -> Result<zen_agent_domain::RepositoryCandidateRecord>;
    async fn finish_repository_candidate(
        &self,
        candidate: &zen_agent_domain::RepositoryPublishCandidate,
    ) -> Result<()>;
    async fn repository_candidate(
        &self,
        owner: &UserId,
        candidate_id: &str,
    ) -> Result<Option<zen_agent_domain::RepositoryCandidateRecord>>;
    /// Only a durable intent from the successful M0 Once consumer can be claimed.
    async fn claim_repository_publish(
        &self,
        owner: &UserId,
        candidate_id: &str,
        now: i64,
    ) -> Result<zen_agent_domain::RepositoryCandidateRecord>;
    async fn settle_repository_candidate(
        &self,
        owner: &UserId,
        candidate_id: &str,
        state: &str,
        cleanup_proven: bool,
        actual_bytes: u64,
    ) -> Result<()>;
    async fn pending_repository_candidates(
        &self,
        now: i64,
        after: &str,
    ) -> Result<Vec<zen_agent_domain::RepositoryCandidateRecord>>;
    /// Freezes either no-repository or the exact binding/credential version.
    /// Fetching/uncertain jobs retain quota and one of the two transfer slots.
    async fn begin_repository_preparation(
        &self,
        owner: &UserId,
        session: &zen_agent_domain::SessionId,
        reserve_bytes: u64,
        private_limit: u64,
    ) -> Result<zen_agent_domain::RepositoryPreparation>;
    async fn finish_repository_preparation(
        &self,
        owner: &UserId,
        session: &zen_agent_domain::SessionId,
        actual_bytes: u64,
    ) -> Result<()>;
    async fn fail_repository_preparation(
        &self,
        owner: &UserId,
        session: &zen_agent_domain::SessionId,
        cleanup_proven: bool,
        preserve_bytes: bool,
    ) -> Result<()>;
    async fn pending_repository_preparations(
        &self,
        after: &str,
    ) -> Result<Vec<zen_agent_domain::RepositoryPreparation>>;
    async fn repository_credential(&self, id: &str) -> Result<Option<RepositoryCredential>>;
    /// Registers an existing enabled owner/project; never reassigns a credential ID.
    async fn put_repository_credential(
        &self,
        owner: &UserId,
        project: Option<&ProjectId>,
        id: &str,
        secret_ref: &str,
        expected_version: Option<u64>,
    ) -> Result<RepositoryCredential>;
    async fn revoke_repository_credential(&self, id: &str) -> Result<RepositoryCredential>;
    async fn get_repository_binding(
        &self,
        owner: &UserId,
        workspace: &WorkspaceId,
    ) -> Result<Option<RepositoryBinding>>;
    /// CAS includes tombstones; unbind/rebind cannot revive an old version.
    async fn bind_repository(
        &self,
        owner: &UserId,
        workspace: &WorkspaceId,
        input: &RepositoryBindingInput,
    ) -> Result<RepositoryBinding>;
    async fn unbind_repository(
        &self,
        owner: &UserId,
        workspace: &WorkspaceId,
        expected_version: u64,
    ) -> Result<()>;
    async fn validate_repository_binding(
        &self,
        owner: &UserId,
        binding: &RepositoryBinding,
        credential_version: u64,
    ) -> Result<RepositoryCredential>;
}

/// The worker gets a clean job directory, never Session .git/config/hooks.
/// Failed/cancelled jobs are reconciled by their persisted job identity.
#[async_trait]
pub trait RepositoryTransferPort: Send + Sync {
    async fn verify_candidate(
        &self,
        _candidate: &zen_agent_domain::RepositoryPublishCandidate,
        _token: &str,
        _bundle: &[u8],
        _staging: &std::path::Path,
    ) -> Result<zen_agent_domain::RepositoryCandidateVerification> {
        anyhow::bail!("repository.publish_worker_unavailable")
    }
    async fn publish_candidate(
        &self,
        _candidate: &zen_agent_domain::RepositoryPublishCandidate,
        _token: &str,
        _bundle: &[u8],
        _staging: &std::path::Path,
    ) -> Result<zen_agent_domain::RepositoryPublishOutcome> {
        anyhow::bail!("repository.publish_worker_unavailable")
    }
    /// Read-only reconciliation; it must never retry a push.
    async fn probe_candidate(
        &self,
        _candidate: &zen_agent_domain::RepositoryPublishCandidate,
        _token: &str,
        _staging: &std::path::Path,
    ) -> Result<Option<String>> {
        anyhow::bail!("repository.publish_worker_unavailable")
    }
    async fn clone_repository(
        &self,
        preparation: &zen_agent_domain::RepositoryPreparation,
        token: &str,
        staging_root: &std::path::Path,
    ) -> Result<zen_agent_domain::RepositoryCloneOutput>;
    async fn cleanup_job(&self, job_id: &str, staging_root: &std::path::Path) -> Result<()>;
}

/// Secret bytes never enter ordinary metadata, URLs, argv or Session mounts.
#[async_trait]
pub trait RepositorySecretsPort: Send + Sync {
    async fn put(&self, reference: &str, value: &str) -> Result<()>;
    async fn get(&self, reference: &str) -> Result<String>;
    async fn delete(&self, reference: &str) -> Result<()>;
}
