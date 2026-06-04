use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ManagedRuntimeConfig, ManagedRuntimeKind, ManagedRuntimeReasonCode,
    RuntimeResolutionEvidence, RuntimeResolutionSource, RuntimeResolutionState,
    RuntimeSideEffectMode,
};
use zen_agent_ports::{RuntimeResolveRequest, RuntimeResolverPort};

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
