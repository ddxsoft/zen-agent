#[allow(unused_imports)]
use super::*;

#[allow(dead_code)]
impl RuntimeArchitecture {
    pub(crate) async fn list_extensions(&self) -> anyhow::Result<ExtensionsCatalogSnapshot> {
        self.services.extensions.list_extensions().await
    }

    pub(crate) async fn discover_mcp_registry(
        &self,
        request: crate::McpRegistryDiscoverRequest,
    ) -> anyhow::Result<crate::McpRegistryDiscoverSnapshot> {
        self.services
            .extensions
            .discover_mcp_registry(request)
            .await
    }

    pub(crate) async fn inspect_mcp_registry_candidate(
        &self,
        candidate_id: String,
    ) -> anyhow::Result<crate::McpRegistryCandidateSnapshot> {
        self.services
            .extensions
            .inspect_mcp_registry_candidate(candidate_id)
            .await
    }

    pub(crate) async fn approve_mcp_registry_candidate(
        &self,
        request: crate::McpRegistryApproveRequest,
    ) -> anyhow::Result<crate::McpRegistryDraftSnapshot> {
        self.services
            .extensions
            .approve_mcp_registry_candidate(request)
            .await
    }

    pub(crate) async fn revoke_mcp_registry_candidate(
        &self,
        candidate_id: String,
    ) -> anyhow::Result<crate::McpRegistryCandidateSnapshot> {
        self.services
            .extensions
            .revoke_mcp_registry_candidate(candidate_id)
            .await
    }

    pub(crate) async fn inspect_mcp_registry_draft(
        &self,
        candidate_id: String,
        draft_digest: String,
    ) -> anyhow::Result<Option<crate::McpRegistryDraftSnapshot>> {
        self.services
            .extensions
            .inspect_mcp_registry_draft(candidate_id, draft_digest)
            .await
    }

    pub(crate) async fn apply_mcp_registry_draft(
        &self,
        request: crate::McpRegistryApplyRequest,
    ) -> anyhow::Result<crate::McpRegistryApplySnapshot> {
        self.services
            .extensions
            .apply_mcp_registry_draft(request)
            .await
    }

    pub(crate) async fn load_skill_index_entries(
        &self,
    ) -> Vec<crate::session::workflow::skill_context::SkillIndexEntry> {
        self.services.extensions.load_skill_index_entries().await
    }

    pub(crate) async fn list_skill_catalog(
        &self,
        request: ListSkillCatalogRequest,
    ) -> anyhow::Result<SkillCatalogProjection> {
        self.services.extensions.list_skill_catalog(request).await
    }

    pub(crate) async fn explain_skill_catalog(
        &self,
        request: ExplainSkillCatalogRequest,
    ) -> anyhow::Result<SkillCatalogExplainSnapshot> {
        self.services
            .extensions
            .explain_skill_catalog(request)
            .await
    }

    pub(crate) async fn create_skill_package(
        &self,
        request: crate::CreateSkillPackageRequest,
    ) -> anyhow::Result<crate::SkillAuthoringCreateSnapshot> {
        self.services
            .extensions
            .create_skill_package(request)
            .await
            .map_err(anyhow::Error::new)
    }
    pub(crate) async fn check_skill_package(
        &self,
        request: crate::CheckSkillPackageRequest,
    ) -> anyhow::Result<crate::SkillAuthoringCheckSnapshot> {
        self.services
            .extensions
            .check_skill_package(request)
            .await
            .map_err(anyhow::Error::new)
    }
    pub(crate) async fn dry_run_skill_package(
        &self,
        request: crate::DryRunSkillPackageRequest,
    ) -> anyhow::Result<crate::SkillAuthoringDryRunSnapshot> {
        self.services
            .extensions
            .dry_run_skill_package(request)
            .await
            .map_err(anyhow::Error::new)
    }
    pub(crate) async fn preview_skill_daily_plan(
        &self,
        request: PreviewSkillDailyPlanRequest,
    ) -> anyhow::Result<SkillDailyPlanSnapshot> {
        self.services
            .extensions
            .preview_skill_daily_plan(request)
            .await
    }
    pub(crate) async fn recommend_skills(
        &self,
        request: RecommendSkillsRequest,
    ) -> anyhow::Result<SkillRecommendationSnapshot> {
        self.services.extensions.recommend_skills(request).await
    }

    pub(crate) async fn get_session_skill_usage(
        &self,
        request: crate::GetSessionSkillUsageRequest,
    ) -> Result<crate::SessionSkillUsageSnapshot, crate::SkillUsageError> {
        self.services
            .extensions
            .get_session_skill_usage(request)
            .await
    }

    pub(crate) async fn prepare_skill_use(
        &self,
        request: crate::PrepareSkillUseRequest,
    ) -> Result<crate::SkillUseReviewSnapshot, crate::SkillUsageError> {
        let execution = self.services.extensions.prepare_skill_use(request).await?;
        self.append_daily_skill_evidence(&execution.session_id, execution.evidence)
            .await?;
        Ok(execution.snapshot)
    }

    pub(crate) async fn confirm_skill_use(
        &self,
        request: crate::ConfirmSkillUseRequest,
    ) -> Result<crate::SkillUseMutationSnapshot, crate::SkillUsageError> {
        let execution = self.services.extensions.confirm_skill_use(request).await?;
        let session_id = SessionId(
            uuid::Uuid::parse_str(&execution.snapshot.session_id).map_err(|_| {
                crate::SkillUsageError::new(
                    crate::SkillUsageErrorKind::Unavailable,
                    "skill.usage.evidence_unavailable",
                )
            })?,
        );
        self.append_daily_skill_evidence(&session_id, execution.evidence)
            .await?;
        Ok(execution.snapshot)
    }

    pub(super) async fn append_daily_skill_evidence(
        &self,
        session_id: &SessionId,
        records: Vec<crate::SkillDiscoveryEvidenceRecord>,
    ) -> Result<(), crate::SkillUsageError> {
        if records.is_empty() {
            return Ok(());
        }
        let summary = self
            .handles
            .runtime_events
            .summarize_session_events(session_id)
            .await
            .map_err(|_| {
                crate::SkillUsageError::new(
                    crate::SkillUsageErrorKind::Unavailable,
                    "skill.usage.evidence_unavailable",
                )
            })?;
        let mut next_sequence_no = summary.last_sequence_no.unwrap_or(0).saturating_add(1);
        for record in records {
            self.services
                .session
                .append(
                    session_id,
                    &mut next_sequence_no,
                    record.event_kind,
                    record.payload_json,
                )
                .await
                .map_err(|_| {
                    crate::SkillUsageError::new(
                        crate::SkillUsageErrorKind::Unavailable,
                        "skill.usage.evidence_unavailable",
                    )
                })?;
        }
        Ok(())
    }

    pub(crate) async fn preview_skill_for_session(
        &self,
        request: crate::PreviewSkillForSessionRequest,
    ) -> Result<crate::SkillPreviewSnapshot, crate::SkillPreviewServiceError> {
        let execution = self
            .services
            .extensions
            .preview_skill_for_session(request)
            .await?;
        let events = self
            .services
            .session
            .list(&execution.session_id)
            .await
            .map_err(|_| {
                crate::SkillPreviewServiceError::new(
                    crate::SkillPreviewServiceErrorKind::Unavailable,
                    "skill.preview.evidence_read_unavailable",
                )
            })?;
        let mut next_sequence_no = events
            .iter()
            .map(|event| event.sequence_no)
            .max()
            .unwrap_or(0)
            + 1;
        for record in &execution.evidence {
            self.services
                .session
                .append(
                    &execution.session_id,
                    &mut next_sequence_no,
                    record.event_kind.clone(),
                    record.payload_json.clone(),
                )
                .await
                .map_err(|_| {
                    crate::SkillPreviewServiceError::new(
                        crate::SkillPreviewServiceErrorKind::Unavailable,
                        "skill.preview.evidence_append_unavailable",
                    )
                })?;
        }
        Ok(execution.snapshot)
    }

    pub(crate) async fn resolve_skill_attachment_proposal(
        &self,
        request: crate::ResolveSkillAttachmentProposalRequest,
    ) -> Result<crate::SessionSkillMutationSnapshot, crate::SessionSkillAttachmentServiceError>
    {
        let execution = self
            .services
            .extensions
            .resolve_skill_attachment_proposal(request)
            .await?;
        self.append_session_skill_mutation_evidence(execution).await
    }

    pub(crate) async fn attach_session_skill_direct(
        &self,
        request: crate::AttachSessionSkillDirectRequest,
    ) -> Result<crate::SessionSkillMutationSnapshot, crate::SessionSkillAttachmentServiceError>
    {
        let execution = self
            .services
            .extensions
            .attach_session_skill_direct(request)
            .await?;
        self.append_session_skill_mutation_evidence(execution).await
    }

    pub(crate) async fn detach_session_skill(
        &self,
        request: crate::DetachSessionSkillRequest,
    ) -> Result<crate::SessionSkillMutationSnapshot, crate::SessionSkillAttachmentServiceError>
    {
        let execution = self
            .services
            .extensions
            .detach_session_skill(request)
            .await?;
        self.append_session_skill_mutation_evidence(execution).await
    }

    pub(crate) async fn get_session_skill_state(
        &self,
        request: crate::GetSessionSkillStateRequest,
    ) -> Result<crate::SessionSkillStateSnapshot, crate::SessionSkillAttachmentServiceError> {
        self.services
            .extensions
            .get_session_skill_state(request)
            .await
    }

    pub(super) async fn append_session_skill_mutation_evidence(
        &self,
        execution: crate::extensions::session_skill_attachment::SessionSkillMutationExecution,
    ) -> Result<crate::SessionSkillMutationSnapshot, crate::SessionSkillAttachmentServiceError>
    {
        let events = self
            .services
            .session
            .list(&execution.session_id)
            .await
            .map_err(|_| {
                crate::SessionSkillAttachmentServiceError::new(
                    crate::SessionSkillAttachmentServiceErrorKind::Unavailable,
                    "skill.session.evidence_read_unavailable",
                )
            })?;
        let mut next_sequence_no = events
            .iter()
            .map(|event| event.sequence_no)
            .max()
            .unwrap_or(0)
            + 1;
        for record in &execution.evidence {
            self.services
                .session
                .append(
                    &execution.session_id,
                    &mut next_sequence_no,
                    record.event_kind.clone(),
                    record.payload_json.clone(),
                )
                .await
                .map_err(|_| {
                    crate::SessionSkillAttachmentServiceError::new(
                        crate::SessionSkillAttachmentServiceErrorKind::Unavailable,
                        "skill.session.evidence_append_unavailable",
                    )
                })?;
        }
        Ok(execution.snapshot)
    }

    pub(crate) async fn recommend_skills_for_session_for_test(
        &self,
        request: crate::SessionSkillRecommendationRequest,
    ) -> anyhow::Result<crate::SkillRecommendationSnapshot> {
        Ok(self
            .services
            .extensions
            .recommend_skills_for_session(request)
            .await?
            .snapshot)
    }

    pub(crate) async fn session_skill_state_for_test(
        &self,
        session_id: SessionId,
    ) -> anyhow::Result<Option<zen_agent_domain::SessionSkillState>> {
        self.handles
            .session_skill_states
            .get_session_skill_state(&session_id)
            .await
    }

    pub(crate) async fn list_skill_packages(
        &self,
    ) -> anyhow::Result<Vec<SkillPackageSummarySnapshot>> {
        self.services.extensions.list_skill_packages().await
    }

    pub(crate) async fn list_mcp_servers_for_operator(
        &self,
    ) -> anyhow::Result<Vec<McpServerOperatorSnapshot>> {
        self.services
            .extensions
            .list_mcp_servers_for_operator()
            .await
    }

    pub(crate) async fn inspect_mcp_server_for_operator(
        &self,
        server_id: &str,
    ) -> anyhow::Result<McpServerOperatorSnapshot> {
        self.services
            .extensions
            .inspect_mcp_server_for_operator(server_id)
            .await
    }

    pub(crate) async fn enable_mcp_server_for_operator(
        &self,
        server_id: &str,
    ) -> anyhow::Result<McpServerOperatorSnapshot> {
        self.services
            .extensions
            .enable_mcp_server_for_operator(server_id)
            .await
    }

    pub(crate) async fn disable_mcp_server_for_operator(
        &self,
        server_id: &str,
        disabled_reason: Option<String>,
    ) -> anyhow::Result<McpServerOperatorSnapshot> {
        self.services
            .extensions
            .disable_mcp_server_for_operator(server_id, disabled_reason)
            .await
    }

    pub(crate) async fn check_mcp_server_for_operator(
        &self,
        server_id: &str,
    ) -> anyhow::Result<McpServerCheckEvidence> {
        if let Some(refresh) = self
            .refresh_mcp_authorization_before_guarded_request(server_id)
            .await?
        {
            if refresh.state != McpAuthorizationState::Authorized {
                return self
                    .services
                    .extensions
                    .record_mcp_authorization_blocked_check(server_id, refresh.reason_code)
                    .await;
            }
        }
        self.services
            .extensions
            .check_mcp_server_for_operator(server_id)
            .await
    }

    pub(super) async fn refresh_mcp_authorization_before_guarded_request(
        &self,
        server_id: &str,
    ) -> anyhow::Result<Option<crate::mcp::authorization::McpAuthorizationRefreshOperatorResult>>
    {
        let Some(config) = self
            .options
            .mcp_operator_config_catalog
            .configs
            .iter()
            .find(|config| config.server_id == server_id)
        else {
            return Ok(None);
        };
        if !matches!(config.transport.as_str(), "http" | "sse")
            || config.oauth_registration.is_none()
        {
            return Ok(None);
        }

        let workspace_id = crate::build_bootstrap_workspace();
        if let Some(store) = self.options.mcp_operator_store.as_deref() {
            if let Some(override_record) = store
                .get_mcp_server_enabled_override(&workspace_id, server_id)
                .await?
            {
                if !override_record.enabled {
                    return Ok(None);
                }
            }
        }
        if !config.enabled {
            return Ok(None);
        }

        let Some(trust_store) = self.options.external_source_trust_policy_store.as_deref() else {
            return Ok(None);
        };
        let source_id = ExternalSourceId::new(format!("mcp.{}", config.server_id))?;
        let Some(policy) = trust_store
            .get_trust_policy_for_source(ExternalSourceKind::Mcp, &source_id)
            .await?
        else {
            return Ok(None);
        };
        if crate::mcp::operator::remote_trust_block_reason(&policy, &config.transport).is_some() {
            return Ok(None);
        }

        crate::mcp::authorization::McpAuthorizationAppService::new(self)
            .refresh_mcp_authorization_before_request_for_operator(server_id)
            .await
    }

    pub(crate) async fn current_mcp_catalog_snapshot_for_operator(
        &self,
        server_id: &str,
    ) -> anyhow::Result<Option<McpCatalogSnapshot>> {
        self.services
            .extensions
            .current_mcp_catalog_snapshot_for_operator(server_id)
            .await
    }

    pub(crate) async fn read_mcp_resource_for_test(
        &self,
        request: ReadMcpResourceRequest,
    ) -> anyhow::Result<McpResourceReadSnapshot> {
        if let Some(refresh) = self
            .refresh_mcp_authorization_before_guarded_request(&request.server_id)
            .await?
        {
            if refresh.state != McpAuthorizationState::Authorized {
                return Err(anyhow!(refresh.reason_code));
            }
        }
        self.services.extensions.read_mcp_resource(request).await
    }

    pub(crate) async fn refresh_remote_registry(
        &self,
        registry_id: String,
    ) -> anyhow::Result<RemoteRegistryRefreshSnapshot> {
        self.services
            .extensions
            .refresh_remote_registry(registry_id)
            .await
    }

    pub(crate) async fn list_remote_registries(
        &self,
    ) -> anyhow::Result<Vec<RemoteRegistrySourceOperatorSnapshot>> {
        self.services.extensions.list_remote_registries().await
    }

    pub(crate) async fn inspect_remote_registry(
        &self,
        registry_id: String,
    ) -> anyhow::Result<Option<RemoteRegistrySourceOperatorSnapshot>> {
        self.services
            .extensions
            .inspect_remote_registry(registry_id)
            .await
    }

    pub(crate) async fn list_remote_catalog_entries(
        &self,
        registry_id: String,
    ) -> anyhow::Result<Vec<RemoteCatalogEntryOperatorSnapshot>> {
        self.services
            .extensions
            .list_remote_catalog_entries(registry_id)
            .await
    }

    pub(crate) async fn inspect_remote_catalog_entry(
        &self,
        registry_id: String,
        entry_id: String,
    ) -> anyhow::Result<Option<RemoteCatalogEntryOperatorSnapshot>> {
        self.services
            .extensions
            .inspect_remote_catalog_entry(registry_id, entry_id)
            .await
    }

    pub(crate) async fn open_remote_registry_install_review(
        &self,
        registry_id: String,
        entry_id: String,
    ) -> anyhow::Result<RemoteRegistryInstallReviewSnapshot> {
        self.services
            .extensions
            .open_remote_registry_install_review(registry_id, entry_id)
            .await
    }

    pub(crate) async fn approve_remote_registry_install_review(
        &self,
        review_id: String,
        reviewed_by: String,
        review_note: String,
    ) -> anyhow::Result<RemoteRegistryInstallReviewSnapshot> {
        self.services
            .extensions
            .approve_remote_registry_install_review(review_id, reviewed_by, review_note)
            .await
    }

    pub(crate) async fn reject_remote_registry_install_review(
        &self,
        review_id: String,
        reviewed_by: String,
        review_note: String,
    ) -> anyhow::Result<RemoteRegistryInstallReviewSnapshot> {
        self.services
            .extensions
            .reject_remote_registry_install_review(review_id, reviewed_by, review_note)
            .await
    }

    pub(crate) async fn list_remote_registry_staged_proposals(
        &self,
    ) -> anyhow::Result<Vec<RemoteRegistryStagedProposalSnapshot>> {
        self.services
            .extensions
            .list_remote_registry_staged_proposals()
            .await
    }

    pub(crate) async fn inspect_skill_package(
        &self,
        skill_name: String,
    ) -> anyhow::Result<SkillPackageInspectSnapshot> {
        self.services
            .extensions
            .inspect_skill_package(skill_name)
            .await
    }

    pub(crate) async fn view_skill_package_file(
        &self,
        skill_name: String,
        relative_path: String,
    ) -> anyhow::Result<SkillPackageFileViewSnapshot> {
        self.services
            .extensions
            .view_skill_package_file(skill_name, relative_path)
            .await
    }

    pub(crate) async fn disable_skill_package(
        &self,
        skill_name: String,
        reason: Option<String>,
    ) -> anyhow::Result<SkillPackageStateSnapshot> {
        self.services
            .extensions
            .disable_skill_package(skill_name, reason)
            .await
    }

    pub(crate) async fn enable_skill_package(
        &self,
        skill_name: String,
    ) -> anyhow::Result<SkillPackageStateSnapshot> {
        self.services
            .extensions
            .enable_skill_package(skill_name)
            .await
    }

    pub(crate) async fn explain_skill_package(
        &self,
        skill_name: String,
    ) -> anyhow::Result<SkillPackageExplanationSnapshot> {
        self.services
            .extensions
            .explain_skill_package(skill_name)
            .await
    }

    pub(crate) async fn inspect_skill_package_readiness(
        &self,
    ) -> anyhow::Result<SkillPackageReadinessSnapshot> {
        self.services
            .extensions
            .inspect_skill_package_readiness()
            .await
    }

    pub(crate) async fn inspect_local_executable_source_readiness_checks(
        &self,
    ) -> anyhow::Result<Vec<ReadinessCheckSnapshot>> {
        self.services
            .extensions
            .inspect_local_executable_source_readiness_checks()
            .await
    }

    pub(crate) async fn list_executable_source_lifecycles(
        &self,
    ) -> anyhow::Result<Vec<ExecutableSourceLifecycleSnapshot>> {
        self.services
            .extensions
            .list_executable_source_lifecycles()
            .await
    }

    pub(crate) async fn inspect_executable_source_lifecycle(
        &self,
        source_kind: String,
        source_id: String,
    ) -> anyhow::Result<ExecutableSourceLifecycleSnapshot> {
        self.services
            .extensions
            .inspect_executable_source_lifecycle(source_kind, source_id)
            .await
    }

    pub(crate) async fn enable_executable_source(
        &self,
        source_kind: String,
        source_id: String,
    ) -> anyhow::Result<ExecutableSourceLifecycleEvidence> {
        self.services
            .extensions
            .enable_executable_source(source_kind, source_id)
            .await
    }

    pub(crate) async fn disable_executable_source(
        &self,
        source_kind: String,
        source_id: String,
        reason: Option<String>,
    ) -> anyhow::Result<ExecutableSourceLifecycleEvidence> {
        self.services
            .extensions
            .disable_executable_source(source_kind, source_id, reason)
            .await
    }

    pub(crate) async fn degrade_executable_source(
        &self,
        source_kind: String,
        source_id: String,
        reason: String,
    ) -> anyhow::Result<ExecutableSourceLifecycleEvidence> {
        self.services
            .extensions
            .degrade_executable_source(source_kind, source_id, reason)
            .await
    }

    pub(crate) async fn recover_executable_source(
        &self,
        source_kind: String,
        source_id: String,
    ) -> anyhow::Result<ExecutableSourceLifecycleEvidence> {
        self.services
            .extensions
            .recover_executable_source(source_kind, source_id)
            .await
    }

    pub(crate) async fn record_executable_source_rollback_evidence(
        &self,
        request: ExecutableSourceRollbackEvidenceRequest,
    ) -> anyhow::Result<ExecutableSourceLifecycleEvidence> {
        self.services
            .extensions
            .record_executable_source_rollback_evidence(request)
            .await
    }

    pub(crate) async fn remember_user_memory(
        &self,
        title: String,
        content: String,
    ) -> anyhow::Result<MemorySnapshot> {
        self.services
            .memory
            .remember_user_memory(title, content)
            .await
    }

    pub(crate) async fn remember_workspace_memory(
        &self,
        workspace_id: String,
        title: String,
        content: String,
    ) -> anyhow::Result<MemorySnapshot> {
        self.services
            .memory
            .remember_workspace_memory(workspace_id, title, content)
            .await
    }

    pub(crate) async fn remember_session_memory(
        &self,
        session_id: String,
        source_task_id: Option<String>,
        title: String,
        content: String,
    ) -> anyhow::Result<MemorySnapshot> {
        self.services
            .memory
            .remember_session_memory(session_id, source_task_id, title, content)
            .await
    }

    pub(crate) async fn list_memory_evidence_for_session(
        &self,
        session_id: String,
        limit: usize,
    ) -> anyhow::Result<Vec<MemoryEvidenceSnapshot>> {
        self.services
            .memory
            .list_memory_evidence_for_session(session_id, limit)
            .await
    }

    pub(crate) async fn list_memory_evidence_for_goal(
        &self,
        goal_id: String,
        limit: usize,
    ) -> anyhow::Result<Vec<MemoryEvidenceSnapshot>> {
        self.services
            .memory
            .list_memory_evidence_for_goal(goal_id, limit)
            .await
    }

    pub(crate) async fn list_memory_evidence_for_workspace(
        &self,
        workspace_id: String,
        limit: usize,
    ) -> anyhow::Result<Vec<MemoryEvidenceSnapshot>> {
        self.services
            .memory
            .list_memory_evidence_for_workspace(workspace_id, limit)
            .await
    }

    pub(crate) async fn ingest_memory_evidence_for_test(
        &self,
        session_id: String,
        goal_id: Option<String>,
        source_text: String,
    ) -> anyhow::Result<MemoryEvidenceSnapshot> {
        self.services
            .memory
            .ingest_memory_evidence_for_test(session_id, goal_id, source_text)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn ingest_memory_evidence_from_source(
        &self,
        workspace_id: &str,
        source_text: &str,
        source_kind: MemoryEvidenceSourceKind,
        source_identity: String,
        source_session_id: Option<SessionId>,
        source_task_id: Option<TaskId>,
        source_goal_id: Option<String>,
        source_tool_call_id: Option<String>,
        source_channel_id: Option<String>,
        source_runtime_event_id: Option<String>,
        score: u8,
    ) -> anyhow::Result<zen_agent_domain::MemoryEvidenceIngestReceipt> {
        self.services
            .memory
            .ingest_memory_evidence_from_source(
                workspace_id,
                source_text,
                source_kind,
                source_identity,
                source_session_id,
                source_task_id,
                source_goal_id,
                source_tool_call_id,
                source_channel_id,
                source_runtime_event_id,
                score,
            )
            .await
    }

    pub(crate) async fn link_memory_evidence_chunk_to_goal_memory(
        &self,
        goal_id: &str,
        chunk_id: &str,
    ) -> anyhow::Result<GoalMemoryLinkSnapshot> {
        self.services
            .memory
            .link_memory_evidence_chunk_to_goal_memory(goal_id, chunk_id)
            .await
    }

    pub(crate) async fn attempt_session_memory_write_for_test(
        &self,
        session_id: String,
        task_id: String,
        title: String,
        content: String,
    ) -> anyhow::Result<()> {
        self.services
            .memory
            .attempt_session_memory_write_for_test(session_id, task_id, title, content)
            .await
    }

    pub(crate) async fn active_goal_for_session(
        &self,
        session_id: &SessionId,
    ) -> anyhow::Result<Option<StewardshipGoal>> {
        self.services
            .stewardship
            .active_goal_for_session(session_id)
            .await
    }

    pub(crate) async fn record_goal_memory_link(
        &self,
        goal_id: StewardshipGoalId,
        kind: GoalMemoryLinkKind,
        source_id: String,
        source_description: String,
        dedupe_key: String,
        confidence: u8,
    ) -> anyhow::Result<GoalMemoryLinkSnapshot> {
        self.services
            .stewardship
            .record_goal_memory_link(
                goal_id,
                kind,
                source_id,
                source_description,
                dedupe_key,
                confidence,
            )
            .await
    }

    pub(crate) async fn list_session_tasks(
        &self,
        session_id: String,
    ) -> anyhow::Result<Vec<TaskRuntimeSnapshot>> {
        self.services.task.list_session_tasks(session_id).await
    }

    pub(crate) async fn list_task_events(
        &self,
        task_id: String,
    ) -> anyhow::Result<Vec<TaskEventDeltaSnapshot>> {
        self.services.task.list_task_events(task_id).await
    }

    pub(crate) async fn list_task_event_records(
        &self,
        task_id: &TaskId,
    ) -> anyhow::Result<Vec<TaskEventRecord>> {
        self.services.task.list_task_event_records(task_id).await
    }

    pub(crate) async fn list_task_events_after(
        &self,
        task_id: String,
        after_sequence_no: i64,
    ) -> anyhow::Result<Vec<TaskEventDeltaSnapshot>> {
        self.services
            .task
            .list_task_events_after(task_id, after_sequence_no)
            .await
    }

    pub(crate) async fn inspect_task(
        &self,
        task_id: String,
        after_sequence_no: i64,
        limit: usize,
    ) -> anyhow::Result<TaskDiagnosticsSnapshot> {
        let task = self
            .get_task(task_id.clone())
            .await?
            .ok_or_else(|| anyhow!("task not found"))?;
        let session_id = SessionId(Uuid::parse_str(&task.session_id)?);
        let latest_approval = match task.latest_approval_request_id.clone() {
            Some(approval_id) => self.get_approval_request(approval_id).await?,
            None => None,
        };
        let background_jobs = self.list_task_background_jobs(task_id.clone()).await?;
        let tool_calls = self.list_task_tool_calls(task_id.clone()).await?;
        let task_events = self
            .list_task_events_after(task_id, after_sequence_no)
            .await?
            .into_iter()
            .take(limit)
            .collect();
        let session_runtime_events =
            RuntimeEventJournal::list(&*self.services.session, &session_id).await?;

        Ok(build_task_diagnostics_snapshot(
            task,
            latest_approval,
            background_jobs,
            tool_calls,
            task_events,
            &session_runtime_events,
        ))
    }

    pub(crate) async fn transition_task_record(
        &self,
        task: TaskRecord,
        next: zen_agent_domain::TaskLifecycleState,
        reason: &str,
    ) -> anyhow::Result<TaskRecord> {
        self.services
            .task
            .transition_record(task, next, reason)
            .await
    }

    pub(crate) async fn apply_recommended_task_transition(
        &self,
        session_id: &zen_agent_domain::SessionId,
        task: TaskRecord,
        recommendation: TaskTransitionRecommendation,
        next_sequence_no: i64,
    ) -> anyhow::Result<RuntimeTaskTransitionOutcome> {
        crate::app::contracts::TaskCommands::apply_runtime_transition(
            &*self.services.task,
            session_id,
            task,
            recommendation.next,
            recommendation.reason,
            next_sequence_no,
        )
        .await
    }

    pub(crate) async fn apply_tool_transition_intent(
        &self,
        intent: ToolTaskTransitionIntent,
    ) -> anyhow::Result<TaskExecutionState> {
        let task = match intent {
            ToolTaskTransitionIntent::MarkToolRequested {
                session_id,
                task,
                next_sequence_no,
            } => {
                crate::app::contracts::TaskCommands::mark_tool_requested_with_runtime_event(
                    &*self.services.task,
                    &session_id,
                    task,
                    next_sequence_no,
                )
                .await?
                .task
            }
            ToolTaskTransitionIntent::MarkToolRequestedWithoutRuntimeEvent { task } => {
                crate::app::contracts::TaskCommands::mark_tool_requested(&*self.services.task, task)
                    .await?
                    .task
            }
            ToolTaskTransitionIntent::MarkToolFailed {
                session_id,
                task,
                reason,
                next_sequence_no,
            } => {
                crate::app::contracts::TaskCommands::mark_tool_failed(
                    &*self.services.task,
                    &session_id,
                    task,
                    reason,
                    next_sequence_no,
                )
                .await?
                .task
            }
            ToolTaskTransitionIntent::MarkTaskFailed { task, reason } => {
                crate::app::contracts::TaskCommands::mark_task_failed(
                    &*self.services.task,
                    task,
                    reason,
                )
                .await?
                .task
            }
        };
        Ok(TaskExecutionState { task })
    }

    pub(crate) async fn create_prompt_task(
        &self,
        session: &SessionRecord,
        prompt_text: String,
        reserved_task_id: Option<TaskId>,
        turn_id: String,
    ) -> anyhow::Result<TaskRecord> {
        Ok(crate::app::contracts::TaskCommands::create_prompt_task(
            &*self.services.task,
            session,
            prompt_text,
            reserved_task_id,
            turn_id,
        )
        .await?
        .task)
    }

    pub(crate) async fn get_approval_request(
        &self,
        approval_request_id: String,
    ) -> anyhow::Result<Option<ApprovalRequestSnapshot>> {
        self.services
            .task
            .get_approval_request(approval_request_id)
            .await
    }

    pub(crate) async fn remember_approval_decision_for_test(
        &self,
        pattern_key: String,
        note: String,
    ) -> anyhow::Result<()> {
        let store = self
            .options()
            .legacy_approval_store_for_test
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("legacy fixture store unavailable"))?;
        zen_agent_ports::ApprovalRequestStorePort::remember_approval_decision(
            store,
            zen_agent_domain::RememberedApprovalDecision {
                remembered_approval_id: Uuid::new_v4().to_string(),
                profile_id: "local".to_owned(),
                pattern_key,
                decision: "APPROVED".to_owned(),
                note,
                created_at: time::OffsetDateTime::now_utc(),
            },
        )
        .await?;
        Ok(())
    }

    pub(crate) async fn list_remembered_approvals(
        &self,
    ) -> anyhow::Result<Vec<RememberedApprovalDecisionSnapshot>> {
        self.services.task.list_remembered_approvals().await
    }

    pub(crate) async fn revoke_remembered_approval(
        &self,
        remembered_approval_id: String,
    ) -> anyhow::Result<bool> {
        self.services
            .task
            .revoke_remembered_approval(remembered_approval_id)
            .await
    }

    pub(crate) async fn get_background_job(
        &self,
        background_job_id: String,
    ) -> anyhow::Result<Option<BackgroundJobSnapshot>> {
        self.services
            .task
            .get_background_job(background_job_id)
            .await
    }

    pub(crate) async fn list_task_background_jobs(
        &self,
        task_id: String,
    ) -> anyhow::Result<Vec<BackgroundJobSnapshot>> {
        self.services.task.list_task_background_jobs(task_id).await
    }

    pub(crate) async fn run_due_background_jobs_once(
        &self,
        now: time::OffsetDateTime,
    ) -> anyhow::Result<SchedulerTickResult> {
        self.services.task.run_due_background_jobs_once(now).await
    }

    pub(crate) async fn enqueue_memory_archivist_for_test(
        &self,
        session_id: String,
        workspace_id: String,
    ) -> anyhow::Result<BackgroundJobSnapshot> {
        self.services
            .task
            .enqueue_memory_archivist_for_test(session_id, workspace_id)
            .await
    }

    pub(crate) async fn cancel_task_for_owner(
        &self,
        owner: zen_agent_domain::UserId,
        task_id: String,
        note: String,
    ) -> anyhow::Result<TaskRuntimeSnapshot> {
        self.services
            .task
            .cancel_task_for_owner(owner, task_id, note)
            .await
    }
    pub(crate) async fn cancel_task(
        &self,
        task_id: String,
        note: String,
    ) -> anyhow::Result<TaskRuntimeSnapshot> {
        self.services.task.cancel_task(task_id, note).await
    }

    pub(crate) async fn resolve_approval_response(
        &self,
        input: crate::app::core_types::ApprovalResponseResolutionInput,
    ) -> anyhow::Result<crate::app::core_types::ApprovalResponseResolution> {
        let (session_id, turn_id, recoverable_output_task) = self
            .services
            .task
            .approval_turn_binding(&input.approval_request_id)
            .await?;
        let mut turn_context = self
            .turn_cancellations
            .context(&session_id.0.to_string(), &turn_id)?;
        let mut recovered = false;
        if turn_context.is_none() {
            if let Some(task_id) = recoverable_output_task {
                turn_context = Some(self.turn_cancellations.register(
                    crate::session::cancellation::TurnKey {
                        session_id: session_id.0.to_string(),
                        turn_id: turn_id.clone(),
                    },
                    task_id.0.to_string(),
                )?);
                recovered = true;
            }
        }
        let result = self
            .services
            .task
            .resolve_approval_response(input, turn_context)
            .await;
        if recovered && result.is_err() {
            if let Some(context) = self
                .turn_cancellations
                .context(&session_id.0.to_string(), &turn_id)?
            {
                self.turn_cancellations.abandon(&context);
            }
        }
        result
    }

    pub(crate) async fn complete_resolved_approval_without_tool_continuation(
        &self,
        resolution: crate::app::core_types::ApprovalResponseResolution,
    ) -> anyhow::Result<TaskRecord> {
        self.services
            .task
            .complete_resolved_approval_without_tool_continuation(resolution)
            .await
    }

    pub(crate) async fn expire_pending_approvals(
        &self,
        input: crate::task::api::ExpirePendingApprovalsInput,
    ) -> anyhow::Result<crate::task::api::ApprovalExpirySweepResult> {
        self.services.task.expire_pending_approvals(input).await
    }

    pub(crate) async fn reconcile_fail_closed_approvals(
        &self,
        input: crate::task::api::ExpirePendingApprovalsInput,
    ) -> anyhow::Result<crate::task::api::ApprovalExpirySweepResult> {
        self.services
            .task
            .reconcile_fail_closed_approvals(input)
            .await
    }

    pub(crate) async fn prepare_approved_tool_continuation(
        &self,
        resolution: crate::app::core_types::ApprovalResponseResolution,
    ) -> anyhow::Result<crate::app::core_types::ApprovedToolContinuationPreparation> {
        self.services
            .task
            .prepare_approved_tool_continuation(resolution)
            .await
    }

    pub(crate) async fn register_background_prompt(
        &self,
        session: SessionRecord,
        planned_task: TaskRecord,
        job_type: String,
        payload_json: String,
        sequence_start: i64,
    ) -> anyhow::Result<SubmitPromptResult> {
        self.services
            .task
            .register_background_prompt(
                session,
                planned_task,
                job_type,
                payload_json,
                sequence_start,
            )
            .await
    }

    pub(crate) async fn list_registered_tools(
        &self,
        query: ToolSpecQuery,
    ) -> anyhow::Result<Vec<zen_agent_domain::ToolSpec>> {
        self.services.tool.list_registered_tools(query).await
    }

    pub(crate) async fn list_visible_tools_for_model(
        &self,
    ) -> anyhow::Result<Vec<zen_agent_domain::ToolSpec>> {
        self.services.tool.list_visible_tools_for_model().await
    }

    pub(crate) async fn resolve_visible_tools_for_prompt_mode(
        &self,
        prompt_mode: crate::app::core_types::PromptExecutionMode,
    ) -> anyhow::Result<crate::task::workflow::visible_tools::VisibleToolResolution> {
        self.services.tool.resolve_visible_tools(prompt_mode).await
    }

    #[allow(dead_code)]
    pub(crate) async fn load_prompt_context(
        &self,
        input: PromptContextSourceRequest,
    ) -> anyhow::Result<PromptContextSourceData> {
        self.services.turn.load_prompt_context(input).await
    }

    pub(crate) async fn list_tool_registry_conflicts(
        &self,
    ) -> anyhow::Result<Vec<ToolRegistryConflict>> {
        self.services.tool.list_registry_conflicts().await
    }

    pub(crate) async fn inspect_tool_diagnostics(&self) -> anyhow::Result<ToolDiagnosticsSnapshot> {
        self.services.diagnostics.inspect_tool_diagnostics().await
    }

    pub(crate) async fn inspect_tool_diagnostics_with_mcp_evidence(
        &self,
        mcp_evidence: McpRuntimeDiagnosticsInput,
    ) -> anyhow::Result<ToolDiagnosticsSnapshot> {
        self.services
            .diagnostics
            .inspect_tool_diagnostics_with_mcp_evidence(mcp_evidence)
            .await
    }

    pub(crate) async fn list_task_tool_calls(
        &self,
        task_id: String,
    ) -> anyhow::Result<Vec<ToolCallSnapshot>> {
        self.services.tool.list_task_tool_calls(task_id).await
    }

    pub(crate) async fn execute_tool_runtime_call(
        &self,
        input: crate::app::core_types::ExecuteToolCallInput,
    ) -> anyhow::Result<crate::app::core_types::ToolCallExecutionOutcome> {
        if let Some(failure) = self
            .refresh_mcp_authorization_before_tool_request(&input.tool_call.tool_name)
            .await?
        {
            return Ok(crate::app::core_types::ToolCallExecutionOutcome::Failed(
                failure,
            ));
        }
        crate::app::contracts::ToolRuntime::execute(&*self.services.tool, input).await
    }

    pub(crate) async fn execute_prepared_submit_for_session(
        &self,
        executor: &dyn crate::app::contracts::PromptSubmitExecutor,
        input: crate::app::core_types::PreparedSubmitForSessionInput,
    ) -> anyhow::Result<SubmitPromptResult> {
        self.services
            .prompt_execution
            .execute_prepared_submit_for_session(executor, input)
            .await
    }

    pub(crate) async fn execute_approved_tool_runtime_call(
        &self,
        input: crate::app::core_types::ApprovedToolContinuationInput,
    ) -> anyhow::Result<crate::app::core_types::RegisteredToolExecutionResult> {
        if let Some(failure) = self
            .refresh_mcp_authorization_before_tool_request(&input.tool_name)
            .await?
        {
            return Ok(crate::app::core_types::RegisteredToolExecutionResult::Failed(failure));
        }
        crate::app::contracts::ToolRuntime::execute_approved(&*self.services.tool, input).await
    }

    pub(super) async fn refresh_mcp_authorization_before_tool_request(
        &self,
        tool_name: &str,
    ) -> anyhow::Result<Option<crate::app::core_types::ToolCallFailureOutcome>> {
        let Some(server_id) = mcp_server_id_from_normalized_tool_name(tool_name) else {
            return Ok(None);
        };
        let Some(refresh) = self
            .refresh_mcp_authorization_before_guarded_request(server_id)
            .await?
        else {
            return Ok(None);
        };
        if refresh.state == McpAuthorizationState::Authorized {
            return Ok(None);
        }
        Ok(Some(crate::app::core_types::ToolCallFailureOutcome::new(
            refresh.reason_code,
            Vec::new(),
        )))
    }

    pub(crate) async fn execute_tool_call(
        &self,
        executor: &dyn crate::app::contracts::PromptSubmitExecutor,
        input: crate::app::core_types::ExecuteToolCallInput,
    ) -> anyhow::Result<crate::app::core_types::RegisteredToolCallAppOutcome> {
        self.services
            .prompt_execution
            .execute_tool_call(executor, input)
            .await
    }

    pub(crate) async fn execute_approved_tool_call(
        &self,
        executor: &dyn crate::app::contracts::PromptSubmitExecutor,
        input: crate::app::core_types::ApprovedToolContinuationInput,
    ) -> anyhow::Result<crate::app::core_types::RegisteredToolCallAppOutcome> {
        self.services
            .prompt_execution
            .execute_approved_tool_call(executor, input)
            .await
    }

    pub(crate) async fn apply_recommended_tool_transition(
        &self,
        executor: &dyn crate::app::contracts::PromptSubmitExecutor,
        session_id: &zen_agent_domain::SessionId,
        outcome: &mut crate::app::core_types::RegisteredToolExecutionOutcome,
    ) -> anyhow::Result<()> {
        self.services
            .prompt_execution
            .apply_recommended_tool_transition(executor, session_id, outcome)
            .await
    }
}
