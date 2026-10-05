use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ExecutableSourceLifecycleEvidence, ExecutableSourceLifecycleSnapshot, McpCatalogSnapshot,
    McpServerOperatorSnapshot,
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
    async fn discover_mcp_registry(
        &self,
        request: McpRegistryDiscoverRequest,
    ) -> Result<McpRegistryDiscoverSnapshot>;
    async fn inspect_mcp_registry_candidate(
        &self,
        candidate_id: String,
    ) -> Result<McpRegistryCandidateSnapshot>;
    async fn approve_mcp_registry_candidate(
        &self,
        request: McpRegistryApproveRequest,
    ) -> Result<McpRegistryDraftSnapshot>;
    async fn revoke_mcp_registry_candidate(
        &self,
        candidate_id: String,
    ) -> Result<McpRegistryCandidateSnapshot>;
    async fn inspect_mcp_registry_draft(
        &self,
        candidate_id: String,
        draft_digest: String,
    ) -> Result<Option<McpRegistryDraftSnapshot>>;
    async fn apply_mcp_registry_draft(
        &self,
        request: McpRegistryApplyRequest,
    ) -> Result<McpRegistryApplySnapshot>;
    async fn list_mcp_servers_for_operator(&self) -> Result<Vec<McpServerOperatorSnapshot>>;
    async fn inspect_mcp_server_for_operator(
        &self,
        server_id: String,
    ) -> Result<McpServerOperatorSnapshot>;
    async fn enable_mcp_server_for_operator(
        &self,
        server_id: String,
    ) -> Result<McpServerOperatorSnapshot>;
    async fn disable_mcp_server_for_operator(
        &self,
        server_id: String,
        disabled_reason: Option<String>,
    ) -> Result<McpServerOperatorSnapshot>;
    async fn current_mcp_catalog_snapshot_for_operator(
        &self,
        server_id: String,
    ) -> Result<Option<McpCatalogSnapshot>>;
    async fn list_extensions(&self) -> Result<ExtensionsCatalogSnapshot>;
    async fn refresh_remote_registry(
        &self,
        registry_id: String,
    ) -> Result<RemoteRegistryRefreshSnapshot>;
    async fn list_remote_registries(&self) -> Result<Vec<RemoteRegistrySourceOperatorSnapshot>>;
    async fn inspect_remote_registry(
        &self,
        registry_id: String,
    ) -> Result<Option<RemoteRegistrySourceOperatorSnapshot>>;
    async fn list_remote_catalog_entries(
        &self,
        registry_id: String,
    ) -> Result<Vec<RemoteCatalogEntryOperatorSnapshot>>;
    async fn inspect_remote_catalog_entry(
        &self,
        registry_id: String,
        entry_id: String,
    ) -> Result<Option<RemoteCatalogEntryOperatorSnapshot>>;
    async fn list_skill_catalog(
        &self,
        request: ListSkillCatalogRequest,
    ) -> Result<SkillCatalogProjection>;
    async fn explain_skill_catalog(
        &self,
        request: ExplainSkillCatalogRequest,
    ) -> Result<SkillCatalogExplainSnapshot>;
    async fn create_skill_package(
        &self,
        request: crate::CreateSkillPackageRequest,
    ) -> Result<crate::SkillAuthoringCreateSnapshot>;
    async fn check_skill_package(
        &self,
        request: crate::CheckSkillPackageRequest,
    ) -> Result<crate::SkillAuthoringCheckSnapshot>;
    async fn dry_run_skill_package(
        &self,
        request: crate::DryRunSkillPackageRequest,
    ) -> Result<crate::SkillAuthoringDryRunSnapshot>;
    async fn preview_skill_daily_plan(
        &self,
        request: PreviewSkillDailyPlanRequest,
    ) -> Result<SkillDailyPlanSnapshot>;
    async fn recommend_skills(
        &self,
        request: RecommendSkillsRequest,
    ) -> Result<SkillRecommendationSnapshot>;
    async fn get_session_skill_usage(
        &self,
        request: crate::GetSessionSkillUsageRequest,
    ) -> std::result::Result<crate::SessionSkillUsageSnapshot, crate::SkillUsageError>;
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
    async fn get_session_skill_state(
        &self,
        request: crate::GetSessionSkillStateRequest,
    ) -> std::result::Result<
        crate::SessionSkillStateSnapshot,
        crate::SessionSkillAttachmentServiceError,
    >;
    async fn list_skill_packages(&self) -> Result<Vec<SkillPackageSummarySnapshot>>;
    async fn open_remote_registry_install_review(
        &self,
        registry_id: String,
        entry_id: String,
    ) -> Result<RemoteRegistryInstallReviewSnapshot>;
    async fn approve_remote_registry_install_review(
        &self,
        review_id: String,
        reviewed_by: String,
        review_note: String,
    ) -> Result<RemoteRegistryInstallReviewSnapshot>;
    async fn reject_remote_registry_install_review(
        &self,
        review_id: String,
        reviewed_by: String,
        review_note: String,
    ) -> Result<RemoteRegistryInstallReviewSnapshot>;
    async fn list_remote_registry_staged_proposals(
        &self,
    ) -> Result<Vec<RemoteRegistryStagedProposalSnapshot>>;
    async fn inspect_skill_package(
        &self,
        skill_name: String,
    ) -> Result<SkillPackageInspectSnapshot>;
    async fn view_skill_package_file(
        &self,
        skill_name: String,
        relative_path: String,
    ) -> Result<SkillPackageFileViewSnapshot>;
    async fn disable_skill_package(
        &self,
        skill_name: String,
        reason: Option<String>,
    ) -> Result<SkillPackageStateSnapshot>;
    async fn enable_skill_package(&self, skill_name: String) -> Result<SkillPackageStateSnapshot>;
    async fn explain_skill_package(
        &self,
        skill_name: String,
    ) -> Result<SkillPackageExplanationSnapshot>;
    async fn inspect_skill_package_readiness(&self) -> Result<SkillPackageReadinessSnapshot>;
    async fn inspect_local_executable_source_readiness_checks(
        &self,
    ) -> Result<Vec<ReadinessCheckSnapshot>>;
    async fn list_executable_source_lifecycles(
        &self,
    ) -> Result<Vec<ExecutableSourceLifecycleSnapshot>>;
    async fn inspect_executable_source_lifecycle(
        &self,
        source_kind: String,
        source_id: String,
    ) -> Result<ExecutableSourceLifecycleSnapshot>;
    async fn enable_executable_source(
        &self,
        source_kind: String,
        source_id: String,
    ) -> Result<ExecutableSourceLifecycleEvidence>;
    async fn disable_executable_source(
        &self,
        source_kind: String,
        source_id: String,
        reason: Option<String>,
    ) -> Result<ExecutableSourceLifecycleEvidence>;
    async fn degrade_executable_source(
        &self,
        source_kind: String,
        source_id: String,
        reason: String,
    ) -> Result<ExecutableSourceLifecycleEvidence>;
    async fn recover_executable_source(
        &self,
        source_kind: String,
        source_id: String,
    ) -> Result<ExecutableSourceLifecycleEvidence>;
    async fn record_executable_source_rollback_evidence(
        &self,
        request: ExecutableSourceRollbackEvidenceRequest,
    ) -> Result<ExecutableSourceLifecycleEvidence>;
}

#[derive(Clone, Copy)]
pub struct ExtensionsAppService<'a> {
    runtime: &'a dyn ExtensionsRuntimeBoundary,
}

impl<'a> ExtensionsAppService<'a> {
    pub(crate) fn new(runtime: &'a dyn ExtensionsRuntimeBoundary) -> Self {
        Self { runtime }
    }

    pub async fn discover_mcp_registry(
        &self,
        request: McpRegistryDiscoverRequest,
    ) -> Result<McpRegistryDiscoverSnapshot> {
        self.runtime.discover_mcp_registry(request).await
    }

    pub async fn inspect_mcp_registry_candidate(
        &self,
        candidate_id: String,
    ) -> Result<McpRegistryCandidateSnapshot> {
        self.runtime
            .inspect_mcp_registry_candidate(candidate_id)
            .await
    }

    pub async fn approve_mcp_registry_candidate(
        &self,
        request: McpRegistryApproveRequest,
    ) -> Result<McpRegistryDraftSnapshot> {
        self.runtime.approve_mcp_registry_candidate(request).await
    }

    pub async fn revoke_mcp_registry_candidate(
        &self,
        candidate_id: String,
    ) -> Result<McpRegistryCandidateSnapshot> {
        self.runtime
            .revoke_mcp_registry_candidate(candidate_id)
            .await
    }

    pub async fn inspect_mcp_registry_draft(
        &self,
        candidate_id: String,
        draft_digest: String,
    ) -> Result<Option<McpRegistryDraftSnapshot>> {
        self.runtime
            .inspect_mcp_registry_draft(candidate_id, draft_digest)
            .await
    }

    pub async fn apply_mcp_registry_draft(
        &self,
        request: McpRegistryApplyRequest,
    ) -> Result<McpRegistryApplySnapshot> {
        self.runtime.apply_mcp_registry_draft(request).await
    }

    pub async fn list_mcp_servers_for_operator(&self) -> Result<Vec<McpServerOperatorSnapshot>> {
        self.runtime.list_mcp_servers_for_operator().await
    }

    pub async fn inspect_mcp_server_for_operator(
        &self,
        server_id: String,
    ) -> Result<McpServerOperatorSnapshot> {
        self.runtime
            .inspect_mcp_server_for_operator(server_id)
            .await
    }

    pub async fn enable_mcp_server_for_operator(
        &self,
        server_id: String,
    ) -> Result<McpServerOperatorSnapshot> {
        self.runtime.enable_mcp_server_for_operator(server_id).await
    }

    pub async fn disable_mcp_server_for_operator(
        &self,
        server_id: String,
        disabled_reason: Option<String>,
    ) -> Result<McpServerOperatorSnapshot> {
        self.runtime
            .disable_mcp_server_for_operator(server_id, disabled_reason)
            .await
    }

    pub async fn current_mcp_catalog_snapshot_for_operator(
        &self,
        server_id: String,
    ) -> Result<Option<McpCatalogSnapshot>> {
        self.runtime
            .current_mcp_catalog_snapshot_for_operator(server_id)
            .await
    }

    pub async fn list_extensions(&self) -> Result<ExtensionsCatalogSnapshot> {
        self.runtime.list_extensions().await
    }

    pub async fn refresh_remote_registry(
        &self,
        registry_id: String,
    ) -> Result<RemoteRegistryRefreshSnapshot> {
        self.runtime.refresh_remote_registry(registry_id).await
    }

    pub async fn list_remote_registries(
        &self,
    ) -> Result<Vec<RemoteRegistrySourceOperatorSnapshot>> {
        self.runtime.list_remote_registries().await
    }

    pub async fn inspect_remote_registry(
        &self,
        registry_id: String,
    ) -> Result<Option<RemoteRegistrySourceOperatorSnapshot>> {
        self.runtime.inspect_remote_registry(registry_id).await
    }

    pub async fn list_remote_catalog_entries(
        &self,
        registry_id: String,
    ) -> Result<Vec<RemoteCatalogEntryOperatorSnapshot>> {
        self.runtime.list_remote_catalog_entries(registry_id).await
    }

    pub async fn inspect_remote_catalog_entry(
        &self,
        registry_id: String,
        entry_id: String,
    ) -> Result<Option<RemoteCatalogEntryOperatorSnapshot>> {
        self.runtime
            .inspect_remote_catalog_entry(registry_id, entry_id)
            .await
    }

    pub async fn open_remote_registry_install_review(
        &self,
        registry_id: String,
        entry_id: String,
    ) -> Result<RemoteRegistryInstallReviewSnapshot> {
        self.runtime
            .open_remote_registry_install_review(registry_id, entry_id)
            .await
    }

    pub async fn approve_remote_registry_install_review(
        &self,
        review_id: String,
        reviewed_by: String,
        review_note: String,
    ) -> Result<RemoteRegistryInstallReviewSnapshot> {
        self.runtime
            .approve_remote_registry_install_review(review_id, reviewed_by, review_note)
            .await
    }

    pub async fn reject_remote_registry_install_review(
        &self,
        review_id: String,
        reviewed_by: String,
        review_note: String,
    ) -> Result<RemoteRegistryInstallReviewSnapshot> {
        self.runtime
            .reject_remote_registry_install_review(review_id, reviewed_by, review_note)
            .await
    }

    pub async fn list_remote_registry_staged_proposals(
        &self,
    ) -> Result<Vec<RemoteRegistryStagedProposalSnapshot>> {
        self.runtime.list_remote_registry_staged_proposals().await
    }

    pub async fn list_skill_catalog(
        &self,
        request: ListSkillCatalogRequest,
    ) -> Result<SkillCatalogProjection> {
        self.runtime.list_skill_catalog(request).await
    }

    pub async fn explain_skill_catalog(
        &self,
        request: ExplainSkillCatalogRequest,
    ) -> Result<SkillCatalogExplainSnapshot> {
        self.runtime.explain_skill_catalog(request).await
    }

    pub async fn create_skill_package(
        &self,
        request: crate::CreateSkillPackageRequest,
    ) -> Result<crate::SkillAuthoringCreateSnapshot> {
        self.runtime.create_skill_package(request).await
    }
    pub async fn check_skill_package(
        &self,
        request: crate::CheckSkillPackageRequest,
    ) -> Result<crate::SkillAuthoringCheckSnapshot> {
        self.runtime.check_skill_package(request).await
    }
    pub async fn dry_run_skill_package(
        &self,
        request: crate::DryRunSkillPackageRequest,
    ) -> Result<crate::SkillAuthoringDryRunSnapshot> {
        self.runtime.dry_run_skill_package(request).await
    }
    pub async fn preview_skill_daily_plan(
        &self,
        request: PreviewSkillDailyPlanRequest,
    ) -> Result<SkillDailyPlanSnapshot> {
        self.runtime.preview_skill_daily_plan(request).await
    }
    pub async fn recommend_skills(
        &self,
        request: RecommendSkillsRequest,
    ) -> Result<SkillRecommendationSnapshot> {
        self.runtime.recommend_skills(request).await
    }
    pub async fn get_session_skill_usage(
        &self,
        request: crate::GetSessionSkillUsageRequest,
    ) -> std::result::Result<crate::SessionSkillUsageSnapshot, crate::SkillUsageError> {
        self.runtime.get_session_skill_usage(request).await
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
        self.runtime.get_session_skill_state(request).await
    }

    pub async fn list_skill_packages(&self) -> Result<Vec<SkillPackageSummarySnapshot>> {
        self.runtime.list_skill_packages().await
    }

    pub async fn inspect_skill_package(
        &self,
        skill_name: String,
    ) -> Result<SkillPackageInspectSnapshot> {
        self.runtime.inspect_skill_package(skill_name).await
    }

    pub async fn view_skill_package_file(
        &self,
        skill_name: String,
        relative_path: String,
    ) -> Result<SkillPackageFileViewSnapshot> {
        self.runtime
            .view_skill_package_file(skill_name, relative_path)
            .await
    }

    pub async fn disable_skill_package(
        &self,
        skill_name: String,
        reason: Option<String>,
    ) -> Result<SkillPackageStateSnapshot> {
        self.runtime.disable_skill_package(skill_name, reason).await
    }

    pub async fn enable_skill_package(
        &self,
        skill_name: String,
    ) -> Result<SkillPackageStateSnapshot> {
        self.runtime.enable_skill_package(skill_name).await
    }

    pub async fn explain_skill_package(
        &self,
        skill_name: String,
    ) -> Result<SkillPackageExplanationSnapshot> {
        self.runtime.explain_skill_package(skill_name).await
    }

    pub async fn inspect_skill_package_readiness(&self) -> Result<SkillPackageReadinessSnapshot> {
        self.runtime.inspect_skill_package_readiness().await
    }

    pub async fn inspect_local_executable_source_readiness_checks(
        &self,
    ) -> Result<Vec<ReadinessCheckSnapshot>> {
        self.runtime
            .inspect_local_executable_source_readiness_checks()
            .await
    }

    pub async fn list_executable_source_lifecycles(
        &self,
    ) -> Result<Vec<ExecutableSourceLifecycleSnapshot>> {
        self.runtime.list_executable_source_lifecycles().await
    }

    pub async fn inspect_executable_source_lifecycle(
        &self,
        source_kind: String,
        source_id: String,
    ) -> Result<ExecutableSourceLifecycleSnapshot> {
        self.runtime
            .inspect_executable_source_lifecycle(source_kind, source_id)
            .await
    }

    pub async fn enable_executable_source(
        &self,
        source_kind: String,
        source_id: String,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        self.runtime
            .enable_executable_source(source_kind, source_id)
            .await
    }

    pub async fn disable_executable_source(
        &self,
        source_kind: String,
        source_id: String,
        reason: Option<String>,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        self.runtime
            .disable_executable_source(source_kind, source_id, reason)
            .await
    }

    pub async fn degrade_executable_source(
        &self,
        source_kind: String,
        source_id: String,
        reason: String,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        self.runtime
            .degrade_executable_source(source_kind, source_id, reason)
            .await
    }

    pub async fn recover_executable_source(
        &self,
        source_kind: String,
        source_id: String,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        self.runtime
            .recover_executable_source(source_kind, source_id)
            .await
    }

    pub async fn record_executable_source_rollback_evidence(
        &self,
        request: ExecutableSourceRollbackEvidenceRequest,
    ) -> Result<ExecutableSourceLifecycleEvidence> {
        self.runtime
            .record_executable_source_rollback_evidence(request)
            .await
    }
}
