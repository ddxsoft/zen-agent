use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ExecutableSourceLifecycleEvidence, ExecutableSourceLifecycleSnapshot};

use crate::{
    extensions::{
        lifecycle::ExecutableSourceRollbackEvidenceRequest,
        snapshot::{
            ExtensionsCatalogSnapshot, RemoteCatalogEntryOperatorSnapshot,
            RemoteRegistryInstallReviewSnapshot, RemoteRegistryRefreshSnapshot,
            RemoteRegistrySourceOperatorSnapshot, RemoteRegistryStagedProposalSnapshot,
            SkillPackageExplanationSnapshot, SkillPackageFileViewSnapshot,
            SkillPackageInspectSnapshot, SkillPackageReadinessSnapshot, SkillPackageStateSnapshot,
            SkillPackageSummarySnapshot,
        },
    },
    readiness::snapshot::ReadinessCheckSnapshot,
};

#[async_trait]
pub(crate) trait ExtensionsRuntimeFacade: Send + Sync {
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
pub struct ExtensionsAppService<
    'a,
    S,
    E,
    T,
    TE,
    TC,
    AR,
    BJ,
    N,
    P,
    R,
    X,
    M,
    Y,
    Z,
    Q,
    K,
    H,
    I,
    J,
    L,
    G,
    U,
> {
    runtime: &'a dyn ExtensionsRuntimeFacade,
    _marker: std::marker::PhantomData<(
        S,
        E,
        T,
        TE,
        TC,
        AR,
        BJ,
        N,
        P,
        R,
        X,
        M,
        Y,
        Z,
        Q,
        K,
        H,
        I,
        J,
        L,
        G,
        U,
    )>,
}

impl<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
    ExtensionsAppService<'a, S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
{
    pub(crate) fn new(runtime: &'a dyn ExtensionsRuntimeFacade) -> Self {
        Self {
            runtime,
            _marker: std::marker::PhantomData,
        }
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
