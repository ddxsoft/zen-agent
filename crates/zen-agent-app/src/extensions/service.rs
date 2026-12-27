use crate::app::services::extensions::ExtensionService;
use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ExecutableSourceLifecycleEvidence, ExecutableSourceLifecycleSnapshot, McpCatalogSnapshot,
    McpServerOperatorSnapshot, McpToolGrant,
};

use crate::{
    extensions::{
        catalog_projection::{ExplainSkillCatalogRequest, ListSkillCatalogRequest},
        catalog_snapshot::{SkillCatalogExplainSnapshot, SkillCatalogProjection},
        lifecycle::ExecutableSourceRollbackEvidenceRequest,
        skill_daily_plan::{PreviewSkillDailyPlanRequest, SkillDailyPlanSnapshot},
        skill_recommendation::{RecommendSkillsRequest, SkillRecommendationSnapshot},
        snapshot::{
            ExtensionsCatalogSnapshot, McpRegistryApplyRequest, McpRegistryApplySnapshot,
            McpRegistryApproveRequest, McpRegistryCandidateSnapshot, McpRegistryDiscoverRequest,
            McpRegistryDiscoverSnapshot, McpRegistryDraftSnapshot,
            RemoteCatalogEntryOperatorSnapshot, RemoteRegistryInstallReviewSnapshot,
            RemoteRegistryRefreshSnapshot, RemoteRegistrySourceOperatorSnapshot,
            RemoteRegistryStagedProposalSnapshot, SkillPackageExplanationSnapshot,
            SkillPackageFileViewSnapshot, SkillPackageInspectSnapshot,
            SkillPackageReadinessSnapshot, SkillPackageStateSnapshot, SkillPackageSummarySnapshot,
        },
    },
    readiness::snapshot::ReadinessCheckSnapshot,
};

#[async_trait]
pub(crate) trait ExtensionsRuntimeBoundary: Send + Sync {
    async fn prepare_skill_use(
        &self,
        request: crate::PrepareSkillUseRequest,
    ) -> std::result::Result<crate::SkillUseReviewSnapshot, crate::SkillUsageError>;
    async fn confirm_skill_use(
        &self,
        request: crate::ConfirmSkillUseRequest,
    ) -> std::result::Result<crate::SkillUseMutationSnapshot, crate::SkillUsageError>;
    async fn preview_skill_for_session(
        &self,
        request: crate::PreviewSkillForSessionRequest,
    ) -> std::result::Result<crate::SkillPreviewSnapshot, crate::SkillPreviewServiceError>;
    async fn resolve_skill_attachment_proposal(
        &self,
        request: crate::ResolveSkillAttachmentProposalRequest,
    ) -> std::result::Result<
        crate::SessionSkillMutationSnapshot,
        crate::SessionSkillAttachmentServiceError,
    >;
    async fn attach_session_skill_direct(
        &self,
        request: crate::AttachSessionSkillDirectRequest,
    ) -> std::result::Result<
        crate::SessionSkillMutationSnapshot,
        crate::SessionSkillAttachmentServiceError,
    >;
    async fn detach_session_skill(
        &self,
        request: crate::DetachSessionSkillRequest,
    ) -> std::result::Result<
        crate::SessionSkillMutationSnapshot,
        crate::SessionSkillAttachmentServiceError,
    >;
}

#[derive(Clone, Copy)]
pub struct ExtensionsAppService<'a> {
    service: &'a ExtensionService,
    runtime: &'a dyn ExtensionsRuntimeBoundary,
}

impl<'a> ExtensionsAppService<'a> {
    pub(crate) fn new(
        service: &'a ExtensionService,
        runtime: &'a dyn ExtensionsRuntimeBoundary,
    ) -> Self {
        Self { service, runtime }
    }

    pub async fn discover_mcp_registry(
        &self,
        request: McpRegistryDiscoverRequest,
    ) -> Result<McpRegistryDiscoverSnapshot> {
        self.service.discover_mcp_registry(request).await
    }

    pub async fn inspect_mcp_registry_candidate(
        &self,
        candidate_id: String,
    ) -> Result<McpRegistryCandidateSnapshot> {
        self.service
            .inspect_mcp_registry_candidate(candidate_id)
            .await
    }

    pub async fn approve_mcp_registry_candidate(
        &self,
        request: McpRegistryApproveRequest,
    ) -> Result<McpRegistryDraftSnapshot> {
        self.service.approve_mcp_registry_candidate(request).await
    }

    pub async fn revoke_mcp_registry_candidate(
        &self,
        candidate_id: String,
    ) -> Result<McpRegistryCandidateSnapshot> {
        self.service
            .revoke_mcp_registry_candidate(candidate_id)
            .await
    }

    pub async fn inspect_mcp_registry_draft(
        &self,
        candidate_id: String,
        draft_digest: String,
    ) -> Result<Option<McpRegistryDraftSnapshot>> {
        self.service
            .inspect_mcp_registry_draft(candidate_id, draft_digest)
            .await
    }

    pub async fn apply_mcp_registry_draft(
        &self,
        request: McpRegistryApplyRequest,
    ) -> Result<McpRegistryApplySnapshot> {
        self.service.apply_mcp_registry_draft(request).await
    }

    pub async fn list_mcp_servers_for_operator(&self) -> Result<Vec<McpServerOperatorSnapshot>> {
        self.service.list_mcp_servers_for_operator().await
    }

    pub async fn inspect_mcp_server_for_operator(
        &self,
        server_id: String,
    ) -> Result<McpServerOperatorSnapshot> {
        self.service
            .inspect_mcp_server_for_operator(&server_id)
            .await
    }

    pub async fn enable_mcp_server_for_operator(
        &self,
        server_id: String,
    ) -> Result<McpServerOperatorSnapshot> {
        self.service
            .enable_mcp_server_for_operator(&server_id)
            .await
    }

    pub async fn disable_mcp_server_for_operator(
        &self,
        server_id: String,
        disabled_reason: Option<String>,
    ) -> Result<McpServerOperatorSnapshot> {
        self.service
            .disable_mcp_server_for_operator(&server_id, disabled_reason)
            .await
    }

    pub async fn current_mcp_catalog_snapshot_for_operator(
        &self,
        server_id: String,
    ) -> Result<Option<McpCatalogSnapshot>> {
        self.service
            .current_mcp_catalog_snapshot_for_operator(&server_id)
            .await
    }

    pub async fn list_mcp_tool_grants_for_server(
        &self,
        server_id: String,
    ) -> Result<Vec<McpToolGrant>> {
        self.service
            .list_mcp_tool_grants_for_server(&server_id)
            .await
    }

    pub async fn revoke_mcp_tool_grants_for_server(&self, server_id: String) -> Result<usize> {
        self.service
            .revoke_mcp_tool_grants_for_server(&server_id)
            .await
    }

    pub async fn revoke_mcp_tool_grant(
        &self,
        server_id: String,
        normalized_tool_name: String,
    ) -> Result<bool> {
        self.service
            .revoke_mcp_tool_grant(&server_id, &normalized_tool_name)
            .await
    }

    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub async fn record_approved_stdio_catalog_snapshot_for_test(
        &self,
        server_id: String,
        raw_tools: Vec<zen_agent_ports::McpToolDescriptor>,
    ) -> Result<()> {
        self.service
            .record_approved_stdio_catalog_snapshot_for_test(&server_id, raw_tools)
            .await
    }

    pub async fn list_extensions(&self) -> Result<ExtensionsCatalogSnapshot> {
        self.service.list_extensions().await
    }

    pub async fn refresh_remote_registry(
        &self,
        registry_id: String,
    ) -> Result<RemoteRegistryRefreshSnapshot> {
        self.service.refresh_remote_registry(registry_id).await
    }

    pub async fn list_remote_registries(
        &self,
    ) -> Result<Vec<RemoteRegistrySourceOperatorSnapshot>> {
        self.service.list_remote_registries().await
    }

    pub async fn inspect_remote_registry(
        &self,
        registry_id: String,
    ) -> Result<Option<RemoteRegistrySourceOperatorSnapshot>> {
        self.service.inspect_remote_registry(registry_id).await
    }

    pub async fn list_remote_catalog_entries(
        &self,
        registry_id: String,
    ) -> Result<Vec<RemoteCatalogEntryOperatorSnapshot>> {
        self.service.list_remote_catalog_entries(registry_id).await
    }

    pub async fn inspect_remote_catalog_entry(
        &self,
        registry_id: String,
        entry_id: String,
    ) -> Result<Option<RemoteCatalogEntryOperatorSnapshot>> {
        self.service
            .inspect_remote_catalog_entry(registry_id, entry_id)
            .await
    }

    pub async fn open_remote_registry_install_review(
        &self,
        registry_id: String,
        entry_id: String,
    ) -> Result<RemoteRegistryInstallReviewSnapshot> {
        self.service
            .open_remote_registry_install_review(registry_id, entry_id)
            .await
    }

    pub async fn approve_remote_registry_install_review(
        &self,
        review_id: String,
        reviewed_by: String,
        review_note: String,
    ) -> Result<RemoteRegistryInstallReviewSnapshot> {
        self.service
            .approve_remote_registry_install_review(review_id, reviewed_by, review_note)
            .await
    }

    pub async fn reject_remote_registry_install_review(
        &self,
        review_id: String,
        reviewed_by: String,
        review_note: String,
    ) -> Result<RemoteRegistryInstallReviewSnapshot> {
        self.service
            .reject_remote_registry_install_review(review_id, reviewed_by, review_note)
            .await
    }

    pub async fn list_remote_registry_staged_proposals(
        &self,
    ) -> Result<Vec<RemoteRegistryStagedProposalSnapshot>> {
        self.service.list_remote_registry_staged_proposals().await
    }

    pub async fn list_skill_catalog(
        &self,
        request: ListSkillCatalogRequest,
    ) -> Result<SkillCatalogProjection> {
        self.service.list_skill_catalog(request).await
    }

    pub async fn list_skill_catalog_for_workspace(
        &self,
        workspace_id: &zen_agent_domain::WorkspaceId,
        request: ListSkillCatalogRequest,
    ) -> Result<SkillCatalogProjection> {
        self.service
            .list_skill_catalog_for_workspace(workspace_id, request)
            .await
    }

    pub async fn explain_skill_catalog(
        &self,
        request: ExplainSkillCatalogRequest,
    ) -> Result<SkillCatalogExplainSnapshot> {
        self.service.explain_skill_catalog(request).await
    }

    pub async fn create_skill_package(
        &self,
        request: crate::CreateSkillPackageRequest,
    ) -> Result<crate::SkillAuthoringCreateSnapshot> {
        self.service
            .create_skill_package(request)
            .await
            .map_err(anyhow::Error::new)
    }
    pub async fn check_skill_package(
        &self,
        request: crate::CheckSkillPackageRequest,
    ) -> Result<crate::SkillAuthoringCheckSnapshot> {
        self.service
            .check_skill_package(request)
            .await
            .map_err(anyhow::Error::new)
    }
    pub async fn dry_run_skill_package(
        &self,
        request: crate::DryRunSkillPackageRequest,
    ) -> Result<crate::SkillAuthoringDryRunSnapshot> {
        self.service
            .dry_run_skill_package(request)
            .await
            .map_err(anyhow::Error::new)
    }
    pub async fn preview_skill_daily_plan(
        &self,
        request: PreviewSkillDailyPlanRequest,
    ) -> Result<SkillDailyPlanSnapshot> {
        self.service.preview_skill_daily_plan(request).await
    }
    pub async fn recommend_skills(
        &self,
        request: RecommendSkillsRequest,
    ) -> Result<SkillRecommendationSnapshot> {
        self.service.recommend_skills(request).await
    }

    pub async fn recommend_skills_for_workspace(
        &self,
        workspace_id: &zen_agent_domain::WorkspaceId,
        request: RecommendSkillsRequest,
    ) -> Result<SkillRecommendationSnapshot> {
        self.service
            .recommend_skills_for_workspace(workspace_id, request)
            .await
    }
    pub async fn get_session_skill_usage(
        &self,
        request: crate::GetSessionSkillUsageRequest,
    ) -> std::result::Result<crate::SessionSkillUsageSnapshot, crate::SkillUsageError> {
        self.service.get_session_skill_usage(request).await
    }
    pub async fn get_workspace_skill_usage(
        &self,
        request: crate::GetWorkspaceSkillUsageRequest,
    ) -> std::result::Result<crate::SessionSkillUsageSnapshot, crate::SkillUsageError> {
        self.service.get_workspace_skill_usage(request).await
    }
    pub async fn prepare_skill_use(
        &self,
        request: crate::PrepareSkillUseRequest,
    ) -> std::result::Result<crate::SkillUseReviewSnapshot, crate::SkillUsageError> {
        self.runtime.prepare_skill_use(request).await
    }
    pub async fn confirm_skill_use(
        &self,
        request: crate::ConfirmSkillUseRequest,
    ) -> std::result::Result<crate::SkillUseMutationSnapshot, crate::SkillUsageError> {
        self.runtime.confirm_skill_use(request).await
    }
    pub async fn preview_skill_for_session(
        &self,
        request: crate::PreviewSkillForSessionRequest,
    ) -> std::result::Result<crate::SkillPreviewSnapshot, crate::SkillPreviewServiceError> {
        self.runtime.preview_skill_for_session(request).await
    }

    pub async fn resolve_skill_attachment_proposal(
        &self,
        request: crate::ResolveSkillAttachmentProposalRequest,
    ) -> std::result::Result<
        crate::SessionSkillMutationSnapshot,
        crate::SessionSkillAttachmentServiceError,
    > {
        self.runtime
            .resolve_skill_attachment_proposal(request)
            .await
    }

    pub async fn attach_session_skill_direct(
        &self,
        request: crate::AttachSessionSkillDirectRequest,
    ) -> std::result::Result<
        crate::SessionSkillMutationSnapshot,
        crate::SessionSkillAttachmentServiceError,
    > {
        self.runtime.attach_session_skill_direct(request).await
    }

    pub async fn detach_session_skill(
        &self,
        request: crate::DetachSessionSkillRequest,
    ) -> std::result::Result<
        crate::SessionSkillMutationSnapshot,
        crate::SessionSkillAttachmentServiceError,
    > {
        self.runtime.detach_session_skill(request).await
    }

    pub async fn get_session_skill_state(
        &self,
        request: crate::GetSessionSkillStateRequest,
    ) -> std::result::Result<
        crate::SessionSkillStateSnapshot,
        crate::SessionSkillAttachmentServiceError,
    > {
        self.service.get_session_skill_state(request).await
    }

    pub async fn set_session_skill_stage(
        &self,
        session_id: String,
        stage: Option<String>,
        expected_revision: u64,
    ) -> std::result::Result<
        crate::SessionSkillMutationSnapshot,
        crate::SessionSkillAttachmentServiceError,
    > {
        let session_id = zen_agent_domain::SessionId(
            uuid::Uuid::parse_str(session_id.trim()).map_err(|_| {
                crate::SessionSkillAttachmentServiceError::new(
                    crate::SessionSkillAttachmentServiceErrorKind::InvalidArgument,
                    "skill.session.invalid_id",
                )
            })?,
        );
        let execution = match stage {
            Some(stage) => {
                self.service
                    .set_session_skill_stage(session_id, stage, expected_revision)
                    .await?
            }
            None => {
                self.service
                    .clear_session_skill_stage(session_id, expected_revision)
                    .await?
            }
        };
        Ok(execution.snapshot)
    }

    pub async fn list_skill_packages(&self) -> Result<Vec<SkillPackageSummarySnapshot>> {
        self.service.list_skill_packages().await
    }

    pub async fn inspect_skill_package(
        &self,
        skill_name: String,
    ) -> Result<SkillPackageInspectSnapshot> {
        self.service.inspect_skill_package(skill_name).await
    }

    pub async fn view_skill_package_file(
        &self,
        skill_name: String,
        relative_path: String,
    ) -> Result<SkillPackageFileViewSnapshot> {
        self.service
            .view_skill_package_file(skill_name, relative_path)
            .await
    }

    pub async fn disable_skill_package(
        &self,
        skill_name: String,
        reason: Option<String>,
    ) -> Result<SkillPackageStateSnapshot> {
        self.service.disable_skill_package(skill_name, reason).await
    }

    pub async fn enable_skill_package(
        &self,
        skill_name: String,
    ) -> Result<SkillPackageStateSnapshot> {
        self.service.enable_skill_package(skill_name).await
    }

    pub async fn explain_skill_package(
        &self,
        skill_name: String,
    ) -> Result<SkillPackageExplanationSnapshot> {
        self.service.explain_skill_package(skill_name).await
    }

    pub async fn inspect_skill_package_readiness(&self) -> Result<SkillPackageReadinessSnapshot> {
        self.service.inspect_skill_package_readiness().await
    }

    pub async fn inspect_local_executable_source_readiness_checks(
        &self,
    ) -> Result<Vec<ReadinessCheckSnapshot>> {
        self.service
            .inspect_local_executable_source_readiness_checks()
            .await
    }

    pub async fn list_executable_source_lifecycles(
        &self,
    ) -> Result<Vec<ExecutableSourceLifecycleSnapshot>> {
        self.service.list_executable_source_lifecycles().await
    }

    pub async fn inspect_executable_source_lifecycle(
        &self,
        source_kind: String,
        source_id: String,
    ) -> Result<ExecutableSourceLifecycleSnapshot> {
        self.service
            .inspect_executable_source_lifecycle(source_kind, source_id)
            .await
    }

    pub async fn enable_executable_source(
        &self,
        source_kind: String,
        source_id: String,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        self.service
            .enable_executable_source(source_kind, source_id)
            .await
    }

    pub async fn disable_executable_source(
        &self,
        source_kind: String,
        source_id: String,
        reason: Option<String>,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        self.service
            .disable_executable_source(source_kind, source_id, reason)
            .await
    }

    pub async fn degrade_executable_source(
        &self,
        source_kind: String,
        source_id: String,
        reason: String,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        self.service
            .degrade_executable_source(source_kind, source_id, reason)
            .await
    }

    pub async fn recover_executable_source(
        &self,
        source_kind: String,
        source_id: String,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        self.service
            .recover_executable_source(source_kind, source_id)
            .await
    }

    pub async fn record_executable_source_rollback_evidence(
        &self,
        request: ExecutableSourceRollbackEvidenceRequest,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        self.service
            .record_executable_source_rollback_evidence(request)
            .await
    }
}
