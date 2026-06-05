use anyhow::Result;
use zen_agent_domain::{
    ManagedRuntimeConfig, ManagedRuntimeKind, RuntimeBootstrapEvidence, RuntimeResolutionEvidence,
};
use zen_agent_ports::{RuntimeResolveRequest, RuntimeResolverPort};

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
    let latest_bootstrap = input.latest_bootstrap;
    let mut statuses = Vec::new();
    for kind in [ManagedRuntimeKind::Node, ManagedRuntimeKind::Python] {
        let evidence = resolver
            .resolve_runtime(RuntimeResolveRequest {
                kind,
                config: input.config.clone(),
            })
            .await?;
        let enabled = match kind {
            ManagedRuntimeKind::Node => input.config.node.enabled,
            ManagedRuntimeKind::Python => input.config.python.enabled,
        };
        statuses.push(status_from_evidence(
            evidence,
            enabled,
            latest_bootstrap
                .iter()
                .find(|bootstrap| bootstrap.runtime_kind == kind),
        ));
    }
    Ok(statuses)
}

fn status_from_evidence(
    evidence: RuntimeResolutionEvidence,
    enabled: bool,
    latest_bootstrap: Option<&RuntimeBootstrapEvidence>,
) -> ManagedRuntimeStatusSnapshot {
    ManagedRuntimeStatusSnapshot {
        runtime_kind: evidence.runtime_kind.as_str().to_owned(),
        enabled,
        required_version: evidence.required_version,
        resolution_state: evidence.state.as_str().to_owned(),
        resolution_source: evidence.source.as_str().to_owned(),
        reason_code: evidence.reason_code.as_str().to_owned(),
        resolved_version: evidence.resolved_version,
        path_label: evidence.path_label,
        cache_key: evidence.cache_key,
        checksum_state: evidence.checksum_state,
        download_source_label: evidence.download_source_label,
        operator_hint: evidence.operator_hint,
        side_effects: evidence.side_effects.as_str().to_owned(),
        latest_bootstrap: latest_bootstrap.map(|bootstrap| ManagedRuntimeLatestBootstrapSummary {
            state: bootstrap.state.as_str().to_owned(),
            reason_code: bootstrap.reason_code.as_str().to_owned(),
            source: bootstrap.source.as_str().to_owned(),
            cache_key: bootstrap.cache_key.clone(),
            checksum_state: bootstrap.checksum_state.clone(),
            download_source_label: bootstrap.download_source_label.clone(),
            path_label: bootstrap.path_label.clone(),
        }),
    }
}
