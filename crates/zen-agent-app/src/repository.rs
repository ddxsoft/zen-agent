//! Explicit owner configuration and immutable Session repository preparation.
use anyhow::{ensure, Result};
use std::sync::Arc;
use zen_agent_domain::*;
use zen_agent_ports::{
    RepositorySecretsPort, RepositoryStorePort, RepositoryTransferPort, SessionStorePort,
};

pub struct RepositoryService {
    pub(crate) store: Arc<dyn RepositoryStorePort>,
    pub(crate) sessions: Arc<dyn SessionStorePort>,
    pub(crate) secrets: Arc<dyn RepositorySecretsPort>,
    pub(crate) policy: zen_agent_adapters::RepositoryRemotePolicy,
    pub(crate) transfer: Option<Arc<dyn RepositoryTransferPort>>,
}
impl RepositoryService {
    pub fn new<S: RepositoryStorePort + SessionStorePort + 'static>(
        store: Arc<S>,
        secrets: Arc<dyn RepositorySecretsPort>,
        origins: Vec<RepositoryOrigin>,
    ) -> Result<Self> {
        Ok(Self {
            store: store.clone(),
            sessions: store,
            secrets,
            policy: zen_agent_adapters::RepositoryRemotePolicy::new(origins)?,
            transfer: None,
        })
    }
    pub fn with_transfer(mut self, transfer: Arc<dyn RepositoryTransferPort>) -> Self {
        self.transfer = Some(transfer);
        self
    }

    /// Single-control-plane startup only. Stop exact persisted jobs, retain any
    /// installed but uncommitted clone, and never adopt it as a new snapshot.
    pub async fn reconcile_preparations(&self, staging_root: &std::path::Path) -> Result<()> {
        let Some(transfer) = &self.transfer else {
            return Ok(());
        };
        for pending in self.store.pending_repository_preparations().await? {
            let retained = match self.sessions.get_session(&pending.session_id).await? {
                Some(session) => session
                    .authorization_root
                    .join("workspace/repo")
                    .symlink_metadata()
                    .is_ok(),
                None => true,
            };
            let cleaned = transfer
                .cleanup_job(&pending.job_id, staging_root)
                .await
                .is_ok();
            self.store
                .fail_repository_preparation(
                    &pending.owner_id,
                    &pending.session_id,
                    cleaned,
                    retained,
                )
                .await?;
        }
        Ok(())
    }

    /// Caller holds the Session preparation lock and has stopped its container.
    pub async fn prepare_repository(
        &self,
        actor: &ActorContext,
        id: &SessionId,
        staging_root: &std::path::Path,
        private_limit: u64,
    ) -> Result<()> {
        let session = self
            .sessions
            .get_session_for_owner(&actor.user_id(), id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))?;
        let preparation = self
            .store
            .begin_repository_preparation(&actor.user_id(), id, 100 * 1024 * 1024, private_limit)
            .await?;
        if matches!(preparation.state.as_str(), "Skipped" | "Ready") {
            return Ok(());
        }
        ensure!(
            preparation.state == "Fetching",
            "repository.preparation_needs_attention"
        );
        let binding = preparation
            .binding
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("repository.binding_changed"))?;
        let destination = session.authorization_root.join("workspace").join("repo");
        // A restart never overwrites an installed/possibly edited repository.
        if destination.symlink_metadata().is_ok()
            || staging_root
                .join(&preparation.job_id)
                .symlink_metadata()
                .is_ok()
        {
            let cleaned = if let Some(transfer) = &self.transfer {
                transfer
                    .cleanup_job(&preparation.job_id, staging_root)
                    .await
                    .is_ok()
            } else {
                false
            };
            self.store
                .fail_repository_preparation(
                    &actor.user_id(),
                    id,
                    cleaned,
                    destination.symlink_metadata().is_ok(),
                )
                .await?;
            anyhow::bail!("repository.preparation_needs_attention");
        }
        let operation = async {
            let credential = self
                .validate_binding(actor, binding, preparation.credential_version.unwrap())
                .await?;
            let token = self.secrets.get(&credential.secret_ref).await?;
            let transfer = self
                .transfer
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("repository.transfer_not_configured"))?;
            let cloned = transfer
                .clone_repository(&preparation, &token, staging_root)
                .await?;
            self.validate_binding(actor, binding, credential.credential_version)
                .await?;
            let expected_branch = format!("zen/{}/{}", actor.user_id().0, id.0);
            ensure!(
                cloned.size <= preparation.size
                    && cloned.snapshot.binding_id == binding.binding_id
                    && cloned.snapshot.binding_version == binding.binding_version
                    && cloned.snapshot.credential_version == credential.credential_version
                    && cloned.snapshot.head_branch == expected_branch
                    && valid_repository_sha(&cloned.snapshot.base_sha),
                "repository.invalid_clone_result"
            );
            let source = staging_root.join(&preparation.job_id).join("repository");
            let meta = std::fs::symlink_metadata(&source)?;
            ensure!(
                meta.is_dir() && !meta.file_type().is_symlink(),
                "repository.invalid_clone_result"
            );
            std::fs::rename(&source, &destination)?;
            self.sessions
                .freeze_session_repository(&actor.user_id(), id, &cloned.snapshot)
                .await?;
            self.store
                .finish_repository_preparation(&actor.user_id(), id, cloned.size)
                .await?;
            transfer
                .cleanup_job(&preparation.job_id, staging_root)
                .await?;
            Ok(())
        }
        .await;
        if operation.is_err() {
            let retained = destination.symlink_metadata().is_ok();
            let cleaned = if let Some(transfer) = &self.transfer {
                transfer
                    .cleanup_job(&preparation.job_id, staging_root)
                    .await
                    .is_ok()
            } else {
                true
            };
            self.store
                .fail_repository_preparation(&actor.user_id(), id, cleaned, retained)
                .await?;
        }
        operation
    }
    /// Offline operator entry only. The HTTP/Agent surface never accepts tokens.
    pub async fn put_credential(
        &self,
        owner: &UserId,
        project: Option<&ProjectId>,
        id: &str,
        token: &str,
    ) -> Result<RepositoryCredential> {
        ensure!(
            !id.is_empty()
                && id.len() <= 128
                && id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c)),
            "repository.invalid_credential_id"
        );
        ensure!(
            !token.is_empty() && token.len() <= 16 * 1024 && !token.chars().any(char::is_control),
            "repository.invalid_credential"
        );
        let old = self.store.repository_credential(id).await?;
        let reference = format!("zen-agent.repository.v1:{}", uuid::Uuid::new_v4());
        self.secrets.put(&reference, token).await?;
        match self
            .store
            .put_repository_credential(
                owner,
                project,
                id,
                &reference,
                old.as_ref().map(|v| v.credential_version),
            )
            .await
        {
            Ok(meta) => Ok(meta),
            Err(error) => {
                self.secrets.delete(&reference).await?;
                Err(error)
            }
        }
    }
    pub async fn revoke_credential(&self, id: &str) -> Result<RepositoryCredential> {
        self.store.revoke_repository_credential(id).await
    }
    pub async fn bind_repository(
        &self,
        actor: &ActorContext,
        workspace: &WorkspaceId,
        input: &RepositoryBindingInput,
    ) -> Result<RepositoryBinding> {
        let mut normalized = input.clone();
        normalized.remote_url = self.policy.validate(&input.remote_url)?.to_string();
        ensure!(
            valid_repository_ref(&input.default_ref),
            "repository.invalid_ref"
        );
        self.store
            .bind_repository(&actor.user_id(), workspace, &normalized)
            .await
    }
    pub async fn get_repository(
        &self,
        actor: &ActorContext,
        workspace: &WorkspaceId,
    ) -> Result<Option<RepositoryBinding>> {
        self.store
            .get_repository_binding(&actor.user_id(), workspace)
            .await
    }
    pub async fn unbind_repository(
        &self,
        actor: &ActorContext,
        workspace: &WorkspaceId,
        expected: u64,
    ) -> Result<()> {
        self.store
            .unbind_repository(&actor.user_id(), workspace, expected)
            .await
    }
    pub async fn validate_binding(
        &self,
        actor: &ActorContext,
        binding: &RepositoryBinding,
        credential_version: u64,
    ) -> Result<RepositoryCredential> {
        self.policy.validate(&binding.remote_url)?;
        self.store
            .validate_repository_binding(&actor.user_id(), binding, credential_version)
            .await
    }
    pub async fn repository_for_session(
        &self,
        actor: &ActorContext,
        id: &SessionId,
    ) -> Result<Option<RepositoryBinding>> {
        let session = self
            .sessions
            .get_session_for_owner(&actor.user_id(), id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))?;
        self.get_repository(actor, &WorkspaceId(session.workspace_id))
            .await
    }
}
