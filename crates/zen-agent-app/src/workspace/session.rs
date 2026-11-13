use super::*;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Mutex, OnceLock, Weak},
};
use zen_agent_domain::{SessionInput, SessionInputSnapshot};
use zen_agent_ports::{
    SessionContainerIdentity, SessionContainerSpec, SessionWorkspaceStorePort,
    WorkspaceFileStorePort,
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

impl<S> WorkspaceService<S>
where
    S: TeamIdentityStorePort
        + WorkspaceStorePort
        + SessionStorePort
        + RuntimeEventStorePort
        + WorkspaceFileStorePort
        + SessionWorkspaceStorePort,
{
    pub async fn authorized_container_spec(
        &self,
        actor: &ActorContext,
        session: &SessionId,
    ) -> Result<SessionContainerSpec> {
        self.check_actor(actor).await?;
        let record = self
            .store
            .get_session_for_owner(&actor.user_id(), session)
            .await?
            .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))?;
        self.check_file_workspace(actor, &WorkspaceId(record.workspace_id.clone()))
            .await?;
        self.container_spec(&record)
    }

    fn container_spec(&self, record: &SessionRecord) -> Result<SessionContainerSpec> {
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
                    .get_workspace_artifact(&actor.user_id(), artifact_id)
                    .await?
                    .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))?;
                let source = self
                    .store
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
        let lock = session_lock(&self.data_root, session)?;
        let _guard = lock.lock().await;
        ensure!(
            !self
                .store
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
            .session_workspace(&actor.user_id(), session)
            .await?;
        if state.is_none() {
            let record = self
                .store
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
                .freeze_session_inputs(
                    &actor.user_id(),
                    session,
                    &snapshots,
                    self.file_limits.private_bytes,
                )
                .await?;
            state = self
                .store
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
                    .set_session_container_state(&actor.user_id(), session, "Preparing", false)
                    .await?;
                let record = self
                    .store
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
                    let destination = dir.join(
                        relative
                            .file_name()
                            .ok_or_else(|| anyhow::anyhow!("session.invalid_input_path"))?,
                    );
                    // Install without overwriting. A crash between installation and its
                    // copied marker is resumed only if the already-installed bytes match.
                    if destination.try_exists()? {
                        let meta = std::fs::symlink_metadata(&destination)?;
                        ensure!(
                            meta.is_file() && !is_link(&meta) && meta.len() == snapshot.size,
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
                        .mark_session_input_copied(&actor.user_id(), session, index)
                        .await?;
                }
                if let Some(repositories) = &self.repositories {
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
                .set_session_container_state(&actor.user_id(), session, "Ready", false)
                .await?;
            self.store
                .touch_session_container(
                    &actor.user_id(),
                    session,
                    OffsetDateTime::now_utc().unix_timestamp(),
                )
                .await?;
            Ok(())
        }
        .await;
        if result.is_err() {
            // An ambiguous/unknown Docker object keeps its capacity reservation.
            let safely_stopped = container.stop(&spec).await.is_ok();
            self.store
                .set_session_container_state(&actor.user_id(), session, "Failed", safely_stopped)
                .await?;
        }
        result
    }

    pub async fn stop_session_container(
        &self,
        actor: &ActorContext,
        session: &SessionId,
    ) -> Result<()> {
        let lock = session_lock(&self.data_root, session)?;
        let _guard = lock.lock().await;
        let spec = self.authorized_container_spec(actor, session).await?;
        self.session_containers
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("session.container_not_configured"))?
            .stop(&spec)
            .await?;
        let state = self
            .store
            .session_workspace(&actor.user_id(), session)
            .await?
            .ok_or_else(|| anyhow::anyhow!("session.not_prepared"))?;
        self.store
            .set_session_container_state(&actor.user_id(), session, &state.state, true)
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
        for item in self.store.session_workspace_maintenance().await? {
            if item.busy || now.saturating_sub(item.last_activity) < 30 * 60 {
                continue;
            }
            let lock = session_lock(&self.data_root, &item.session_id)?;
            let Ok(_guard) = lock.try_lock() else {
                continue;
            };
            let Some(state) = self
                .store
                .session_workspace(&item.owner_id, &item.session_id)
                .await?
            else {
                continue;
            };
            if now.saturating_sub(state.last_activity) < 30 * 60 {
                continue;
            }
            let Some(session) = self
                .store
                .get_session_for_owner(&item.owner_id, &item.session_id)
                .await?
            else {
                continue;
            };
            let spec = self.container_spec(&session)?;
            if container.stop(&spec).await.is_err() {
                self.store
                    .set_session_needs_attention(&item.owner_id, &item.session_id)
                    .await?;
                continue;
            }
            self.store
                .set_session_container_state(&item.owner_id, &item.session_id, &state.state, true)
                .await?;
            if now.saturating_sub(state.last_activity) < 7 * 86400 {
                continue;
            }
            // A failed/partial preparation cannot prove that user content is absent.
            if state.state != "Ready"
                // Preserve every repository in the first release. This also
                // protects untracked, dirty and unpushed data without trusting
                // mutable Git config during host cleanup.
                || session.repository_binding_id.is_some()
                || clean_workspace(&spec.workspace_path, &state.inputs).is_err()
            {
                self.store
                    .set_session_needs_attention(&item.owner_id, &item.session_id)
                    .await?;
                continue;
            }
            self.store
                .set_session_container_state(&item.owner_id, &item.session_id, "Cleaned", true)
                .await?;
        }
        Ok(())
    }

    /// Startup visits only persisted, owned Sessions. It never adopts or removes
    /// arbitrary containers discovered on the daemon.
    pub async fn reconcile_session_containers(&self) -> Result<()> {
        self.reconcile_repository_candidates().await?;
        if let Some(repositories) = &self.repositories {
            repositories
                .reconcile_preparations(&self.data_root.join("repository-jobs"))
                .await?;
        }
        let container = self
            .session_containers
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("session.container_not_configured"))?;
        for item in self.store.session_workspace_maintenance().await? {
            let Some(session) = self
                .store
                .get_session_for_owner(&item.owner_id, &item.session_id)
                .await?
            else {
                continue;
            };
            let spec = self.container_spec(&session)?;
            match container.reconcile(&spec).await {
                Ok(zen_agent_ports::SessionContainerObservation::Running) => {
                    if self
                        .store
                        .reserve_session_container(&item.owner_id, &item.session_id)
                        .await
                        .is_err()
                    {
                        container.stop(&spec).await?;
                        self.store
                            .set_session_container_state(
                                &item.owner_id,
                                &item.session_id,
                                "Failed",
                                true,
                            )
                            .await?;
                    }
                }
                Ok(_) => {
                    let state = self
                        .store
                        .session_workspace(&item.owner_id, &item.session_id)
                        .await?
                        .ok_or_else(|| anyhow::anyhow!("session.not_prepared"))?;
                    self.store
                        .set_session_container_state(
                            &item.owner_id,
                            &item.session_id,
                            &state.state,
                            true,
                        )
                        .await?;
                }
                Err(_) => {
                    self.store
                        .set_session_container_state(
                            &item.owner_id,
                            &item.session_id,
                            "Failed",
                            false,
                        )
                        .await?;
                    self.store
                        .set_session_needs_attention(&item.owner_id, &item.session_id)
                        .await?;
                }
            }
        }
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
