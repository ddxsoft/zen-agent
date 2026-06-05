use anyhow::Result;
use zen_agent_domain::{
    ManagedRuntimeConfig, ManagedRuntimeKind, RuntimeBootstrapEvidence, RuntimeResolutionEvidence,
    RuntimeResolutionState,
};
use zen_agent_ports::{
    RuntimeBootstrapPort, RuntimeBootstrapRequest, RuntimeResolveRequest, RuntimeResolverPort,
};

#[derive(Debug, Clone)]
pub struct ManagedRuntimeBootstrapWorkflowInput {
    pub kind: ManagedRuntimeKind,
    pub config: ManagedRuntimeConfig,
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
    let bootstrap = bootstrapper
        .bootstrap_runtime(RuntimeBootstrapRequest {
            kind: input.kind,
            config: input.config.clone(),
        })
        .await?;

    let resolved = if bootstrap.state == RuntimeResolutionState::Ready {
        Some(
            resolver
                .resolve_runtime(RuntimeResolveRequest {
                    kind: input.kind,
                    config: input.config,
                })
                .await?,
        )
    } else {
        None
    };

    Ok(ManagedRuntimeBootstrapWorkflowOutput {
        bootstrap,
        resolved,
    })
}
