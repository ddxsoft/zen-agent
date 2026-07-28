use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use zen_agent_adapters::{
    EmptyKnowledgeBackendRegistry, KnowledgeBackendRegistration, StaticKnowledgeBackendRegistry,
};
use zen_agent_app::{
    KnowledgeCoordinator, KnowledgeHitPolicy, KnowledgeHitPolicyDecision,
    KnowledgeOperatorCatalogInput, KnowledgeOperatorSourceInput, KnowledgeTrustTier,
    ReadinessRequest, RuntimeKnowledgeDeps, RuntimeKnowledgeOperatorDeps, RuntimeTestBuilder,
};
use zen_agent_domain::{
    KnowledgeAdapterKind, KnowledgeBackendAccessPolicy, KnowledgeBackendCapabilities,
    KnowledgeBackendDescriptor, KnowledgeBackendId, KnowledgeBackendLocation,
    KnowledgeBackendPolicy, KnowledgeBackendSourceScope, KnowledgeDocument,
    KnowledgePromptRetrievalPolicy, KnowledgeQuery, KnowledgeReasonCode, KnowledgeReference,
    KnowledgeSearchResult, KnowledgeTitle, WorkspaceId,
};
use zen_agent_ports::{
    KnowledgeBackendCheckPort, KnowledgeCheckEvidence, KnowledgeCheckLatencyBucket,
    KnowledgeCheckProbe, KnowledgeCheckState, KnowledgeCheckStorePort, KnowledgeRetrieverPort,
};

struct AllowHits;

impl KnowledgeHitPolicy for AllowHits {
    fn evaluate(
        &self,
        _descriptor: &KnowledgeBackendDescriptor,
        _hit: &zen_agent_domain::KnowledgeHit,
    ) -> KnowledgeHitPolicyDecision {
        KnowledgeHitPolicyDecision::Allow {
            trust_tier: KnowledgeTrustTier::Reviewed,
        }
    }
}

struct NeverChecker(AtomicUsize);

#[async_trait]
impl KnowledgeBackendCheckPort for NeverChecker {
    async fn check_backend(
        &self,
        _scope: &zen_agent_domain::KnowledgeRequestScope,
        _backend_id: &KnowledgeBackendId,
    ) -> Result<KnowledgeCheckProbe> {
        self.0.fetch_add(1, Ordering::SeqCst);
        anyhow::bail!("readiness must not invoke active check")
    }
}

struct EmptyCheckStore;

#[async_trait]
impl KnowledgeCheckStorePort for EmptyCheckStore {
    async fn upsert_latest(
        &self,
        evidence: KnowledgeCheckEvidence,
    ) -> Result<KnowledgeCheckEvidence> {
        Ok(evidence)
    }

    async fn latest(
        &self,
        _backend_id: &KnowledgeBackendId,
    ) -> Result<Option<KnowledgeCheckEvidence>> {
        Ok(None)
    }

    async fn list_latest(&self) -> Result<Vec<KnowledgeCheckEvidence>> {
        Ok(Vec::new())
    }
}

struct CachedCheckStore(KnowledgeCheckEvidence);

#[async_trait]
impl KnowledgeCheckStorePort for CachedCheckStore {
    async fn upsert_latest(
        &self,
        _evidence: KnowledgeCheckEvidence,
    ) -> Result<KnowledgeCheckEvidence> {
        Ok(self.0.clone())
    }

    async fn latest(
        &self,
        backend_id: &KnowledgeBackendId,
    ) -> Result<Option<KnowledgeCheckEvidence>> {
        Ok((backend_id == &self.0.backend_id).then(|| self.0.clone()))
    }

    async fn list_latest(&self) -> Result<Vec<KnowledgeCheckEvidence>> {
        Ok(vec![self.0.clone()])
    }
}

struct CountingRetriever(Arc<AtomicUsize>);

#[async_trait]
impl KnowledgeRetrieverPort for CountingRetriever {
    async fn capabilities(&self) -> Result<KnowledgeBackendCapabilities> {
        self.0.fetch_add(1, Ordering::SeqCst);
        anyhow::bail!("readiness must use cached descriptor capabilities")
    }

    async fn search(&self, _query: KnowledgeQuery) -> Result<KnowledgeSearchResult> {
        self.0.fetch_add(1, Ordering::SeqCst);
        anyhow::bail!("readiness must not search")
    }

    async fn fetch(&self, _reference: KnowledgeReference) -> Result<Option<KnowledgeDocument>> {
        self.0.fetch_add(1, Ordering::SeqCst);
        anyhow::bail!("readiness must not fetch")
    }
}

fn capabilities() -> KnowledgeBackendCapabilities {
    KnowledgeBackendCapabilities::new(
        true, false, false, false, true, true, true, 2_048, 4, 4, 32_768,
    )
    .expect("capabilities")
}

async fn invalid_catalog_app(
    root: std::path::PathBuf,
    enabled: bool,
    required: bool,
    prompt_retrieval: KnowledgePromptRetrievalPolicy,
) -> Result<(zen_agent_app::ZenAgentApp, Arc<NeverChecker>)> {
    let registry = Arc::new(EmptyKnowledgeBackendRegistry);
    let coordinator = Arc::new(KnowledgeCoordinator::new(
        registry.clone(),
        Arc::new(AllowHits),
    ));
    let checker = Arc::new(NeverChecker(AtomicUsize::new(0)));
    let deps = RuntimeKnowledgeDeps::new(registry, coordinator, Vec::new())?.with_operator_deps(
        RuntimeKnowledgeOperatorDeps {
            checker: checker.clone(),
            check_store: Arc::new(EmptyCheckStore),
            catalog: Arc::new(KnowledgeOperatorCatalogInput {
                sources: vec![KnowledgeOperatorSourceInput {
                    backend_id: Some(KnowledgeBackendId::new("required-docs").expect("backend id")),
                    source_scope: KnowledgeBackendSourceScope::Workspace,
                    source_label: ".zen-agent/knowledge/required-docs.toml".to_owned(),
                    state: "invalid".to_owned(),
                    final_source: true,
                    shadowed_sources: Vec::new(),
                    enabled: Some(enabled),
                    required: Some(required),
                    prompt_retrieval: Some(prompt_retrieval),
                    reason_code: KnowledgeReasonCode::BackendInvalidConfig,
                }],
                validation_errors: Vec::new(),
            }),
            workspace_id: WorkspaceId("operator-workspace".to_owned()),
            authorization_root: root,
        },
    )?;
    let app = RuntimeTestBuilder::sqlite()
        .with_knowledge_deps(deps)
        .build_app()
        .await?;
    Ok((app, checker))
}

#[tokio::test]
async fn no_config_readiness_is_ready_and_side_effect_free() -> Result<()> {
    let app = RuntimeTestBuilder::sqlite().build_app().await?;

    let typed = app
        .knowledge_readiness_for_operator(OffsetDateTime::now_utc())
        .await?;
    assert_eq!(typed.state, "ready");
    assert_eq!(typed.reason_code, "knowledge.backend.none_configured");
    assert_eq!(typed.side_effects, "none");

    let aggregate = app.get_readiness(ReadinessRequest::default()).await?;
    let knowledge = aggregate
        .checks
        .iter()
        .find(|check| check.category == "knowledge")
        .expect("knowledge readiness check");
    assert_eq!(knowledge.state, "ready");
    assert_eq!(knowledge.reason_code, "knowledge.backend.none_configured");
    Ok(())
}

#[tokio::test]
async fn invalid_required_automatic_backend_blocks_without_active_check() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = std::fs::canonicalize(temp.path())?;
    let registry = Arc::new(EmptyKnowledgeBackendRegistry);
    let coordinator = Arc::new(KnowledgeCoordinator::new(
        registry.clone(),
        Arc::new(AllowHits),
    ));
    let checker = Arc::new(NeverChecker(AtomicUsize::new(0)));
    let deps = RuntimeKnowledgeDeps::new(registry, coordinator, Vec::new())?.with_operator_deps(
        RuntimeKnowledgeOperatorDeps {
            checker: checker.clone(),
            check_store: Arc::new(EmptyCheckStore),
            catalog: Arc::new(KnowledgeOperatorCatalogInput {
                sources: vec![KnowledgeOperatorSourceInput {
                    backend_id: Some(KnowledgeBackendId::new("required-docs").expect("backend id")),
                    source_scope: KnowledgeBackendSourceScope::Workspace,
                    source_label: ".zen-agent/knowledge/required-docs.toml".to_owned(),
                    state: "invalid".to_owned(),
                    final_source: true,
                    shadowed_sources: Vec::new(),
                    enabled: Some(true),
                    required: Some(true),
                    prompt_retrieval: Some(KnowledgePromptRetrievalPolicy::Automatic),
                    reason_code: KnowledgeReasonCode::BackendInvalidConfig,
                }],
                validation_errors: Vec::new(),
            }),
            workspace_id: WorkspaceId("operator-workspace".to_owned()),
            authorization_root: root,
        },
    )?;
    let app = RuntimeTestBuilder::sqlite()
        .with_knowledge_deps(deps)
        .build_app()
        .await?;

    let typed = app
        .knowledge_readiness_for_operator(OffsetDateTime::now_utc())
        .await?;
    assert_eq!(typed.state, "blocked");
    assert_eq!(typed.reason_code, "knowledge.backend.invalid_config");
    assert_eq!(typed.blocker_count, 1);
    assert_eq!(checker.0.load(Ordering::SeqCst), 0);

    let aggregate = app.get_readiness(ReadinessRequest::default()).await?;
    let knowledge = aggregate
        .checks
        .iter()
        .find(|check| check.category == "knowledge")
        .expect("knowledge readiness check");
    assert_eq!(knowledge.state, "blocked");
    assert_eq!(checker.0.load(Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn stale_optional_check_is_warning_and_uses_cached_capabilities_only() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = std::fs::canonicalize(temp.path())?;
    let backend_id = KnowledgeBackendId::new("optional-docs").expect("backend id");
    let cached_capabilities = capabilities();
    let descriptor = KnowledgeBackendDescriptor::new(
        backend_id.clone(),
        KnowledgeTitle::new("Optional docs").expect("title"),
        KnowledgeAdapterKind::new("filesystem").expect("adapter kind"),
        KnowledgeBackendPolicy {
            enabled: true,
            required: false,
            prompt_retrieval: KnowledgePromptRetrievalPolicy::Automatic,
        },
        KnowledgeBackendLocation::FilesystemRoot(root.clone()),
        KnowledgeBackendSourceScope::Workspace,
        Vec::new(),
        None,
        KnowledgeBackendAccessPolicy {
            allow_network: false,
            allow_local_process: false,
        },
        cached_capabilities.clone(),
    )?;
    let retriever_calls = Arc::new(AtomicUsize::new(0));
    let registry = Arc::new(StaticKnowledgeBackendRegistry::new(
        vec![KnowledgeBackendRegistration {
            descriptor,
            retriever: Arc::new(CountingRetriever(retriever_calls.clone())),
        }],
        Vec::new(),
    ));
    let coordinator = Arc::new(KnowledgeCoordinator::new(
        registry.clone(),
        Arc::new(AllowHits),
    ));
    let checker = Arc::new(NeverChecker(AtomicUsize::new(0)));
    let now = OffsetDateTime::now_utc();
    let deps = RuntimeKnowledgeDeps::new(registry, coordinator, [backend_id.clone()])?
        .with_operator_deps(RuntimeKnowledgeOperatorDeps {
            checker: checker.clone(),
            check_store: Arc::new(CachedCheckStore(KnowledgeCheckEvidence {
                backend_id: backend_id.clone(),
                state: KnowledgeCheckState::Ready,
                reason_code: KnowledgeReasonCode::BackendCheckReady,
                inspected_count: 1,
                readable_count: 1,
                failure_count: 0,
                latency_bucket: KnowledgeCheckLatencyBucket::Under10Ms,
                checked_at: now - time::Duration::hours(25),
            })),
            catalog: Arc::new(KnowledgeOperatorCatalogInput {
                sources: vec![KnowledgeOperatorSourceInput {
                    backend_id: Some(backend_id),
                    source_scope: KnowledgeBackendSourceScope::Workspace,
                    source_label: ".zen-agent/knowledge/optional-docs.toml".to_owned(),
                    state: "valid".to_owned(),
                    final_source: true,
                    shadowed_sources: Vec::new(),
                    enabled: Some(true),
                    required: Some(false),
                    prompt_retrieval: Some(KnowledgePromptRetrievalPolicy::Automatic),
                    reason_code: KnowledgeReasonCode::BackendCheckReady,
                }],
                validation_errors: Vec::new(),
            }),
            workspace_id: WorkspaceId("operator-workspace".to_owned()),
            authorization_root: root,
        })?;
    let app = RuntimeTestBuilder::sqlite()
        .with_knowledge_deps(deps)
        .build_app()
        .await?;

    let typed = app.knowledge_readiness_for_operator(now).await?;

    assert_eq!(typed.state, "warning");
    assert_eq!(typed.reason_code, "knowledge.backend.check_stale");
    assert_eq!(typed.warning_count, 1);
    assert_eq!(
        typed.backends[0].descriptor.capabilities,
        cached_capabilities
    );
    assert_eq!(retriever_calls.load(Ordering::SeqCst), 0);
    assert_eq!(checker.0.load(Ordering::SeqCst), 0);

    let aggregate = app.get_readiness(ReadinessRequest::default()).await?;
    let knowledge = aggregate
        .checks
        .iter()
        .find(|check| check.category == "knowledge")
        .expect("knowledge readiness check");
    let evidence: serde_json::Value = serde_json::from_str(&knowledge.evidence_json)?;
    assert_eq!(
        evidence["backends"][0]["latest_check"]["checked_at"],
        (now - time::Duration::hours(25)).format(&time::format_description::well_known::Rfc3339)?
    );
    assert_eq!(retriever_calls.load(Ordering::SeqCst), 0);
    assert_eq!(checker.0.load(Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn invalid_disabled_required_backend_warns_only_if_selected() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = std::fs::canonicalize(temp.path())?;
    let (app, checker) =
        invalid_catalog_app(root, false, true, KnowledgePromptRetrievalPolicy::Disabled).await?;

    let typed = app
        .knowledge_readiness_for_operator(OffsetDateTime::now_utc())
        .await?;

    assert_eq!(typed.state, "warning");
    assert_eq!(typed.reason_code, "knowledge.backend.blocked_if_selected");
    assert_eq!(typed.blocker_count, 0);
    assert_eq!(typed.warning_count, 1);
    assert_eq!(checker.0.load(Ordering::SeqCst), 0);
    Ok(())
}
