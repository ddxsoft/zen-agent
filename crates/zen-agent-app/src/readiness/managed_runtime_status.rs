use anyhow::Result;
use zen_agent_domain::{ManagedRuntimeConfig, RuntimeBootstrapEvidence};
use zen_agent_ports::RuntimeResolverPort;

use crate::app::services::extensions::ExtensionService;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ManagedRuntimeLatestBootstrapSummary {
    pub state: String,
    pub reason_code: String,
    pub source: String,
    pub cache_key: Option<String>,
    pub checksum_state: Option<String>,
    pub download_source_label: Option<String>,
    pub path_label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedRuntimeStatusSnapshot {
    pub runtime_kind: String,
    pub enabled: bool,
    pub required_version: String,
    pub resolution_state: String,
    pub resolution_source: String,
    pub reason_code: String,
    pub resolved_version: Option<String>,
    pub path_label: Option<String>,
    pub cache_key: Option<String>,
    pub checksum_state: Option<String>,
    pub download_source_label: Option<String>,
    pub operator_hint: Option<String>,
    pub side_effects: String,
    pub latest_bootstrap: Option<ManagedRuntimeLatestBootstrapSummary>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ManagedRuntimeStatusInput {
    pub config: ManagedRuntimeConfig,
    pub latest_bootstrap: Vec<RuntimeBootstrapEvidence>,
}

pub async fn list_managed_runtime_statuses(
    resolver: &dyn RuntimeResolverPort,
    input: ManagedRuntimeStatusInput,
) -> Result<Vec<ManagedRuntimeStatusSnapshot>> {
    ExtensionService::list_managed_runtime_statuses(resolver, input).await
}
