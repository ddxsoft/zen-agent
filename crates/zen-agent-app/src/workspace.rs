//! Trusted team workspace/session creation. Transport authentication is composed in T3.
use anyhow::{ensure, Result};
use std::{
    path::{Component, Path, PathBuf},
    sync::Arc,
};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ActorContext, SessionId, SessionLifecycleState, SessionRecord, Workspace, WorkspaceId,
};

#[derive(Clone)]
pub struct WorkspaceService {
    store: zen_agent_ports::TeamWorkspaceStoreBundle,
    data_root: PathBuf,
    file_limits: zen_agent_domain::WorkspaceFileLimits,
    session_containers: Option<Arc<dyn zen_agent_ports::SessionContainerPort>>,
    repositories: Option<Arc<crate::repository::RepositoryService>>,
}
mod command;
#[path = "workspace_delivery.rs"]
mod delivery;
#[path = "team_governance.rs"]
mod governance;
#[path = "repository_publish.rs"]
mod repository_publish;
mod session;
mod storage;

impl WorkspaceService {
    pub fn file_limits(&self) -> zen_agent_domain::WorkspaceFileLimits {
        self.file_limits
    }
    pub(crate) async fn append_audit_event(
        &self,
        event: &zen_agent_domain::TeamAuditEvent,
    ) -> Result<()> {
        self.store.audit.append_detached(event).await
    }
}

impl WorkspaceService {
    async fn check_file_workspace(&self, actor: &ActorContext, id: &WorkspaceId) -> Result<()> {
        self.check_actor(actor).await?;
        let workspace = self
            .store
            .workspaces
            .get_workspace(&actor.user_id(), id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))?;
        ensure!(!workspace.archived, "workspace.not_found");
        if let Some(project) = workspace.project_id {
            ensure!(
                self.store
                    .identities
                    .get_project(&project)
                    .await?
                    .is_some_and(|p| p.enabled)
                    && self
                        .store
                        .identities
                        .project_role(&project, &actor.user_id())
                        .await?
                        .is_some(),
                "workspace.not_found"
            );
        }
        Ok(())
    }

    pub async fn upload_file(
        &self,
        actor: &ActorContext,
        workspace: &WorkspaceId,
        logical_path: &str,
        expected: Option<u64>,
        bytes: &[u8],
    ) -> Result<zen_agent_domain::WorkspaceFileVersion> {
        self.upload_file_stream(
            actor,
            workspace,
            logical_path,
            expected,
            bytes.len() as u64,
            bytes,
        )
        .await
    }

    pub async fn upload_file_stream<R: tokio::io::AsyncRead + Unpin + Send>(
        &self,
        actor: &ActorContext,
        workspace: &WorkspaceId,
        logical_path: &str,
        expected: Option<u64>,
        size: u64,
        reader: R,
    ) -> Result<zen_agent_domain::WorkspaceFileVersion> {
        let mut event = zen_agent_domain::TeamAuditEvent::new(Some(actor), "file.upload")?;
        event.workspace_id = Some(workspace.0.clone());
        crate::team_audit::observe(
            self.store.audit.as_ref(),
            event,
            Box::pin(async {
                self.check_file_workspace(actor, workspace).await?;
                ensure!(
                    !logical_path.is_empty()
                        && logical_path.len() <= 1024
                        && !logical_path.contains(['\\', ':'])
                        && !logical_path.chars().any(char::is_control)
                        && logical_path
                            .split('/')
                            .all(|s| !s.is_empty() && s != "." && s != ".."),
                    "workspace.invalid_logical_path"
                );
                let storage = zen_agent_adapters::workspace_storage::WorkspaceFileStorage::new(
                    &self.data_root.join("file-bytes"),
                )?;
                let reservation = self
                    .store
                    .workspace_files
                    .reserve_file_bytes(&actor.user_id(), workspace, size, self.file_limits)
                    .await?;
                let blob_id = Uuid::new_v4().to_string();
                let result = async {
                    let sha256 = storage.write_stream(&blob_id, size, reader).await?;
                    self.check_file_workspace(actor, workspace).await?;
                    self.store
                        .workspace_files
                        .commit_file_version(
                            &actor.user_id(),
                            workspace,
                            &reservation,
                            &zen_agent_domain::WorkspaceFileVersion {
                                file_id: Uuid::new_v4().to_string(),
                                logical_path: logical_path.into(),
                                version: 1,
                                sha256,
                                size,
                                blob_id: blob_id.clone(),
                            },
                            expected,
                        )
                        .await
                }
                .await;
                if result.is_err() {
                    let _ = storage.discard(&blob_id);
                    self.store
                        .workspace_files
                        .release_file_reservation(&actor.user_id(), &reservation)
                        .await?;
                }
                result
            }),
        )
        .await
    }

    pub async fn delete_file(
        &self,
        actor: &ActorContext,
        workspace: &WorkspaceId,
        file: &str,
    ) -> Result<()> {
        let mut event = zen_agent_domain::TeamAuditEvent::new(Some(actor), "file.delete")?;
        event.workspace_id = Some(workspace.0.clone());
        crate::team_audit::observe(
            self.store.audit.as_ref(),
            event,
            Box::pin(async {
                self.check_file_workspace(actor, workspace).await?;
                self.store
                    .workspace_files
                    .delete_workspace_file(&actor.user_id(), workspace, file)
                    .await
            }),
        )
        .await
    }

    pub async fn list_files(
        &self,
        actor: &ActorContext,
        workspace: &WorkspaceId,
    ) -> Result<Vec<zen_agent_domain::WorkspaceFileVersion>> {
        self.check_file_workspace(actor, workspace).await?;
        self.store
            .workspace_files
            .list_workspace_files(&actor.user_id(), workspace)
            .await
    }

    pub async fn file_versions(
        &self,
        actor: &ActorContext,
        workspace: &WorkspaceId,
        file: &str,
        cursor: Option<u64>,
        limit: usize,
    ) -> Result<zen_agent_domain::TeamPage<zen_agent_domain::WorkspaceFileVersionSummary>> {
        self.check_file_workspace(actor, workspace).await?;
        self.store
            .workspace_files
            .workspace_file_versions(&actor.user_id(), workspace, file, cursor, limit)
            .await
    }

    pub async fn read_file_version(
        &self,
        actor: &ActorContext,
        workspace: &WorkspaceId,
        file: &str,
        version: u64,
    ) -> Result<Vec<u8>> {
        let mut event = zen_agent_domain::TeamAuditEvent::new(Some(actor), "file.download")?;
        event.workspace_id = Some(workspace.0.clone());
        crate::team_audit::observe(
            self.store.audit.as_ref(),
            event,
            Box::pin(async {
                self.check_file_workspace(actor, workspace).await?;
                let file = self
                    .store
                    .workspace_files
                    .get_file_version(&actor.user_id(), workspace, file, version)
                    .await?
                    .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))?;
                let bytes = zen_agent_adapters::workspace_storage::WorkspaceFileStorage::new(
                    &self.data_root.join("file-bytes"),
                )?
                .read(&file.blob_id, file.size, &file.sha256)?;
                self.check_file_workspace(actor, workspace).await?;
                Ok(bytes)
            }),
        )
        .await
    }

    /// Opens an authorized workspace file version for bounded-memory streaming download.
    pub async fn open_file_version_stream(
        &self,
        actor: &ActorContext,
        workspace: &WorkspaceId,
        file: &str,
        version: u64,
    ) -> Result<zen_agent_adapters::workspace_storage::OpenedWorkspaceBlob> {
        let mut event = zen_agent_domain::TeamAuditEvent::new(Some(actor), "file.download")?;
        event.workspace_id = Some(workspace.0.clone());
        crate::team_audit::observe(
            self.store.audit.as_ref(),
            event,
            Box::pin(async {
                self.check_file_workspace(actor, workspace).await?;
                let file = self
                    .store
                    .workspace_files
                    .get_file_version(&actor.user_id(), workspace, file, version)
                    .await?
                    .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))?;
                let blob = zen_agent_adapters::workspace_storage::WorkspaceFileStorage::new(
                    &self.data_root.join("file-bytes"),
                )?
                .open_stream(&file.blob_id, file.size, &file.sha256)?;
                self.check_file_workspace(actor, workspace).await?;
                Ok(blob)
            }),
        )
        .await
    }

    /// Service startup only: call before accepting uploads or running tools.
    pub async fn recover_file_storage(&self) -> Result<usize> {
        let event = zen_agent_domain::TeamAuditEvent::new(None, "file.recovery")?;
        crate::team_audit::observe(
            self.store.audit.as_ref(),
            event,
            Box::pin(async {
                let storage = zen_agent_adapters::workspace_storage::WorkspaceFileStorage::new(
                    &self.data_root.join("file-bytes"),
                )?;
                let visible = self
                    .store
                    .workspace_files
                    .recover_workspace_file_storage()
                    .await?;
                storage.recover(&visible)
            }),
        )
        .await
    }

    async fn import_legacy_file(
        &self,
        actor: &ActorContext,
        access: &zen_agent_adapters::mobile_access::sqlite::SqliteAccessStore,
        file: &zen_agent_adapters::mobile_access::LegacyDocumentFile,
    ) -> Result<(zen_agent_domain::WorkspaceArtifact, bool)> {
        use zen_agent_ports::mobile_access::TeamAccessStorePort;
        self.check_actor(actor).await?;
        let session = self
            .store
            .sessions
            .get_session_for_owner(&actor.user_id(), &file.session_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))?;
        let workspace = WorkspaceId(session.workspace_id);
        self.check_file_workspace(actor, &workspace).await?;
        let storage = zen_agent_adapters::workspace_storage::WorkspaceFileStorage::new(
            &self.data_root.join("file-bytes"),
        )?;
        if let Some(old) = self
            .store
            .workspace_files
            .get_legacy_artifact(&actor.user_id(), &file.legacy)
            .await?
        {
            ensure!(
                old.sha256 == file.sha256
                    && old.size == file.size
                    && old.session_id == file.session_id,
                "workspace.legacy_content_changed"
            );
            storage.read(&old.blob_id, old.size, &old.sha256)?;
            return Ok((old, false));
        }
        let bytes = access
            .team_document_blob(
                &actor.user_id(),
                &file.legacy.export_id,
                file.legacy.kind,
                file.legacy.page,
            )
            .await?;
        ensure!(bytes.len() as u64 == file.size, "workspace.file_corrupt");
        let reservation = self
            .store
            .workspace_files
            .reserve_file_bytes(&actor.user_id(), &workspace, file.size, self.file_limits)
            .await?;
        let blob_id = Uuid::new_v4().to_string();
        let result = async {
            let sha256 = storage
                .write_stream(&blob_id, file.size, bytes.as_slice())
                .await?;
            ensure!(sha256 == file.sha256, "workspace.file_corrupt");
            self.check_file_workspace(actor, &workspace).await?;
            self.store
                .workspace_files
                .commit_legacy_artifact(
                    &actor.user_id(),
                    &workspace,
                    &reservation,
                    &zen_agent_domain::WorkspaceArtifact {
                        artifact_id: Uuid::new_v4().to_string(),
                        session_id: file.session_id.clone(),
                        sha256,
                        size: file.size,
                        blob_id: blob_id.clone(),
                    },
                    &file.legacy,
                )
                .await
        }
        .await;
        match result {
            Ok(artifact) => {
                let created = artifact.blob_id == blob_id;
                if !created {
                    storage.discard(&blob_id)?;
                }
                Ok((artifact, created))
            }
            Err(error) => {
                let _ = storage.discard(&blob_id);
                self.store
                    .workspace_files
                    .release_file_reservation(&actor.user_id(), &reservation)
                    .await?;
                Err(error)
            }
        }
    }

    pub async fn migrate_legacy_files(
        &self,
        actor: &ActorContext,
        access: &zen_agent_adapters::mobile_access::sqlite::SqliteAccessStore,
    ) -> Result<usize> {
        let event = zen_agent_domain::TeamAuditEvent::new(Some(actor), "file.migration")?;
        crate::team_audit::observe(
            self.store.audit.as_ref(),
            event,
            Box::pin(async {
                self.check_actor(actor).await?;
                let mut imported = 0;
                for file in access.owned_document_files(&actor.user_id()).await? {
                    // Missing/unknown Session provenance never grants ownership.
                    if self
                        .store
                        .sessions
                        .get_session_for_owner(&actor.user_id(), &file.session_id)
                        .await?
                        .is_none()
                    {
                        continue;
                    }
                    imported += usize::from(self.import_legacy_file(actor, access, &file).await?.1);
                }
                Ok(imported)
            }),
        )
        .await
    }

    pub async fn read_legacy_document(
        &self,
        actor: &ActorContext,
        access: &zen_agent_adapters::mobile_access::sqlite::SqliteAccessStore,
        id: &str,
        kind: zen_agent_domain::document_delivery::DocumentBlobKind,
        page: u16,
    ) -> Result<Vec<u8>> {
        let event = zen_agent_domain::TeamAuditEvent::new(Some(actor), "file.legacy_download")?;
        crate::team_audit::observe(
            self.store.audit.as_ref(),
            event,
            Box::pin(async {
                self.check_actor(actor).await?;
                let file = access
                    .owned_document_files(&actor.user_id())
                    .await?
                    .into_iter()
                    .find(|f| {
                        f.legacy.export_id == id && f.legacy.kind == kind && f.legacy.page == page
                    })
                    .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))?;
                let (artifact, _) = self.import_legacy_file(actor, access, &file).await?;
                let bytes = zen_agent_adapters::workspace_storage::WorkspaceFileStorage::new(
                    &self.data_root.join("file-bytes"),
                )?
                .read(&artifact.blob_id, artifact.size, &artifact.sha256)?;
                self.check_actor(actor).await?;
                self.check_file_workspace(
                    actor,
                    &WorkspaceId(
                        self.store
                            .sessions
                            .get_session_for_owner(&actor.user_id(), &file.session_id)
                            .await?
                            .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))?
                            .workspace_id,
                    ),
                )
                .await?;
                Ok(bytes)
            }),
        )
        .await
    }
}
impl WorkspaceService {
    /// `data_root` is control-plane configuration, never a client path.
    pub fn new(
        store: impl Into<zen_agent_ports::TeamWorkspaceStoreBundle>,
        data_root: PathBuf,
    ) -> Result<Self> {
        std::fs::create_dir_all(&data_root)?;
        Ok(Self {
            store: store.into(),
            data_root: std::fs::canonicalize(data_root)?,
            file_limits: zen_agent_domain::WorkspaceFileLimits::default(),
            session_containers: None,
            repositories: None,
        })
    }

    pub fn with_file_limits(
        mut self,
        limits: zen_agent_domain::WorkspaceFileLimits,
    ) -> Result<Self> {
        ensure!(
            limits.file_bytes > 0
                && limits.file_bytes <= 100 * 1024 * 1024
                && limits.private_bytes >= limits.file_bytes
                && limits.private_bytes <= i64::MAX as u64
                && limits.project_bytes >= limits.file_bytes
                && limits.project_bytes <= i64::MAX as u64,
            "workspace.invalid_file_limits"
        );
        self.file_limits = limits;
        Ok(self)
    }

    pub fn with_session_containers(
        mut self,
        containers: Arc<dyn zen_agent_ports::SessionContainerPort>,
    ) -> Self {
        self.session_containers = Some(containers);
        self
    }

    pub fn session_containers_enabled(&self) -> bool {
        self.session_containers.is_some()
    }

    pub fn with_repositories(
        mut self,
        repositories: Arc<crate::repository::RepositoryService>,
    ) -> Self {
        self.repositories = Some(repositories);
        self
    }

    pub fn repositories(&self) -> Result<&crate::repository::RepositoryService> {
        self.repositories
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("repository.not_configured"))
    }

    async fn check_actor(&self, actor: &ActorContext) -> Result<()> {
        let user = self.store.identities.get_user(&actor.user_id()).await?;
        ensure!(
            user.is_some_and(|u| u.enabled),
            "team.user.disabled_or_unknown"
        );
        ensure!(
            actor.user_id() != zen_agent_domain::UserId::local_single_user(),
            "team.user.reserved_local_identity"
        );
        Ok(())
    }

    pub async fn ensure_default(&self, actor: &ActorContext) -> Result<Workspace> {
        self.check_actor(actor).await?;
        self.store
            .workspaces
            .ensure_default_workspace(&actor.user_id())
            .await
    }

    pub async fn owned_workspace_page(
        &self,
        actor: &ActorContext,
        after: Option<&str>,
        limit: usize,
    ) -> Result<zen_agent_domain::OwnedWorkspacePage> {
        self.store
            .workspaces
            .owned_workspace_page(actor, after, limit)
            .await
    }

    pub async fn create_owned_workspace(
        &self,
        actor: &ActorContext,
        name: &str,
        project: Option<&zen_agent_domain::ProjectId>,
    ) -> Result<Workspace> {
        self.store
            .workspaces
            .create_owned_workspace(actor, name, project)
            .await
    }

    pub async fn create_session(
        &self,
        actor: &ActorContext,
        workspace_id: Option<&WorkspaceId>,
        relative_directory: Option<&Path>,
    ) -> Result<SessionRecord> {
        self.check_actor(actor).await?;
        let workspace = match workspace_id {
            Some(id) => self
                .store
                .workspaces
                .get_workspace(&actor.user_id(), id)
                .await?
                .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))?,
            None => self.ensure_default(actor).await?,
        };
        ensure!(!workspace.archived, "workspace.archived");
        if let Some(project_id) = workspace.project_id {
            ensure!(
                self.store
                    .identities
                    .get_project(&project_id)
                    .await?
                    .is_some_and(|p| p.enabled),
                "project.disabled_or_unknown"
            );
            ensure!(
                self.store
                    .identities
                    .project_role(&project_id, &actor.user_id())
                    .await?
                    .is_some(),
                "project.membership_required"
            );
        }
        let relative = relative_directory.unwrap_or_else(|| Path::new("."));
        ensure!(
            !relative.is_absolute()
                && relative
                    .components()
                    .all(|c| matches!(c, Component::Normal(_) | Component::CurDir)),
            "session.working_directory.relative_required"
        );
        // Persisted workspace IDs can be legacy strings; only server-generated safe components may allocate paths.
        let component = Path::new(&workspace.workspace_id.0);
        ensure!(
            component.components().count() == 1
                && matches!(component.components().next(), Some(Component::Normal(_))),
            "workspace.invalid_storage_id"
        );
        let session_id = SessionId(Uuid::new_v4());
        let root = self
            .data_root
            .join(actor.user_id().0.to_string())
            .join("workspaces")
            .join(&workspace.workspace_id.0)
            .join("sessions")
            .join(session_id.0.to_string());
        let mut ancestor = self.data_root.clone();
        for part in root.strip_prefix(&self.data_root)?.components() {
            ancestor.push(part);
            match std::fs::symlink_metadata(&ancestor) {
                Ok(meta) => ensure!(
                    meta.is_dir() && !meta.file_type().is_symlink(),
                    "workspace.storage_link_denied"
                ),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    match std::fs::create_dir(&ancestor) {
                        Ok(()) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                            let meta = std::fs::symlink_metadata(&ancestor)?;
                            ensure!(
                                meta.is_dir() && !meta.file_type().is_symlink(),
                                "workspace.storage_link_denied"
                            );
                        }
                        Err(e) => return Err(e.into()),
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
        let root = std::fs::canonicalize(root)?;
        ensure!(
            root.starts_with(&self.data_root),
            "workspace.storage_outside_root"
        );
        // New sessions start empty. A non-existent relative cwd is not silently created from client input.
        let working_directory = std::fs::canonicalize(root.join(relative))?;
        ensure!(
            working_directory.is_dir() && working_directory.starts_with(&root),
            "session.working_directory.outside_authorization_root"
        );
        let now = OffsetDateTime::now_utc();
        let session = self
            .store
            .sessions
            .create_session(SessionRecord {
                session_id,
                owner_id: actor.user_id(),
                workspace_id: workspace.workspace_id.0,
                project_id: workspace.project_id,
                repository_binding_id: None,
                repository_binding_version: None,
                base_sha: None,
                head_branch: None,
                authorization_root: root,
                working_directory,
                lifecycle_state: SessionLifecycleState::Idle,
                created_at: now,
                updated_at: now,
            })
            .await?;
        if actor.origin() != zen_agent_domain::ExecutionOrigin::LocalInteractive {
            self.store
                .sessions
                .restrict_session_ingress(&session.session_id, Some(actor.origin()))
                .await?;
        }
        self.store
            .runtime_events
            .append_event(zen_agent_domain::RuntimeEventRecord {
                event_id: zen_agent_domain::RuntimeEventId(Uuid::new_v4()),
                session_id: session.session_id.clone(),
                sequence_no: 1,
                event_kind: zen_agent_domain::RuntimeEventKind::SessionStarted,
                payload_json: serde_json::json!({"session_id":session.session_id.0.to_string()})
                    .to_string(),
                recorded_at: now,
            })
            .await?;
        Ok(session)
    }

    /// Creates and immediately prepares a Team workspace session, rolling back the freshly
    /// created session record and empty session directory if admission fails (e.g., 429 capacity),
    /// ensuring zero orphan `sessions` rows or directories on retry.
    pub async fn create_and_prepare_session(
        &self,
        actor: &ActorContext,
        workspace_id: Option<&WorkspaceId>,
        relative_directory: Option<&Path>,
        inputs: &[zen_agent_domain::SessionInput],
    ) -> Result<SessionRecord> {
        let session = self
            .create_session(actor, workspace_id, relative_directory)
            .await?;
        if let Err(err) = self
            .prepare_session(actor, &session.session_id, inputs)
            .await
        {
            let _ = self
                .store
                .sessions
                .rollback_unprepared_session(&actor.user_id(), &session.session_id)
                .await;
            if session.authorization_root.starts_with(&self.data_root)
                && session.authorization_root != self.data_root
            {
                let _ = std::fs::remove_dir_all(&session.authorization_root);
            }
            return Err(err);
        }
        Ok(session)
    }
}
