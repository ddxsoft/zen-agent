use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ManagedRuntimeConfig, ManagedRuntimeKind, ManagedRuntimeReasonCode, RuntimeBootstrapEvidence,
    RuntimeResolutionEvidence, RuntimeResolutionSource, RuntimeResolutionState,
    RuntimeSideEffectMode, RuntimeSourcePolicy,
};
use zen_agent_ports::{
    RuntimeBootstrapPort, RuntimeBootstrapRequest, RuntimeResolveRequest, RuntimeResolverPort,
};

struct StubRuntimeResolver;

#[async_trait]
impl RuntimeResolverPort for StubRuntimeResolver {
    async fn resolve_runtime(
        &self,
        request: RuntimeResolveRequest,
    ) -> Result<RuntimeResolutionEvidence> {
        assert_eq!(request.kind, ManagedRuntimeKind::Node);
        assert!(request.config.prefer_system);
        assert!(!request.config.auto_download_fallback);
        Ok(RuntimeResolutionEvidence {
            runtime_kind: request.kind,
            required_version: "22.x".to_owned(),
            resolved_version: Some("v22.11.0".to_owned()),
            source: RuntimeResolutionSource::SystemPath,
            state: RuntimeResolutionState::Ready,
            path_label: Some("system:node".to_owned()),
            cache_key: None,
            checksum_state: None,
            download_source_label: None,
            reason_code: ManagedRuntimeReasonCode::RuntimeReady,
            operator_hint: None,
            side_effects: RuntimeSideEffectMode::None,
        })
    }
}

#[tokio::test]
async fn runtime_resolver_port_returns_side_effect_free_evidence() -> Result<()> {
    let resolver = StubRuntimeResolver;
    let evidence = resolver
        .resolve_runtime(RuntimeResolveRequest {
            kind: ManagedRuntimeKind::Node,
            config: ManagedRuntimeConfig::default(),
        })
        .await?;

    assert_eq!(evidence.source, RuntimeResolutionSource::SystemPath);
    assert_eq!(evidence.side_effects, RuntimeSideEffectMode::None);
    Ok(())
}

struct StubRuntimeBootstrapper;

#[async_trait]
impl RuntimeBootstrapPort for StubRuntimeBootstrapper {
    async fn bootstrap_runtime(
        &self,
        request: RuntimeBootstrapRequest,
    ) -> Result<RuntimeBootstrapEvidence> {
        assert_eq!(request.kind, ManagedRuntimeKind::Node);
        assert!(request.config.auto_download_fallback);
        Ok(RuntimeBootstrapEvidence {
            runtime_kind: request.kind,
            required_version: "22.x".to_owned(),
            resolved_version: Some("v22.11.0".to_owned()),
            state: RuntimeResolutionState::Ready,
            source: RuntimeResolutionSource::ManagedCache,
            cache_key: Some("runtime-node/test-platform/22.x".to_owned()),
            checksum_state: Some("verified".to_owned()),
            download_source_label: Some("fixture:node".to_owned()),
            path_label: Some("managed-cache".to_owned()),
            reason_code: ManagedRuntimeReasonCode::RuntimeReady,
            operator_hint: None,
            side_effects: RuntimeSideEffectMode::Download,
            source_policy_state: Some("allowed".to_owned()),
            source_policy_reason_code: Some("runtime.source_policy.allowed".to_owned()),
            source_policy_label: Some("mirror:fixture".to_owned()),
        })
    }
}

#[tokio::test]
async fn runtime_bootstrap_port_is_explicit_and_side_effecting() -> Result<()> {
    let mut config = ManagedRuntimeConfig::default();
    config.auto_download_fallback = true;
    config.node.download_source = Some("fixture:node".to_owned());
    config.node.checksum = Some("sha256:test".to_owned());

    let evidence = StubRuntimeBootstrapper
        .bootstrap_runtime(RuntimeBootstrapRequest {
            kind: ManagedRuntimeKind::Node,
            config,
            source_policy: RuntimeSourcePolicy {
                enabled: false,
                offline_mode: false,
                allowlist: Vec::new(),
            },
        })
        .await?;

    assert_eq!(evidence.side_effects, RuntimeSideEffectMode::Download);
    assert_eq!(evidence.source, RuntimeResolutionSource::ManagedCache);
    Ok(())
}
