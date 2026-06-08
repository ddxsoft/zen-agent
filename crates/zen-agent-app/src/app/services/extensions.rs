use std::sync::Arc;

use zen_agent_ports::{
    ExtensionCatalogPort, McpClientPort, McpOperatorStorePort, RemoteRegistryCatalogPort,
    RemoteRegistryEvidenceStorePort, RemoteRegistryReviewStorePort, SkillPackageStateStorePort,
};

#[derive(Clone)]
pub(crate) struct ExtensionServiceDeps {
    pub catalog: Arc<dyn ExtensionCatalogPort>,
    pub package_state: Arc<dyn SkillPackageStateStorePort>,
    pub mcp_client: Option<Arc<dyn McpClientPort>>,
    pub mcp_operator_store: Option<Arc<dyn McpOperatorStorePort>>,
    pub remote_registry_catalog: Option<Arc<dyn RemoteRegistryCatalogPort>>,
    pub remote_registry_evidence: Option<Arc<dyn RemoteRegistryEvidenceStorePort>>,
    pub remote_registry_review: Option<Arc<dyn RemoteRegistryReviewStorePort>>,
}

#[derive(Clone)]
pub(crate) struct ExtensionService {
    deps: ExtensionServiceDeps,
}

impl ExtensionService {
    pub(crate) fn new(deps: ExtensionServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) const fn service_name(&self) -> &'static str {
        "extensions"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let optional_count = [
            self.deps.mcp_client.is_some(),
            self.deps.mcp_operator_store.is_some(),
            self.deps.remote_registry_catalog.is_some(),
            self.deps.remote_registry_evidence.is_some(),
            self.deps.remote_registry_review.is_some(),
        ]
        .into_iter()
        .filter(|configured| *configured)
        .count();
        let _ = (&self.deps.catalog, &self.deps.package_state);
        2 + optional_count
    }
}
