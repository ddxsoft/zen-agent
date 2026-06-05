use anyhow::Result;
use async_trait::async_trait;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use zen_agent_domain::{
    ManagedRuntimeConfig, ManagedRuntimeKind, ManagedRuntimeReasonCode, RuntimeBootstrapEvidence,
    RuntimeResolutionEvidence, RuntimeResolutionSource, RuntimeResolutionState,
    RuntimeSideEffectMode,
};
use zen_agent_ports::{
    RuntimeBootstrapPort, RuntimeBootstrapRequest, RuntimeResolveRequest, RuntimeResolverPort,
};

#[test]
fn runtime_readiness_builder_does_not_call_bootstrap() {
    let calls = Arc::new(AtomicUsize::new(0));
    let _bootstrapper = StubBootstrapper {
        calls: calls.clone(),
        state: RuntimeResolutionState::Ready,
    };

    let check = zen_agent_app::build_managed_runtime_readiness_check_for_test(
        zen_agent_app::ManagedRuntimeReadinessInput {
            runtime_count: 1,
            ready_count: 0,
            setup_needed_count: 1,
            blocked_count: 0,
            reason_codes: vec!["runtime.download_disabled".to_owned()],
            evidence_json: serde_json::json!({
                "runtimes": [{"runtime_kind":"node","state":"download_disabled"}],
                "side_effects":"none"
            })
            .to_string(),
        },
    );

    assert_eq!(check.check_id, "runtime.managed");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(check.evidence_json.contains("\"side_effects\":\"none\""));
}

#[tokio::test]
async fn explicit_bootstrap_workflow_calls_bootstrap_and_resolves_after_success() -> Result<()> {
    let bootstrap_calls = Arc::new(AtomicUsize::new(0));
    let resolve_calls = Arc::new(AtomicUsize::new(0));

    let output = zen_agent_app::run_managed_runtime_bootstrap_workflow(
        &StubBootstrapper {
            calls: bootstrap_calls.clone(),
            state: RuntimeResolutionState::Ready,
        },
        &StubResolver {
            calls: resolve_calls.clone(),
        },
        zen_agent_app::ManagedRuntimeBootstrapWorkflowInput {
            kind: ManagedRuntimeKind::Node,
            config: bootstrap_config(),
        },
    )
    .await?;

    assert_eq!(bootstrap_calls.load(Ordering::SeqCst), 1);
    assert_eq!(resolve_calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        output.bootstrap.side_effects,
        RuntimeSideEffectMode::Download
    );
    assert!(output.resolved.is_some());
    Ok(())
}

#[tokio::test]
async fn explicit_bootstrap_workflow_returns_failure_without_resolving() -> Result<()> {
    let bootstrap_calls = Arc::new(AtomicUsize::new(0));
    let resolve_calls = Arc::new(AtomicUsize::new(0));

    let output = zen_agent_app::run_managed_runtime_bootstrap_workflow(
        &StubBootstrapper {
            calls: bootstrap_calls.clone(),
            state: RuntimeResolutionState::ChecksumFailed,
        },
        &StubResolver {
            calls: resolve_calls.clone(),
        },
        zen_agent_app::ManagedRuntimeBootstrapWorkflowInput {
            kind: ManagedRuntimeKind::Node,
            config: bootstrap_config(),
        },
    )
    .await?;

    assert_eq!(bootstrap_calls.load(Ordering::SeqCst), 1);
    assert_eq!(resolve_calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        output.bootstrap.state,
        RuntimeResolutionState::ChecksumFailed
    );
    assert_eq!(output.bootstrap.checksum_state.as_deref(), Some("missing"));
    assert!(!format!("{:?}", output.bootstrap).contains("C:\\Users"));
    assert!(output.resolved.is_none());
    Ok(())
}

struct StubBootstrapper {
    calls: Arc<AtomicUsize>,
    state: RuntimeResolutionState,
}

#[async_trait]
impl RuntimeBootstrapPort for StubBootstrapper {
    async fn bootstrap_runtime(
        &self,
        request: RuntimeBootstrapRequest,
    ) -> Result<RuntimeBootstrapEvidence> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(RuntimeBootstrapEvidence {
            runtime_kind: request.kind,
            required_version: "22.x".to_owned(),
            resolved_version: (self.state == RuntimeResolutionState::Ready)
                .then(|| "v22.11.0".to_owned()),
            state: self.state,
            source: if self.state == RuntimeResolutionState::Ready {
                RuntimeResolutionSource::ManagedCache
            } else {
                RuntimeResolutionSource::Unresolved
            },
            cache_key: Some("runtime-node/test-platform/22.x".to_owned()),
            checksum_state: Some(if self.state == RuntimeResolutionState::Ready {
                "verified".to_owned()
            } else {
                "missing".to_owned()
            }),
            download_source_label: Some("fixture://node/v22.11.0".to_owned()),
            path_label: Some("managed-cache".to_owned()),
            reason_code: if self.state == RuntimeResolutionState::Ready {
                ManagedRuntimeReasonCode::RuntimeReady
            } else {
                ManagedRuntimeReasonCode::ChecksumFailed
            },
            operator_hint: (self.state != RuntimeResolutionState::Ready)
                .then(|| "Configure a sha256 checksum before bootstrapping runtime.".to_owned()),
            side_effects: RuntimeSideEffectMode::Download,
        })
    }
}

struct StubResolver {
    calls: Arc<AtomicUsize>,
}

#[async_trait]
impl RuntimeResolverPort for StubResolver {
    async fn resolve_runtime(
        &self,
        request: RuntimeResolveRequest,
    ) -> Result<RuntimeResolutionEvidence> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(RuntimeResolutionEvidence {
            runtime_kind: request.kind,
            required_version: "22.x".to_owned(),
            resolved_version: Some("v22.11.0".to_owned()),
            source: RuntimeResolutionSource::ManagedCache,
            state: RuntimeResolutionState::Ready,
            path_label: Some("managed-cache".to_owned()),
            cache_key: Some("runtime-node/test-platform/22.x".to_owned()),
            checksum_state: Some("manifest_present".to_owned()),
            download_source_label: Some("fixture://node/v22.11.0".to_owned()),
            reason_code: ManagedRuntimeReasonCode::RuntimeReady,
            operator_hint: None,
            side_effects: RuntimeSideEffectMode::None,
        })
    }
}

fn bootstrap_config() -> ManagedRuntimeConfig {
    let mut config = ManagedRuntimeConfig::default();
    config.auto_download_fallback = true;
    config.node.download_source = Some("fixture://node/v22.11.0".to_owned());
    config.node.checksum = Some("sha256:test".to_owned());
    config
}
