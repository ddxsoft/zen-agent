use anyhow::Result;
use zen_agent_domain::{
    ManagedRuntimeConfig, ManagedRuntimeKind, RuntimeBootstrapEvidence, RuntimeResolutionEvidence,
    RuntimeSourcePolicy,
};
use zen_agent_ports::{RuntimeBootstrapPort, RuntimeResolverPort};

use crate::app::services::extensions::ExtensionService;

#[derive(Debug, Clone)]
pub struct ManagedRuntimeBootstrapWorkflowInput {
    pub kind: ManagedRuntimeKind,
    pub config: ManagedRuntimeConfig,
    pub source_policy: RuntimeSourcePolicy,
}

#[derive(Debug, Clone)]
pub struct ManagedRuntimeBootstrapWorkflowOutput {
    pub bootstrap: RuntimeBootstrapEvidence,
    pub resolved: Option<RuntimeResolutionEvidence>,
}

pub async fn run_managed_runtime_bootstrap_workflow(
    bootstrapper: &dyn RuntimeBootstrapPort,
    resolver: &dyn RuntimeResolverPort,
    input: ManagedRuntimeBootstrapWorkflowInput,
) -> Result<ManagedRuntimeBootstrapWorkflowOutput> {
    ExtensionService::run_managed_runtime_bootstrap_workflow(bootstrapper, resolver, input).await
}
