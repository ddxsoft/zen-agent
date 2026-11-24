use super::*;
use zen_agent_domain::{
    ProjectDocumentVersion, ProjectId, SessionInput, WorkspaceArtifact, WorkspaceSaveInput,
    WorkspaceSaveOutcome,
};
use zen_agent_ports::SessionCommand;

fn logical_path(path: &str) -> Result<()> {
    ensure!(
        !path.is_empty()
            && path.len() <= 1024
            && !path.contains(['\\', ':'])
            && !path.chars().any(char::is_control)
            && path
                .split('/')
                .all(|p| !p.is_empty() && p != "." && p != ".."),
        "workspace.invalid_logical_path"
    );
    Ok(())
}

impl WorkspaceService {
    pub async fn artifact_metadata(
        &self,
        actor: &ActorContext,
        id: &str,
    ) -> Result<WorkspaceArtifact> {
        self.check_actor(actor).await?;
        let file = self
            .store
            .workspace_files
            .get_workspace_artifact(&actor.user_id(), id)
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
        Ok(file)
    }

    pub async fn read_artifact(&self, actor: &ActorContext, id: &str) -> Result<Vec<u8>> {
        let mut event = zen_agent_domain::TeamAuditEvent::new(Some(actor), "artifact.download")?;
        event.artifact_id = uuid::Uuid::parse_str(id).ok().map(|v| v.to_string());
        crate::team_audit::observe(
            self.store.audit.as_ref(),
            event,
            Box::pin(async {
                let file = self.artifact_metadata(actor, id).await?;
                let bytes = zen_agent_adapters::workspace_storage::WorkspaceFileStorage::new(
                    &self.data_root.join("file-bytes"),
                )?
                .read(&file.blob_id, file.size, &file.sha256)?;
                self.artifact_metadata(actor, id).await?;
                Ok(bytes)
            }),
        )
        .await
    }

    /// Opens an authorized artifact blob for bounded-memory streaming download.
    pub async fn open_artifact_stream(
        &self,
        actor: &ActorContext,
        id: &str,
    ) -> Result<zen_agent_adapters::workspace_storage::OpenedWorkspaceBlob> {
        let mut event = zen_agent_domain::TeamAuditEvent::new(Some(actor), "artifact.download")?;
        event.artifact_id = uuid::Uuid::parse_str(id).ok().map(|v| v.to_string());
        crate::team_audit::observe(
            self.store.audit.as_ref(),
            event,
            Box::pin(async {
                let file = self.artifact_metadata(actor, id).await?;
                let blob = zen_agent_adapters::workspace_storage::WorkspaceFileStorage::new(
                    &self.data_root.join("file-bytes"),
                )?
                .open_stream(&file.blob_id, file.size, &file.sha256)?;
                self.artifact_metadata(actor, id).await?;
                Ok(blob)
            }),
        )
        .await
    }

    async fn export_artifact(
        &self,
        actor: &ActorContext,
        session: &SessionId,
        path: &str,
    ) -> Result<WorkspaceArtifact> {
        use zen_agent_adapters::workspace_export::{validate_export_path, WorkspaceExportInfo};
        validate_export_path(path)?;
        let spec = self.authorized_container_spec(actor, session).await?;
        let record = self
            .store
            .sessions
            .get_session_for_owner(&actor.user_id(), session)
            .await?
            .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))?;
        let workspace = WorkspaceId(record.workspace_id);
        let command = |mode: &str, fingerprint: Option<&str>, limit: usize| {
            let mut argv = vec![
                "/opt/zen-agent/session-worker".into(),
                mode.into(),
                path.into(),
            ];
            if let Some(f) = fingerprint {
                argv.push(f.into());
            }
            SessionCommand {
                argv,
                cwd: "/workspace".into(),
                stdin: vec![],
                timeout_secs: 60,
                max_output_bytes: limit,
            }
        };
        let out = self
            .execute_session_command(
                actor,
                session,
                command("--export-info", None, 4096),
                Default::default(),
            )
            .await?;
        ensure!(out.exit_code == 0, "workspace.export_source_denied");
        let info: WorkspaceExportInfo = serde_json::from_slice(&out.stdout)?;
        ensure!(
            info.size <= self.file_limits.file_bytes && info.fingerprint.len() <= 512,
            "workspace.file_too_large"
        );
        let storage = zen_agent_adapters::workspace_storage::WorkspaceFileStorage::new(
            &self.data_root.join("file-bytes"),
        )?;
        let reservation = self
            .store
            .workspace_files
            .reserve_file_bytes(&actor.user_id(), &workspace, info.size, self.file_limits)
            .await?;
        let blob = Uuid::new_v4().to_string();
        let result = async {
            let out = self
                .execute_session_command(
                    actor,
                    session,
                    command(
                        "--export",
                        Some(&info.fingerprint),
                        (info.size as usize).max(1),
                    ),
                    Default::default(),
                )
                .await?;
            ensure!(
                out.exit_code == 0 && out.stdout.len() as u64 == info.size,
                "workspace.export_source_changed"
            );
            let sha256 = storage
                .write_stream(&blob, info.size, out.stdout.as_slice())
                .await?;
            ensure!(
                self.authorized_container_spec(actor, session)
                    .await?
                    .identity
                    == spec.identity,
                "workspace.not_found"
            );
            self.store
                .workspace_files
                .commit_workspace_artifact(
                    &actor.user_id(),
                    &workspace,
                    &reservation,
                    &WorkspaceArtifact {
                        artifact_id: Uuid::new_v4().to_string(),
                        session_id: session.clone(),
                        sha256,
                        size: info.size,
                        blob_id: blob.clone(),
                    },
                )
                .await
        }
        .await;
        if result.is_err() {
            let _ = storage.discard(&blob);
            self.store
                .workspace_files
                .release_file_reservation(&actor.user_id(), &reservation)
                .await?;
        }
        result
    }

    pub async fn deliver_artifact(
        &self,
        actor: &ActorContext,
        session: &SessionId,
        path: &str,
    ) -> Result<WorkspaceArtifact> {
        let mut event = zen_agent_domain::TeamAuditEvent::new(Some(actor), "artifact.export")?;
        event.session_id = Some(session.0.to_string());
        crate::team_audit::observe(
            self.store.audit.as_ref(),
            event,
            Box::pin(async {
                logical_path(path)?;
                self.export_artifact(actor, session, &format!("outputs/{path}"))
                    .await
            }),
        )
        .await
    }

    /// Freeze the source before Once approval; never select the latest version on replay.
    pub async fn freeze_save_input(
        &self,
        actor: &ActorContext,
        session: &SessionId,
        mut input: WorkspaceSaveInput,
    ) -> Result<WorkspaceSaveInput> {
        logical_path(&input.logical_path)?;
        self.authorized_container_spec(actor, session).await?;
        ensure!(
            input.artifact_id.is_some() ^ input.source_path.is_some(),
            "workspace.exactly_one_source_required"
        );
        if let Some(source) = input.source_path.take() {
            let relative = source
                .strip_prefix("/workspace/")
                .ok_or_else(|| anyhow::anyhow!("workspace.invalid_export_path"))?;
            zen_agent_adapters::workspace_export::validate_export_path(relative)?;
            if input.expected_version.is_none() {
                let record = self
                    .store
                    .sessions
                    .get_session_for_owner(&actor.user_id(), session)
                    .await?
                    .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))?;
                if let Some(state) = self
                    .store
                    .session_workspaces
                    .session_workspace(&actor.user_id(), session)
                    .await?
                {
                    for selected in state.inputs {
                        if let SessionInput::WorkspaceFile {
                            file_id,
                            version,
                            target_path,
                            ..
                        } = selected.input
                        {
                            if relative == format!("files/{target_path}") {
                                let file = self
                                    .store
                                    .workspace_files
                                    .get_file_version(
                                        &actor.user_id(),
                                        &WorkspaceId(record.workspace_id.clone()),
                                        &file_id,
                                        version,
                                    )
                                    .await?
                                    .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))?;
                                if file.logical_path == input.logical_path {
                                    input.expected_version = Some(version);
                                }
                            }
                        }
                    }
                }
            }
            input.artifact_id = Some(
                self.export_artifact(actor, session, relative)
                    .await?
                    .artifact_id,
            );
        } else {
            self.artifact_metadata(actor, input.artifact_id.as_deref().unwrap())
                .await?;
        }
        Ok(input)
    }

    pub async fn save_artifact(
        &self,
        actor: &ActorContext,
        session: &SessionId,
        input: WorkspaceSaveInput,
    ) -> Result<WorkspaceSaveOutcome> {
        let mut event = zen_agent_domain::TeamAuditEvent::new(Some(actor), "workspace.save")?;
        event.artifact_id = input
            .artifact_id
            .as_deref()
            .and_then(|id| uuid::Uuid::parse_str(id).ok())
            .map(|v| v.to_string());
        event.session_id = Some(session.0.to_string());
        crate::team_audit::observe(
            self.store.audit.as_ref(),
            event,
            Box::pin(async {
                let input = self.freeze_save_input(actor, session, input).await?;
                let artifact = self
                    .artifact_metadata(actor, input.artifact_id.as_deref().unwrap())
                    .await?;
                let bytes = self.read_artifact(actor, &artifact.artifact_id).await?;
                let record = self
                    .store
                    .sessions
                    .get_session_for_owner(&actor.user_id(), session)
                    .await?
                    .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))?;
                match self
                    .upload_file(
                        actor,
                        &WorkspaceId(record.workspace_id),
                        &input.logical_path,
                        input.expected_version,
                        &bytes,
                    )
                    .await
                {
                    Ok(file) => Ok(WorkspaceSaveOutcome {
                        artifact,
                        file: Some(file),
                        conflict: None,
                    }),
                    Err(e) if e.to_string() == "workspace.version_conflict" => {
                        Ok(WorkspaceSaveOutcome {
                            artifact,
                            file: None,
                            conflict: Some(e.to_string()),
                        })
                    }
                    Err(e) => Err(e),
                }
            }),
        )
        .await
    }

    pub async fn publish_document(
        &self,
        actor: &ActorContext,
        session: &SessionId,
        artifact: &str,
        project: &ProjectId,
        path: &str,
        expected: Option<u64>,
    ) -> Result<ProjectDocumentVersion> {
        let mut event = zen_agent_domain::TeamAuditEvent::new(Some(actor), "document.publish")?;
        event.artifact_id = uuid::Uuid::parse_str(artifact).ok().map(|v| v.to_string());
        event.session_id = Some(session.0.to_string());
        event.project_id = Some(project.0.to_string());
        crate::team_audit::observe(
            self.store.audit.as_ref(),
            event,
            Box::pin(async {
                logical_path(path)?;
                self.authorized_container_spec(actor, session).await?;
                let artifact = self.artifact_metadata(actor, artifact).await?;
                self.check_project_reader(actor, project).await?;
                self.store
                    .workspace_files
                    .publish_project_document(
                        &actor.user_id(),
                        session,
                        &artifact,
                        project,
                        path,
                        expected,
                        self.file_limits,
                    )
                    .await
            }),
        )
        .await
    }

    pub(crate) async fn check_project_reader(
        &self,
        actor: &ActorContext,
        project: &ProjectId,
    ) -> Result<()> {
        self.check_actor(actor).await?;
        ensure!(
            self.store
                .identities
                .get_project(project)
                .await?
                .is_some_and(|p| p.enabled)
                && self
                    .store
                    .identities
                    .project_role(project, &actor.user_id())
                    .await?
                    .is_some(),
            "workspace.not_found"
        );
        Ok(())
    }

    pub async fn project_document_version(
        &self,
        actor: &ActorContext,
        project: &ProjectId,
        document: &str,
        version: u64,
    ) -> Result<ProjectDocumentVersion> {
        self.check_project_reader(actor, project).await?;
        self.store
            .workspace_files
            .get_project_document(&actor.user_id(), project, document, version)
            .await?
            .ok_or_else(|| anyhow::anyhow!("workspace.not_found"))
    }

    pub async fn read_project_document(
        &self,
        actor: &ActorContext,
        project: &ProjectId,
        document: &str,
        version: u64,
    ) -> Result<Vec<u8>> {
        let mut event = zen_agent_domain::TeamAuditEvent::new(Some(actor), "document.download")?;
        event.project_id = Some(project.0.to_string());
        crate::team_audit::observe(
            self.store.audit.as_ref(),
            event,
            Box::pin(async {
                let file = self
                    .project_document_version(actor, project, document, version)
                    .await?;
                let bytes = zen_agent_adapters::workspace_storage::WorkspaceFileStorage::new(
                    &self.data_root.join("file-bytes"),
                )?
                .read(&file.blob_id, file.size, &file.sha256)?;
                self.check_project_reader(actor, project).await?;
                Ok(bytes)
            }),
        )
        .await
    }

    /// Opens an authorized project document version for bounded-memory streaming download.
    pub async fn open_project_document_stream(
        &self,
        actor: &ActorContext,
        project: &ProjectId,
        document: &str,
        version: u64,
    ) -> Result<zen_agent_adapters::workspace_storage::OpenedWorkspaceBlob> {
        let mut event = zen_agent_domain::TeamAuditEvent::new(Some(actor), "document.download")?;
        event.project_id = Some(project.0.to_string());
        crate::team_audit::observe(
            self.store.audit.as_ref(),
            event,
            Box::pin(async {
                let file = self
                    .project_document_version(actor, project, document, version)
                    .await?;
                let blob = zen_agent_adapters::workspace_storage::WorkspaceFileStorage::new(
                    &self.data_root.join("file-bytes"),
                )?
                .open_stream(&file.blob_id, file.size, &file.sha256)?;
                self.check_project_reader(actor, project).await?;
                Ok(blob)
            }),
        )
        .await
    }
}
