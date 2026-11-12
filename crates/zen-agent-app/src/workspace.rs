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
use zen_agent_ports::{
    RuntimeEventStorePort, SessionStorePort, TeamIdentityStorePort, WorkspaceStorePort,
};

pub struct WorkspaceService<S> {
    store: Arc<S>,
    data_root: PathBuf,
}
impl<S> WorkspaceService<S>
where
    S: TeamIdentityStorePort + WorkspaceStorePort + SessionStorePort + RuntimeEventStorePort,
{
    /// `data_root` is control-plane configuration, never a client path.
    pub fn new(store: Arc<S>, data_root: PathBuf) -> Result<Self> {
        std::fs::create_dir_all(&data_root)?;
        Ok(Self {
            store,
            data_root: std::fs::canonicalize(data_root)?,
        })
    }

    async fn check_actor(&self, actor: &ActorContext) -> Result<()> {
        let user = self.store.get_user(&actor.user_id()).await?;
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
        self.store.ensure_default_workspace(&actor.user_id()).await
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
                .get_workspace(&actor.user_id(), id)
                .await?
                .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))?,
            None => self.ensure_default(actor).await?,
        };
        ensure!(!workspace.archived, "workspace.archived");
        if let Some(project_id) = workspace.project_id {
            ensure!(
                self.store
                    .get_project(&project_id)
                    .await?
                    .is_some_and(|p| p.enabled),
                "project.disabled_or_unknown"
            );
            ensure!(
                self.store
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
                .restrict_session_ingress(&session.session_id, Some(actor.origin()))
                .await?;
        }
        self.store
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
}
