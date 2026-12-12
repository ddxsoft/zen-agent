use super::*;
use anyhow::Context;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Mutex, OnceLock, Weak},
};
use zen_agent_domain::{SessionInput, SessionInputSnapshot};
use zen_agent_ports::{
    SessionContainerIdentity, SessionContainerObservation, SessionContainerPort,
    SessionContainerSpec,
};

type SessionLocks = Mutex<BTreeMap<(PathBuf, uuid::Uuid), Weak<tokio::sync::Mutex<()>>>>;
static SESSION_LOCKS: OnceLock<SessionLocks> = OnceLock::new();

pub(super) fn session_lock(
    root: &Path,
    session: &SessionId,
) -> Result<Arc<tokio::sync::Mutex<()>>> {
    let mut locks = SESSION_LOCKS
        .get_or_init(Default::default)
        .lock()
        .map_err(|_| anyhow::anyhow!("session.lock_unavailable"))?;
    locks.retain(|_, lock| lock.strong_count() > 0);
    let key = (root.to_owned(), session.0);
    let lock = locks
        .get(&key)
        .and_then(Weak::upgrade)
        .unwrap_or_else(|| Arc::new(tokio::sync::Mutex::new(())));
    locks.insert(key, Arc::downgrade(&lock));
    Ok(lock)
}

fn relative_file(path: &str) -> Result<()> {
    ensure!(
        !path.is_empty()
            && path.len() <= 1024
            && !path.contains(['\\', ':'])
            && !path.chars().any(char::is_control)
            && path
                .split('/')
                .all(|p| !p.is_empty() && p != "." && p != ".."),
        "session.invalid_input_path"
    );
    Ok(())
}

fn plain_directory(root: &Path, relative: &Path) -> Result<PathBuf> {
    let mut path = root.to_owned();
    for part in relative.components() {
        ensure!(
            matches!(part, Component::Normal(_)),
            "session.invalid_input_path"
        );
        path.push(part);
        match std::fs::create_dir(&path) {
            Ok(()) => {
                #[cfg(unix)]
                set_copy_permissions(&path, true)?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
        let meta = std::fs::symlink_metadata(&path)?;
        ensure!(
            meta.is_dir() && !is_link(&meta),
            "workspace.storage_link_denied"
        );
    }
    Ok(path)
}

fn is_link(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_type().is_symlink() || meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

impl WorkspaceService {
    pub(crate) async fn prepare_delegated_session(
        &self,
        actor: &ActorContext,
        parent_id: &SessionId,
        child: &SessionRecord,
    ) -> Result<()> {
        let parent = self.authorized_container_record(actor, parent_id).await?;
        let root = &child.authorization_root;
        ensure!(
            child.owner_id == parent.owner_id
                && child.workspace_id == parent.workspace_id
                && child.project_id == parent.project_id
                && child.working_directory == *root
                && root == &parent.authorization_root.with_file_name(child.session_id.0.to_string()),
            "subagent.workspace_scope_mismatch"
        );
        self.container_spec(&parent)?;
        let base = root.parent().context("subagent.workspace_scope_mismatch")?;
        plain_directory(base, Path::new(&child.session_id.0.to_string()))?;
        let inputs = self.store.session_workspaces.session_workspace(&actor.user_id(), parent_id)
            .await?.filter(|workspace| workspace.state == "Ready")
            .context("subagent.parent_workspace_unavailable")?
            .inputs.into_iter().map(|snapshot| snapshot.input).collect::<Vec<_>>();
        self.prepare_session(actor, &child.session_id, &inputs).await
    }
    pub async fn authorized_container_spec(
        &self,
        actor: &ActorContext,
        session: &SessionId,
    ) -> Result<SessionContainerSpec> {
        let record = self.authorized_container_record(actor, session).await?;
        ensure!(
            self.store
                .session_workspaces
                .session_recovery_error(&actor.user_id(), session)
                .await?
                .is_none(),
            "session.recovery_required"
        );
        self.container_spec(&record)
    }

    async fn authorized_container_record(
        &self,
        actor: &ActorContext,
        session: &SessionId,
    ) -> Result<SessionRecord> {
        self.check_actor(actor).await?;
        let record = self
            .store
            .sessions
            .get_session_for_owner(&actor.user_id(), session)
            .await?
            .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))?;
        self.check_file_workspace(actor, &WorkspaceId(record.workspace_id.clone()))
            .await?;
        Ok(record)
    }

    pub(super) fn container_spec(&self, record: &SessionRecord) -> Result<SessionContainerSpec> {
        let root = &record.authorization_root;
        ensure!(
            root.is_absolute() && root.starts_with(&self.data_root),
            "workspace.storage_outside_root"
        );
        let relative = root.strip_prefix(&self.data_root)?;
        let mut path = self.data_root.clone();
        for part in relative.components() {
            ensure!(
                matches!(part, Component::Normal(_)),
                "workspace.storage_outside_root"
            );
            path.push(part);
            let meta = std::fs::symlink_metadata(&path)?;
            ensure!(
                meta.is_dir() && !is_link(&meta),
                "workspace.storage_link_denied"
            );
        }
        let workspace_path = plain_directory(root, Path::new("workspace"))?;
        Ok(SessionContainerSpec {
            identity: SessionContainerIdentity {
                owner_id: record.owner_id,
                session_id: record.session_id.clone(),
            },
            workspace_path,
        })
    }

    async fn resolve_input(
        &self,
        actor: &ActorContext,
        workspace: &WorkspaceId,
        input: &SessionInput,
    ) -> Result<(u64, Vec<u8>)> {
        match input {
            SessionInput::WorkspaceFile {
                file_id,
                version,
                sha256,
                ..
            } => {
                let file = self
                    .store
                    .workspace_files
                    .get_file_version(&actor.user_id(), workspace, file_id, *version)
                    .await?
                    .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))?;
                ensure!(&file.sha256 == sha256, "session.input_hash_mismatch");
                let bytes = self
                    .read_file_version(actor, workspace, file_id, *version)
                    .await?;
                Ok((file.size, bytes))
            }
            SessionInput::Artifact {
                artifact_id,
                sha256,
                ..
            } => {
                let file = self
                    .store
                    .workspace_files
                    .get_workspace_artifact(&actor.user_id(), artifact_id)
                    .await?
                    .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))?;
                let source = self
                    .store
                    .sessions
                    .get_session_for_owner(&actor.user_id(), &file.session_id)
                    .await?
                    .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))?;
                self.check_file_workspace(actor, &WorkspaceId(source.workspace_id))
                    .await?;
                ensure!(&file.sha256 == sha256, "session.input_hash_mismatch");
                let bytes = zen_agent_adapters::workspace_storage::WorkspaceFileStorage::new(
                    &self.data_root.join("file-bytes"),
                )?
                .read(&file.blob_id, file.size, &file.sha256)?;
                self.check_actor(actor).await?;
                Ok((file.size, bytes))
            }
            SessionInput::ProjectDocument {
                project_id,
                document_id,
                version,
                sha256,
                ..
            } => {
                let file = self
                    .project_document_version(actor, project_id, document_id, *version)
                    .await?;
                ensure!(&file.sha256 == sha256, "session.input_hash_mismatch");
                let bytes = self
                    .read_project_document(actor, project_id, document_id, *version)
                    .await?;
                Ok((file.size, bytes))
            }
        }
    }

    pub async fn prepare_session(
        &self,
        actor: &ActorContext,
        session: &SessionId,
        inputs: &[SessionInput],
    ) -> Result<()> {
        let mut event = zen_agent_domain::TeamAuditEvent::new(Some(actor), "container.prepare")?;
        event.session_id = Some(session.0.to_string());
        crate::team_audit::observe(
            self.store.audit.as_ref(),
            event,
            Box::pin(async {
                let lock = session_lock(&self.data_root, session)?;
                let _guard = lock.lock().await;
                ensure!(
                    !self
                        .store
                        .session_workspaces
                        .session_workspace(&actor.user_id(), session)
                        .await?
                        .is_some_and(|s| s.state == "Cleaned"),
                    "session.workspace_cleaned"
                );
                let spec = self.authorized_container_spec(actor, session).await?;
                let container = self
                    .session_containers
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("session.container_not_configured"))?;
                ensure!(inputs.len() <= 100, "session.too_many_inputs");
                let mut names = BTreeSet::new();
                for input in inputs {
                    relative_file(input.target_path())?;
                    ensure!(
                        names.insert(input.target_path()),
                        "session.duplicate_input_target"
                    );
                }
                let mut state = self
                    .store
                    .session_workspaces
                    .session_workspace(&actor.user_id(), session)
                    .await?;
                if state.is_none() {
                    let record = self
                        .store
                        .sessions
                        .get_session_for_owner(&actor.user_id(), session)
                        .await?
                        .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))?;
                    let workspace = WorkspaceId(record.workspace_id);
                    let mut snapshots = Vec::new();
                    for input in inputs {
                        let (size, _) = self.resolve_input(actor, &workspace, input).await?;
                        snapshots.push(SessionInputSnapshot {
                            input: input.clone(),
                            size,
                            copied: false,
                        });
                    }
                    self.store
                        .session_workspaces
                        .freeze_session_inputs(
                            &actor.user_id(),
                            session,
                            &snapshots,
                            self.file_limits.private_bytes,
                        )
                        .await?;
                    state = self
                        .store
                        .session_workspaces
                        .session_workspace(&actor.user_id(), session)
                        .await?;
                }
                let state = state.ok_or_else(|| anyhow::anyhow!("session.not_prepared"))?;
                ensure!(state.state != "Cleaned", "session.workspace_cleaned");
                ensure!(
                    inputs.is_empty() || inputs.iter().eq(state.inputs.iter().map(|s| &s.input)),
                    "session.inputs_already_frozen"
                );
                self.store
                    .session_workspaces
                    .reserve_session_container(&actor.user_id(), session)
                    .await?;
                let result = async {
                    // Never copy into a workspace whose previous creation is ambiguous.
                    if state.state != "Ready" {
                        container.reconcile(&spec).await?;
                        container.stop(&spec).await?;
                    }
                    plain_directory(&spec.workspace_path, Path::new("files"))?;
                    plain_directory(&spec.workspace_path, Path::new("outputs"))?;
                    if state.state != "Ready" {
                        self.store
                            .session_workspaces
                            .set_session_container_state(
                                &actor.user_id(),
                                session,
                                "Preparing",
                                false,
                            )
                            .await?;
                        let record = self
                            .store
                            .sessions
                            .get_session_for_owner(&actor.user_id(), session)
                            .await?
                            .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))?;
                        let workspace = WorkspaceId(record.workspace_id);
                        for (index, snapshot) in state.inputs.iter().enumerate() {
                            if snapshot.copied {
                                continue;
                            }
                            let (_, bytes) = self
                                .resolve_input(actor, &workspace, &snapshot.input)
                                .await?;
                            let relative = Path::new(snapshot.input.target_path());
                            let parent = relative.parent().filter(|p| !p.as_os_str().is_empty());
                            let files = spec.workspace_path.join("files");
                            let dir = match parent {
                                Some(p) => plain_directory(&files, p)?,
                                None => files,
                            };
                            let destination =
                                dir.join(relative.file_name().ok_or_else(|| {
                                    anyhow::anyhow!("session.invalid_input_path")
                                })?);
                            // Install without overwriting. A crash between installation and its
                            // copied marker is resumed only if the already-installed bytes match.
                            if destination.try_exists()? {
                                let meta = std::fs::symlink_metadata(&destination)?;
                                ensure!(
                                    meta.is_file()
                                        && !is_link(&meta)
                                        && meta.len() == snapshot.size,
                                    "session.input_copy_changed"
                                );
                                ensure!(
                                    format!("{:x}", Sha256::digest(std::fs::read(&destination)?))
                                        == snapshot.input.sha256(),
                                    "session.input_copy_changed"
                                );
                            } else {
                                let mut temporary = tempfile::NamedTempFile::new_in(&dir)?;
                                use std::io::Write;
                                temporary.write_all(&bytes)?;
                                temporary.as_file().sync_all()?;
                                temporary
                                    .persist_noclobber(&destination)
                                    .map_err(|e| e.error)?;
                            }
                            #[cfg(unix)]
                            set_copy_permissions(&destination, false)?;
                            self.store
                                .session_workspaces
                                .mark_session_input_copied(&actor.user_id(), session, index)
                                .await?;
                        }
                        if let Some(repositories) = &self.repositories {
                            if !self.store.sessions.is_internal_subagent_session(session).await? {
                            repositories
                                .prepare_repository(
                                    actor,
                                    session,
                                    &self.data_root.join("repository-jobs"),
                                    self.file_limits.private_bytes,
                                )
                                .await?;
                            }
                        }
                    }
                    // Docker's fixed UID must be able to use its private copied files.
                    #[cfg(unix)]
                    {
                        set_copy_permissions(&spec.workspace_path, true)?;
                        for name in ["files", "outputs"] {
                            set_copy_permissions(&spec.workspace_path.join(name), true)?;
                        }
                    }
                    self.authorized_container_spec(actor, session).await?;
                    container.ensure_running(&spec).await?;
                    self.store
                        .session_workspaces
                        .set_session_container_state(&actor.user_id(), session, "Ready", false)
                        .await?;
                    self.store
                        .session_workspaces
                        .touch_session_container(
                            &actor.user_id(),
                            session,
                            OffsetDateTime::now_utc().unix_timestamp(),
                        )
                        .await?;
                    Ok(())
                }
                .await;
                self.finish_session_operation(&spec, result).await
            }),
        )
        .await
    }

    pub async fn stop_session_container(
        &self,
        actor: &ActorContext,
        session: &SessionId,
    ) -> Result<()> {
        let mut event = zen_agent_domain::TeamAuditEvent::new(Some(actor), "container.stop")?;
        event.session_id = Some(session.0.to_string());
        crate::team_audit::observe(
            self.store.audit.as_ref(),
            event,
            Box::pin(async {
                let lock = session_lock(&self.data_root, session)?;
                let _guard = lock.lock().await;
                let record = self.authorized_container_record(actor, session).await?;
                let spec = self.container_spec(&record)?;
                let container = self
                    .session_containers
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("session.container_not_configured"))?;
                if let Err(error) = container.stop(&spec).await {
                    self.store
                        .session_workspaces
                        .record_session_storage(
                            &actor.user_id(),
                            session,
                            None,
                            self.file_limits.private_bytes,
                        )
                        .await?;
                    self.store
                        .session_workspaces
                        .set_session_needs_attention(&actor.user_id(), session)
                        .await?;
                    return Err(error);
                }
                let state = self
                    .store
                    .session_workspaces
                    .session_workspace(&actor.user_id(), session)
                    .await?
                    .ok_or_else(|| anyhow::anyhow!("session.not_prepared"))?;
                self.store
                    .session_workspaces
                    .set_session_container_state(&actor.user_id(), session, &state.state, true)
                    .await?;
                // Stop/cleanup remains available even if usage is over quota.
                let _ = self.measure_session_storage(&spec).await?;
                Ok(())
            }),
        )
        .await
    }

    /// Called by the existing service maintenance loop; `now` makes retention
    /// decisions reproducible without introducing another scheduler.
    pub async fn maintain_session_containers(&self, now: i64) -> Result<()> {
        self.expire_repository_candidates(now).await?;
        let container = self
            .session_containers
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("session.container_not_configured"))?;
        let mut after = String::new();
        loop {
            let page = self
                .store
                .session_workspaces
                .session_workspace_maintenance(&after)
                .await?;
            let count = page.len();
            for item in page {
                after = item.session_id.0.to_string();
                if item.busy || now.saturating_sub(item.last_activity) < 30 * 60 {
                    continue;
                }
                let lock = session_lock(&self.data_root, &item.session_id)?;
                let Ok(_guard) = lock.try_lock() else {
                    continue;
                };
                let Some(state) = self
                    .store
                    .session_workspaces
                    .session_workspace(&item.owner_id, &item.session_id)
                    .await?
                else {
                    continue;
                };
                if now.saturating_sub(state.last_activity) < 30 * 60
                    || self
                        .store
                        .session_workspaces
                        .session_recovery_error(&item.owner_id, &item.session_id)
                        .await?
                        .is_some()
                {
                    continue;
                }
                let Some(session) = self
                    .store
                    .sessions
                    .get_session_for_owner(&item.owner_id, &item.session_id)
                    .await?
                else {
                    continue;
                };
                let spec = self.container_spec(&session)?;
                let mut stop_audit =
                    zen_agent_domain::TeamAuditEvent::new(None, "container.retention_stop")?;
                stop_audit.on_behalf_of_user_id = Some(item.owner_id.0.to_string());
                stop_audit.session_id = Some(item.session_id.0.to_string());
                stop_audit.workspace_id = Some(session.workspace_id.clone());
                if crate::team_audit::observe(
                    self.store.audit.as_ref(),
                    stop_audit,
                    Box::pin(container.stop(&spec)),
                )
                .await
                .is_err()
                {
                    self.store
                        .session_workspaces
                        .set_session_needs_attention(&item.owner_id, &item.session_id)
                        .await?;
                    continue;
                }
                self.store
                    .session_workspaces
                    .set_session_container_state(
                        &item.owner_id,
                        &item.session_id,
                        &state.state,
                        true,
                    )
                    .await?;
                // Stopping remains available; fresh protection below gates cleanup.
                let _ = self.measure_session_storage(&spec).await?;
                if now.saturating_sub(state.last_activity) < 7 * 86400 {
                    continue;
                }
                // Metering may have just made the snapshot uncertain. Re-read its
                // protection and current authority before any filesystem removal.
                if self
                    .store
                    .session_workspaces
                    .session_workspace(&item.owner_id, &item.session_id)
                    .await?
                    .is_none_or(|current| current.needs_attention)
                    || self
                        .store
                        .sessions
                        .get_session_for_owner(&item.owner_id, &item.session_id)
                        .await?
                        .is_none()
                {
                    continue;
                }
                let mut cleanup_audit =
                    zen_agent_domain::TeamAuditEvent::new(None, "container.cleanup")?;
                cleanup_audit.on_behalf_of_user_id = Some(item.owner_id.0.to_string());
                cleanup_audit.session_id = Some(item.session_id.0.to_string());
                cleanup_audit.workspace_id = Some(session.workspace_id.clone());
                // A failed/partial preparation cannot prove that user content is absent.
                if state.state != "Ready"
                    // Preserve every repository in the first release. This also
                    // protects untracked, dirty and unpushed data without trusting
                    // mutable Git config during host cleanup.
                    || session.repository_binding_id.is_some()
                    || crate::team_audit::observe(self.store.audit.as_ref(),cleanup_audit,Box::pin(async {clean_workspace(&spec.workspace_path, &state.inputs)})).await.is_err()
                {
                    self.store
                        .session_workspaces
                        .set_session_needs_attention(&item.owner_id, &item.session_id)
                        .await?;
                    continue;
                }
                self.store
                    .session_workspaces
                    .set_session_container_state(&item.owner_id, &item.session_id, "Cleaned", true)
                    .await?;
            }
            if count < 100 {
                break;
            }
        }
        Ok(())
    }

    /// Startup visits only persisted, owned Sessions. It never adopts or removes
    /// arbitrary containers discovered on the daemon.
    pub async fn reconcile_session_containers(&self) -> Result<()> {
        let event = zen_agent_domain::TeamAuditEvent::new(None, "container.reconcile")?;
        crate::team_audit::observe(
            self.store.audit.as_ref(),
            event,
            Box::pin(async {
                if let Err(error) = self.reconcile_repository_candidates().await {
                    if error.to_string() != "repository.recovery_pending" {
                        return Err(error);
                    }
                    tracing::warn!(reason_code = "repository.recovery_pending");
                }
                if let Some(repositories) = &self.repositories {
                    if let Err(error) = repositories
                        .reconcile_preparations(&self.data_root.join("repository-jobs"))
                        .await
                    {
                        if error.to_string() != "repository.prepare_recovery_pending" {
                            return Err(error);
                        }
                        tracing::warn!(reason_code = "repository.prepare_recovery_pending");
                    }
                }
                self.reconcile_session_container_pages(false).await
            }),
        )
        .await
    }

    pub async fn check_execution_backend(&self) -> Result<()> {
        self.session_containers
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("session.container_not_configured"))?
            .check_available()
            .await
    }

    pub async fn retry_session_container_recovery(&self) -> Result<()> {
        self.reconcile_session_container_pages(true).await
    }

    async fn reconcile_session_container_pages(&self, pending_only: bool) -> Result<()> {
        let container = self
            .session_containers
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("session.container_not_configured"))?;
        let workspaces = &self.store.session_workspaces;
        let mut after = String::new();
        let mut backend_ready = None;
        loop {
            let page = if pending_only {
                workspaces.sessions_pending_recovery(&after).await?
            } else {
                workspaces.session_workspace_maintenance(&after).await?
            };
            if page.is_empty() {
                return Ok(());
            }
            let available = match backend_ready {
                Some(available) => available,
                None => {
                    let available = container.check_available().await.is_ok();
                    backend_ready = Some(available);
                    available
                }
            };
            if pending_only && !available {
                return Ok(());
            }
            let count = page.len();
            for item in page {
                let owner = &item.owner_id;
                let session = &item.session_id;
                after = session.0.to_string();
                let lock = session_lock(&self.data_root, session)?;
                let _guard = if pending_only {
                    let Ok(guard) = lock.try_lock() else { continue };
                    guard
                } else {
                    lock.lock().await
                };
                let result = if available {
                    self.reconcile_session_container(container, owner, session)
                        .await
                } else {
                    Err(anyhow::anyhow!("session.recovery_backend_unavailable"))
                };
                if let Err(error) = result {
                    // Error contexts below are fixed codes. A backend or IO error may
                    // contain a host path, so keep its detail out of logs and SQLite.
                    let reason = error.to_string();
                    if workspaces
                        .set_session_recovery_error(owner, session, Some(&reason))
                        .await?
                    {
                        tracing::warn!(session_id=%session.0, reason_code=%reason, "Session recovery blocked");
                    }
                }
            }
            if count < 100 {
                return Ok(());
            }
        }
    }

    async fn reconcile_session_container(
        &self,
        container: &dyn SessionContainerPort,
        owner: &zen_agent_domain::UserId,
        session: &SessionId,
    ) -> Result<()> {
        let Some(record) = self
            .store
            .sessions
            .get_session_for_owner(owner, session)
            .await
            .context("session.recovery_record_unreadable")?
        else {
            // Governance has its own durable stop queue.
            return Ok(());
        };
        let workspaces = &self.store.session_workspaces;
        let state = workspaces
            .session_workspace(owner, session)
            .await
            .context("session.recovery_state_unreadable")?
            .ok_or_else(|| anyhow::anyhow!("session.recovery_state_missing"))?;
        let spec = self
            .container_spec(&record)
            .context("session.recovery_path_invalid")?;
        let observation = container
            .reconcile(&spec)
            .await
            .context("session.recovery_observation_failed")?;
        if !self
            .measure_session_storage(&spec)
            .await
            .context("session.recovery_meter_failed")?
        {
            container
                .stop(&spec)
                .await
                .context("session.recovery_stop_failed")?;
            workspaces
                .set_session_container_state(owner, session, "Failed", true)
                .await
                .context("session.recovery_state_write_failed")?;
            anyhow::bail!("session.recovery_storage_not_admitted");
        }
        if observation == SessionContainerObservation::Running {
            if state.state != "Ready"
                || workspaces
                    .reserve_session_container(owner, session)
                    .await
                    .is_err()
            {
                container
                    .stop(&spec)
                    .await
                    .context("session.recovery_stop_failed")?;
                workspaces
                    .set_session_container_state(owner, session, "Failed", true)
                    .await
                    .context("session.recovery_state_write_failed")?;
            }
        } else {
            workspaces
                .set_session_container_state(owner, session, &state.state, true)
                .await
                .context("session.recovery_state_write_failed")?;
        }
        workspaces
            .set_session_recovery_error(owner, session, None)
            .await
            .context("session.recovery_state_write_failed")?;
        Ok(())
    }
}

fn clean_workspace(root: &Path, inputs: &[SessionInputSnapshot]) -> Result<()> {
    let expected: BTreeMap<PathBuf, &SessionInputSnapshot> = inputs
        .iter()
        .map(|s| (Path::new("files").join(s.input.target_path()), s))
        .collect();
    let mut pending = vec![root.to_owned()];
    let mut directories = Vec::new();
    let mut files = Vec::new();
    let mut count = 0;
    while let Some(dir) = pending.pop() {
        let meta = std::fs::symlink_metadata(&dir)?;
        ensure!(meta.is_dir() && !is_link(&meta), "session.needs_attention");
        for entry in std::fs::read_dir(&dir)? {
            count += 1;
            ensure!(count <= 10000, "session.needs_attention");
            let path = entry?.path();
            let relative = path.strip_prefix(root)?;
            ensure!(
                relative.starts_with("files") || relative.starts_with("outputs"),
                "session.needs_attention"
            );
            let meta = std::fs::symlink_metadata(&path)?;
            ensure!(!is_link(&meta), "session.needs_attention");
            if meta.is_dir() {
                pending.push(path);
            } else {
                let snapshot = expected
                    .get(relative)
                    .ok_or_else(|| anyhow::anyhow!("session.needs_attention"))?;
                ensure!(
                    meta.is_file()
                        && meta.len() == snapshot.size
                        && meta.len() <= 100 * 1024 * 1024,
                    "session.needs_attention"
                );
                ensure!(
                    format!("{:x}", Sha256::digest(std::fs::read(&path)?))
                        == snapshot.input.sha256(),
                    "session.needs_attention"
                );
                files.push(path);
            }
        }
        directories.push(dir);
    }
    // All entries were checked after verified stop. Never recursively follow paths.
    ensure!(files.len() == expected.len(), "session.needs_attention");
    for file in files {
        std::fs::remove_file(file)?;
    }
    for directory in directories.into_iter().rev() {
        std::fs::remove_dir(directory)?;
    }
    Ok(())
}

#[cfg(unix)]
fn set_copy_permissions(path: &Path, directory: bool) -> Result<()> {
    // Control-plane storage is private above this mount. Only the fixed container
    // UID and the control-plane owner can access the mounted copies.
    use std::os::unix::fs::{chown, PermissionsExt};
    let meta = std::fs::symlink_metadata(path)?;
    ensure!(!is_link(&meta), "workspace.storage_link_denied");
    if directory {
        ensure!(meta.is_dir(), "workspace.storage_link_denied");
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o770))?;
    } else {
        ensure!(meta.is_file(), "workspace.storage_link_denied");
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660))?;
    }
    // Deployment account must share the fixed worker GID; do not recursively
    // make copies world writable or run an Agent program on the host.
    chown(path, None, Some(65532))?;
    Ok(())
}
