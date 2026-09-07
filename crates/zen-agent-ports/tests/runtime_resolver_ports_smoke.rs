use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ManagedRuntimeConfig, ManagedRuntimeKind, ManagedRuntimeReasonCode, RuntimeBootstrapEvidence,
    RuntimeCacheCleanupEvidence, RuntimeCacheEntrySnapshot, RuntimeCacheLifecycleReasonCode,
    RuntimeCacheManifestStatus, RuntimeCachePruneProposal, RuntimeCacheVerificationState,
    RuntimeResolutionEvidence, RuntimeResolutionSource, RuntimeResolutionState,
    RuntimeSideEffectMode, RuntimeSourcePolicy,
};
use zen_agent_ports::{
    RuntimeBootstrapPort, RuntimeBootstrapRequest, RuntimeCacheCleanupApplyRequest,
    RuntimeCacheLifecycleInspectRequest, RuntimeCacheLifecycleListRequest,
    RuntimeCacheLifecyclePort, RuntimeCacheLifecycleVerifyRequest,
    RuntimeCachePruneProposalRequest, RuntimeResolveRequest, RuntimeResolverPort,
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
    let mut config = ManagedRuntimeConfig {
        auto_download_fallback: true,
        ..Default::default()
    };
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

struct StubRuntimeCacheLifecycle;

#[async_trait]
impl RuntimeCacheLifecyclePort for StubRuntimeCacheLifecycle {
    async fn list_cache_entries(
        &self,
        request: RuntimeCacheLifecycleListRequest,
    ) -> Result<Vec<RuntimeCacheEntrySnapshot>> {
        assert!(request.config.cache_dir.is_some());
        Ok(vec![cache_entry()])
    }

    async fn inspect_cache_entry(
        &self,
        request: RuntimeCacheLifecycleInspectRequest,
    ) -> Result<RuntimeCacheEntrySnapshot> {
        assert_eq!(request.cache_key, "runtime-node/test-platform/22.x");
        Ok(cache_entry())
    }

    async fn verify_cache_entry(
        &self,
        request: RuntimeCacheLifecycleVerifyRequest,
    ) -> Result<RuntimeCacheEntrySnapshot> {
        assert_eq!(request.cache_key, "runtime-node/test-platform/22.x");
        let mut entry = cache_entry();
        entry.verification_state = Some(RuntimeCacheVerificationState::Verified);
        Ok(entry)
    }

    async fn create_prune_proposal(
        &self,
        request: RuntimeCachePruneProposalRequest,
    ) -> Result<RuntimeCachePruneProposal> {
        assert!(request.config.cache_dir.is_some());
        Ok(RuntimeCachePruneProposal {
            proposal_id: "runtime-cache-prune-1".to_owned(),
            dry_run: true,
            entries: vec![cache_entry()],
            reason_code: RuntimeCacheLifecycleReasonCode::CleanupProposed,
            requires_operator_intent: true,
        })
    }

    async fn apply_cleanup(
        &self,
        request: RuntimeCacheCleanupApplyRequest,
    ) -> Result<RuntimeCacheCleanupEvidence> {
        assert!(request.config.cache_dir.is_some());
        assert!(request.proposal.requires_operator_intent);
        Ok(RuntimeCacheCleanupEvidence {
            proposal_id: request.proposal.proposal_id,
            applied: true,
            deleted_cache_keys: vec!["runtime-node/test-platform/22.x".to_owned()],
            skipped_cache_keys: Vec::new(),
            reason_code: RuntimeCacheLifecycleReasonCode::CleanupApplied,
            operator_hint: None,
        })
    }
}

#[tokio::test]
async fn runtime_cache_lifecycle_port_carries_structured_requests() -> Result<()> {
    let port = StubRuntimeCacheLifecycle;
    let config = ManagedRuntimeConfig {
        cache_dir: Some("E:/tmp/runtime-cache".to_owned()),
        ..Default::default()
    };

    let entries = port
        .list_cache_entries(RuntimeCacheLifecycleListRequest {
            config: config.clone(),
        })
        .await?;
    assert_eq!(entries.len(), 1);

    let inspected = port
        .inspect_cache_entry(RuntimeCacheLifecycleInspectRequest {
            config: config.clone(),
            cache_key: "runtime-node/test-platform/22.x".to_owned(),
        })
        .await?;
    assert_eq!(
        inspected.manifest_status,
        RuntimeCacheManifestStatus::Present
    );

    let verified = port
        .verify_cache_entry(RuntimeCacheLifecycleVerifyRequest {
            config: config.clone(),
            cache_key: "runtime-node/test-platform/22.x".to_owned(),
        })
        .await?;
    assert_eq!(
        verified.verification_state,
        Some(RuntimeCacheVerificationState::Verified)
    );

    let proposal = port
        .create_prune_proposal(RuntimeCachePruneProposalRequest {
            config: config.clone(),
        })
        .await?;
    assert!(proposal.dry_run);

    let cleanup = port
        .apply_cleanup(RuntimeCacheCleanupApplyRequest { config, proposal })
        .await?;
    assert!(cleanup.applied);
    assert_eq!(cleanup.deleted_cache_keys.len(), 1);
    Ok(())
}

fn cache_entry() -> RuntimeCacheEntrySnapshot {
    RuntimeCacheEntrySnapshot {
        runtime_kind: ManagedRuntimeKind::Node,
        cache_key: "runtime-node/test-platform/22.x".to_owned(),
        required_version: "22.x".to_owned(),
        resolved_version: Some("v22.11.0".to_owned()),
        manifest_status: RuntimeCacheManifestStatus::Present,
        verification_state: Some(RuntimeCacheVerificationState::Verified),
        checksum_state: Some("verified".to_owned()),
        source_label: Some("mirror:fixture".to_owned()),
        path_label: "managed-cache".to_owned(),
        reason_code: RuntimeCacheLifecycleReasonCode::ChecksumVerified,
        operator_hint: None,
    }
}
