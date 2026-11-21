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
        service::ExtensionsRuntimeBoundary,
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

use super::RuntimeArchitecture;

#[async_trait]
impl ExtensionsRuntimeBoundary for RuntimeArchitecture {
    async fn discover_mcp_registry(
        &self,
        request: McpRegistryDiscoverRequest,
    ) -> anyhow::Result<McpRegistryDiscoverSnapshot> {
        self.extensions_service()
            .discover_mcp_registry(request)
            .await
    }

    async fn inspect_mcp_registry_candidate(
        &self,
        candidate_id: String,
    ) -> anyhow::Result<McpRegistryCandidateSnapshot> {
        self.extensions_service()
            .inspect_mcp_registry_candidate(candidate_id)
            .await
    }

    async fn approve_mcp_registry_candidate(
        &self,
        request: McpRegistryApproveRequest,
    ) -> anyhow::Result<McpRegistryDraftSnapshot> {
        self.extensions_service()
            .approve_mcp_registry_candidate(request)
            .await
    }

    async fn revoke_mcp_registry_candidate(
        &self,
        candidate_id: String,
    ) -> anyhow::Result<McpRegistryCandidateSnapshot> {
        self.extensions_service()
            .revoke_mcp_registry_candidate(candidate_id)
            .await
    }

    async fn inspect_mcp_registry_draft(
        &self,
        candidate_id: String,
        draft_digest: String,
    ) -> anyhow::Result<Option<McpRegistryDraftSnapshot>> {
        self.extensions_service()
            .inspect_mcp_registry_draft(candidate_id, draft_digest)
            .await
    }

    async fn apply_mcp_registry_draft(
        &self,
        request: McpRegistryApplyRequest,
    ) -> anyhow::Result<McpRegistryApplySnapshot> {
        self.extensions_service()
            .apply_mcp_registry_draft(request)
            .await
    }

    async fn list_mcp_servers_for_operator(
        &self,
    ) -> anyhow::Result<Vec<McpServerOperatorSnapshot>> {
        self.extensions_service()
            .list_mcp_servers_for_operator()
            .await
    }

    async fn inspect_mcp_server_for_operator(
        &self,
        server_id: String,
    ) -> anyhow::Result<McpServerOperatorSnapshot> {
        self.extensions_service()
            .inspect_mcp_server_for_operator(&server_id)
            .await
    }

    async fn enable_mcp_server_for_operator(
        &self,
        server_id: String,
    ) -> anyhow::Result<McpServerOperatorSnapshot> {
        self.extensions_service()
            .enable_mcp_server_for_operator(&server_id)
            .await
    }

    async fn disable_mcp_server_for_operator(
        &self,
        server_id: String,
        disabled_reason: Option<String>,
    ) -> anyhow::Result<McpServerOperatorSnapshot> {
        self.extensions_service()
            .disable_mcp_server_for_operator(&server_id, disabled_reason)
            .await
    }

    async fn current_mcp_catalog_snapshot_for_operator(
        &self,
        server_id: String,
    ) -> anyhow::Result<Option<McpCatalogSnapshot>> {
        self.extensions_service()
            .current_mcp_catalog_snapshot_for_operator(&server_id)
            .await
    }

    async fn list_extensions(&self) -> anyhow::Result<ExtensionsCatalogSnapshot> {
        self.extensions_service().list_extensions().await
    }

    async fn refresh_remote_registry(
        &self,
        registry_id: String,
    ) -> anyhow::Result<RemoteRegistryRefreshSnapshot> {
        self.extensions_service()
            .refresh_remote_registry(registry_id)
            .await
    }

    async fn list_remote_registries(
        &self,
    ) -> anyhow::Result<Vec<RemoteRegistrySourceOperatorSnapshot>> {
        self.extensions_service().list_remote_registries().await
    }

    async fn inspect_remote_registry(
        &self,
        registry_id: String,
    ) -> anyhow::Result<Option<RemoteRegistrySourceOperatorSnapshot>> {
        self.extensions_service()
            .inspect_remote_registry(registry_id)
            .await
    }

    async fn list_remote_catalog_entries(
        &self,
        registry_id: String,
    ) -> anyhow::Result<Vec<RemoteCatalogEntryOperatorSnapshot>> {
        self.extensions_service()
            .list_remote_catalog_entries(registry_id)
            .await
    }

    async fn inspect_remote_catalog_entry(
        &self,
        registry_id: String,
        entry_id: String,
    ) -> anyhow::Result<Option<RemoteCatalogEntryOperatorSnapshot>> {
        self.extensions_service()
            .inspect_remote_catalog_entry(registry_id, entry_id)
            .await
    }

    async fn list_skill_catalog(
        &self,
        request: ListSkillCatalogRequest,
    ) -> anyhow::Result<SkillCatalogProjection> {
        self.extensions_service().list_skill_catalog(request).await
    }

    async fn explain_skill_catalog(
        &self,
        request: ExplainSkillCatalogRequest,
    ) -> anyhow::Result<SkillCatalogExplainSnapshot> {
        self.extensions_service()
            .explain_skill_catalog(request)
            .await
    }

    async fn create_skill_package(
        &self,
        request: crate::CreateSkillPackageRequest,
    ) -> anyhow::Result<crate::SkillAuthoringCreateSnapshot> {
        self.extensions_service()
            .create_skill_package(request)
            .await
            .map_err(anyhow::Error::new)
    }

    async fn check_skill_package(
        &self,
        request: crate::CheckSkillPackageRequest,
    ) -> anyhow::Result<crate::SkillAuthoringCheckSnapshot> {
        self.extensions_service()
            .check_skill_package(request)
            .await
            .map_err(anyhow::Error::new)
    }

    async fn dry_run_skill_package(
        &self,
        request: crate::DryRunSkillPackageRequest,
    ) -> anyhow::Result<crate::SkillAuthoringDryRunSnapshot> {
        self.extensions_service()
            .dry_run_skill_package(request)
            .await
            .map_err(anyhow::Error::new)
    }

    async fn preview_skill_daily_plan(
        &self,
        request: PreviewSkillDailyPlanRequest,
    ) -> anyhow::Result<SkillDailyPlanSnapshot> {
        self.extensions_service()
            .preview_skill_daily_plan(request)
            .await
    }

    async fn recommend_skills(
        &self,
        request: RecommendSkillsRequest,
    ) -> anyhow::Result<SkillRecommendationSnapshot> {
        self.extensions_service().recommend_skills(request).await
    }

    async fn get_session_skill_usage(
        &self,
        request: crate::GetSessionSkillUsageRequest,
    ) -> std::result::Result<crate::SessionSkillUsageSnapshot, crate::SkillUsageError> {
        self.extensions_service()
            .get_session_skill_usage(request)
            .await
    }

    async fn prepare_skill_use(
        &self,
        request: crate::PrepareSkillUseRequest,
    ) -> std::result::Result<crate::SkillUseReviewSnapshot, crate::SkillUsageError> {
        RuntimeArchitecture::prepare_skill_use(self, request).await
    }

    async fn confirm_skill_use(
        &self,
        request: crate::ConfirmSkillUseRequest,
    ) -> std::result::Result<crate::SkillUseMutationSnapshot, crate::SkillUsageError> {
        RuntimeArchitecture::confirm_skill_use(self, request).await
    }

    async fn preview_skill_for_session(
        &self,
        request: crate::PreviewSkillForSessionRequest,
    ) -> std::result::Result<crate::SkillPreviewSnapshot, crate::SkillPreviewServiceError> {
        RuntimeArchitecture::preview_skill_for_session(self, request).await
    }

    async fn resolve_skill_attachment_proposal(
        &self,
        request: crate::ResolveSkillAttachmentProposalRequest,
    ) -> std::result::Result<
        crate::SessionSkillMutationSnapshot,
        crate::SessionSkillAttachmentServiceError,
    > {
        RuntimeArchitecture::resolve_skill_attachment_proposal(self, request).await
    }

    async fn attach_session_skill_direct(
        &self,
        request: crate::AttachSessionSkillDirectRequest,
    ) -> std::result::Result<
        crate::SessionSkillMutationSnapshot,
        crate::SessionSkillAttachmentServiceError,
    > {
        RuntimeArchitecture::attach_session_skill_direct(self, request).await
    }

    async fn detach_session_skill(
        &self,
        request: crate::DetachSessionSkillRequest,
    ) -> std::result::Result<
        crate::SessionSkillMutationSnapshot,
        crate::SessionSkillAttachmentServiceError,
    > {
        RuntimeArchitecture::detach_session_skill(self, request).await
    }

    async fn get_session_skill_state(
        &self,
        request: crate::GetSessionSkillStateRequest,
    ) -> std::result::Result<
        crate::SessionSkillStateSnapshot,
        crate::SessionSkillAttachmentServiceError,
    > {
        self.extensions_service()
            .get_session_skill_state(request)
            .await
    }

    async fn list_skill_packages(&self) -> anyhow::Result<Vec<SkillPackageSummarySnapshot>> {
        self.extensions_service().list_skill_packages().await
    }

    async fn open_remote_registry_install_review(
        &self,
        registry_id: String,
        entry_id: String,
    ) -> anyhow::Result<RemoteRegistryInstallReviewSnapshot> {
        self.extensions_service()
            .open_remote_registry_install_review(registry_id, entry_id)
            .await
    }

    async fn approve_remote_registry_install_review(
        &self,
        review_id: String,
        reviewed_by: String,
        review_note: String,
    ) -> anyhow::Result<RemoteRegistryInstallReviewSnapshot> {
        self.extensions_service()
            .approve_remote_registry_install_review(review_id, reviewed_by, review_note)
            .await
    }

    async fn reject_remote_registry_install_review(
        &self,
        review_id: String,
        reviewed_by: String,
        review_note: String,
    ) -> anyhow::Result<RemoteRegistryInstallReviewSnapshot> {
        self.extensions_service()
            .reject_remote_registry_install_review(review_id, reviewed_by, review_note)
            .await
    }

    async fn list_remote_registry_staged_proposals(
        &self,
    ) -> anyhow::Result<Vec<RemoteRegistryStagedProposalSnapshot>> {
        self.extensions_service()
            .list_remote_registry_staged_proposals()
            .await
    }

    async fn inspect_skill_package(
        &self,
        skill_name: String,
    ) -> anyhow::Result<SkillPackageInspectSnapshot> {
        self.extensions_service()
            .inspect_skill_package(skill_name)
            .await
    }

    async fn view_skill_package_file(
        &self,
        skill_name: String,
        relative_path: String,
    ) -> anyhow::Result<SkillPackageFileViewSnapshot> {
        self.extensions_service()
            .view_skill_package_file(skill_name, relative_path)
            .await
    }

    async fn disable_skill_package(
        &self,
        skill_name: String,
        reason: Option<String>,
    ) -> anyhow::Result<SkillPackageStateSnapshot> {
        self.extensions_service()
            .disable_skill_package(skill_name, reason)
            .await
    }

    async fn enable_skill_package(
        &self,
        skill_name: String,
    ) -> anyhow::Result<SkillPackageStateSnapshot> {
        self.extensions_service()
            .enable_skill_package(skill_name)
            .await
    }

    async fn explain_skill_package(
        &self,
        skill_name: String,
    ) -> anyhow::Result<SkillPackageExplanationSnapshot> {
        self.extensions_service()
            .explain_skill_package(skill_name)
            .await
    }

    async fn inspect_skill_package_readiness(
        &self,
    ) -> anyhow::Result<SkillPackageReadinessSnapshot> {
        self.extensions_service()
            .inspect_skill_package_readiness()
            .await
    }

    async fn inspect_local_executable_source_readiness_checks(
        &self,
    ) -> anyhow::Result<Vec<ReadinessCheckSnapshot>> {
        self.extensions_service()
            .inspect_local_executable_source_readiness_checks()
            .await
    }

    async fn list_executable_source_lifecycles(
        &self,
    ) -> anyhow::Result<Vec<ExecutableSourceLifecycleSnapshot>> {
        self.extensions_service()
            .list_executable_source_lifecycles()
            .await
    }

    async fn inspect_executable_source_lifecycle(
        &self,
        source_kind: String,
        source_id: String,
    ) -> anyhow::Result<ExecutableSourceLifecycleSnapshot> {
        self.extensions_service()
            .inspect_executable_source_lifecycle(source_kind, source_id)
            .await
    }

    async fn enable_executable_source(
        &self,
        source_kind: String,
        source_id: String,
    ) -> anyhow::Result<ExecutableSourceLifecycleEvidence> {
        self.extensions_service()
            .enable_executable_source(source_kind, source_id)
            .await
    }

    async fn disable_executable_source(
        &self,
        source_kind: String,
        source_id: String,
        reason: Option<String>,
    ) -> anyhow::Result<ExecutableSourceLifecycleEvidence> {
        self.extensions_service()
            .disable_executable_source(source_kind, source_id, reason)
            .await
    }

    async fn degrade_executable_source(
        &self,
        source_kind: String,
        source_id: String,
        reason: String,
    ) -> anyhow::Result<ExecutableSourceLifecycleEvidence> {
        self.extensions_service()
            .degrade_executable_source(source_kind, source_id, reason)
            .await
    }

    async fn recover_executable_source(
        &self,
        source_kind: String,
        source_id: String,
    ) -> anyhow::Result<ExecutableSourceLifecycleEvidence> {
        self.extensions_service()
            .recover_executable_source(source_kind, source_id)
            .await
    }

    async fn record_executable_source_rollback_evidence(
        &self,
        request: ExecutableSourceRollbackEvidenceRequest,
    ) -> anyhow::Result<ExecutableSourceLifecycleEvidence> {
        self.extensions_service()
            .record_executable_source_rollback_evidence(request)
            .await
    }
}
