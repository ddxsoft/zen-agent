use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::{Arc, Mutex},
};

use anyhow::Result;
use async_trait::async_trait;
use time::{Duration, OffsetDateTime};
use zen_agent_adapters::{
    filesystem_knowledge_capabilities, filesystem_knowledge_registration,
    FilesystemKnowledgeBackendChecker, KnowledgeBackendRegistration,
    StaticKnowledgeBackendRegistry,
};
use zen_agent_app::{
    KnowledgeCoordinator, KnowledgeHitPolicy, KnowledgeHitPolicyDecision,
    KnowledgeOperatorCatalogInput, KnowledgeOperatorSearchRequest, KnowledgeOperatorSourceInput,
    KnowledgeServiceErrorKind, KnowledgeTrustTier, RuntimeKnowledgeDeps,
    RuntimeKnowledgeOperatorDeps, RuntimeTestBuilder,
};
use zen_agent_domain::{
    KnowledgeAdapterKind, KnowledgeBackendAccessPolicy, KnowledgeBackendCapabilities,
    KnowledgeBackendDescriptor, KnowledgeBackendId, KnowledgeBackendLocation,
    KnowledgeBackendPolicy, KnowledgeBackendSourceScope, KnowledgeDocument, KnowledgeMetadata,
    KnowledgePromptRetrievalPolicy, KnowledgeQuery, KnowledgeReasonCode, KnowledgeReference,
    KnowledgeRequestOrigin, KnowledgeRequestScope, KnowledgeSearchDiagnostics,
    KnowledgeSearchResult, KnowledgeSearchState, KnowledgeSourceId, KnowledgeTitle, WorkspaceId,
};
use zen_agent_ports::{
    KnowledgeBackendCheckPort, KnowledgeCheckEvidence, KnowledgeCheckLatencyBucket,
    KnowledgeCheckProbe, KnowledgeCheckState, KnowledgeCheckStorePort, KnowledgeRetrieverPort,
};

#[derive(Default)]
struct RecordingCheckStore {
    evidence: Mutex<BTreeMap<KnowledgeBackendId, KnowledgeCheckEvidence>>,
}

#[async_trait]
impl KnowledgeCheckStorePort for RecordingCheckStore {
    async fn upsert_latest(
        &self,
        evidence: KnowledgeCheckEvidence,
    ) -> Result<KnowledgeCheckEvidence> {
        self.evidence
            .lock()
            .expect("check store lock")
            .insert(evidence.backend_id.clone(), evidence.clone());
        Ok(evidence)
    }

    async fn latest(
        &self,
        backend_id: &KnowledgeBackendId,
    ) -> Result<Option<KnowledgeCheckEvidence>> {
        Ok(self
            .evidence
            .lock()
            .expect("check store lock")
            .get(backend_id)
            .cloned())
    }

    async fn list_latest(&self) -> Result<Vec<KnowledgeCheckEvidence>> {
        Ok(self
            .evidence
            .lock()
            .expect("check store lock")
            .values()
            .cloned()
            .collect())
    }
}

struct FailingCheckStore;

#[async_trait]
impl KnowledgeCheckStorePort for FailingCheckStore {
    async fn upsert_latest(
        &self,
        _evidence: KnowledgeCheckEvidence,
    ) -> Result<KnowledgeCheckEvidence> {
        anyhow::bail!("sqlite raw-secret=do-not-expose")
    }

    async fn latest(
        &self,
        _backend_id: &KnowledgeBackendId,
    ) -> Result<Option<KnowledgeCheckEvidence>> {
        anyhow::bail!("sqlite raw-secret=do-not-expose")
    }

    async fn list_latest(&self) -> Result<Vec<KnowledgeCheckEvidence>> {
        anyhow::bail!("sqlite raw-secret=do-not-expose")
    }
}

struct ScopeRecordingChecker {
    scopes: Mutex<Vec<KnowledgeRequestScope>>,
}

struct FailingChecker;

#[async_trait]
impl KnowledgeBackendCheckPort for FailingChecker {
    async fn check_backend(
        &self,
        _scope: &KnowledgeRequestScope,
        _backend_id: &KnowledgeBackendId,
    ) -> Result<KnowledgeCheckProbe> {
        anyhow::bail!("raw-secret=do-not-expose")
    }
}

#[async_trait]
impl KnowledgeBackendCheckPort for ScopeRecordingChecker {
    async fn check_backend(
        &self,
        scope: &KnowledgeRequestScope,
        _backend_id: &KnowledgeBackendId,
    ) -> Result<KnowledgeCheckProbe> {
        self.scopes
            .lock()
            .expect("checker lock")
            .push(scope.clone());
        Ok(KnowledgeCheckProbe {
            state: KnowledgeCheckState::Ready,
            reason_code: KnowledgeReasonCode::BackendCheckReady,
            inspected_count: 1,
            readable_count: 1,
            failure_count: 0,
            latency_bucket: KnowledgeCheckLatencyBucket::Under10Ms,
        })
    }
}

#[derive(Clone)]
struct ZeroMatchRetriever;

#[async_trait]
impl KnowledgeRetrieverPort for ZeroMatchRetriever {
    async fn capabilities(&self) -> Result<KnowledgeBackendCapabilities> {
        Ok(capabilities())
    }

    async fn search(&self, _query: KnowledgeQuery) -> Result<KnowledgeSearchResult> {
        Ok(KnowledgeSearchResult::new(
            Vec::new(),
            KnowledgeSearchDiagnostics {
                backend_request_id: None,
                state: KnowledgeSearchState::ZeroMatch,
                reason_code: KnowledgeReasonCode::SearchZeroMatch,
                message: None,
                candidate_count: 0,
                returned_count: 0,
                truncated: false,
            },
        )?)
    }

    async fn fetch(&self, _reference: KnowledgeReference) -> Result<Option<KnowledgeDocument>> {
        Ok(None)
    }
}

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

fn backend_id(value: &str) -> KnowledgeBackendId {
    KnowledgeBackendId::new(value).expect("backend id")
}

fn capabilities() -> KnowledgeBackendCapabilities {
    KnowledgeBackendCapabilities::new(
        true, false, false, false, true, true, true, 4_096, 8, 8, 65_536,
    )
    .expect("capabilities")
}

fn descriptor(
    root: PathBuf,
    id: &str,
    enabled: bool,
    prompt_retrieval: KnowledgePromptRetrievalPolicy,
) -> KnowledgeBackendDescriptor {
    KnowledgeBackendDescriptor::new(
        backend_id(id),
        KnowledgeTitle::new(format!("{id} docs")).expect("display name"),
        KnowledgeAdapterKind::new("filesystem").expect("adapter kind"),
        KnowledgeBackendPolicy {
            enabled,
            required: false,
            prompt_retrieval,
        },
        KnowledgeBackendLocation::FilesystemRoot(root),
        KnowledgeBackendSourceScope::Workspace,
        Vec::new(),
        None,
        KnowledgeBackendAccessPolicy {
            allow_network: false,
            allow_local_process: false,
        },
        capabilities(),
    )
    .expect("descriptor")
}

fn source(id: &str, final_source: bool) -> KnowledgeOperatorSourceInput {
    KnowledgeOperatorSourceInput {
        backend_id: Some(backend_id(id)),
        source_scope: KnowledgeBackendSourceScope::Workspace,
        source_label: format!(".zen-agent/knowledge/{id}.toml"),
        state: "valid".to_owned(),
        final_source,
        shadowed_sources: if final_source {
            vec![format!("profile/knowledge/{id}.toml")]
        } else {
            Vec::new()
        },
        enabled: Some(true),
        required: Some(false),
        prompt_retrieval: Some(KnowledgePromptRetrievalPolicy::Disabled),
        reason_code: KnowledgeReasonCode::BackendCheckReady,
    }
}

async fn configured_app(
    root: PathBuf,
) -> Result<(
    zen_agent_app::ZenAgentApp,
    Arc<ScopeRecordingChecker>,
    Arc<RecordingCheckStore>,
)> {
    let checker = Arc::new(ScopeRecordingChecker {
        scopes: Mutex::new(Vec::new()),
    });
    let check_store = Arc::new(RecordingCheckStore::default());
    let app = app_with_operator_deps(root, checker.clone(), check_store.clone()).await?;
    Ok((app, checker, check_store))
}

async fn app_with_operator_deps(
    root: PathBuf,
    checker: Arc<dyn KnowledgeBackendCheckPort>,
    check_store: Arc<dyn KnowledgeCheckStorePort>,
) -> Result<zen_agent_app::ZenAgentApp> {
    let registrations = vec![
        KnowledgeBackendRegistration {
            descriptor: descriptor(
                root.clone(),
                "zeta",
                false,
                KnowledgePromptRetrievalPolicy::Disabled,
            ),
            retriever: Arc::new(ZeroMatchRetriever),
        },
        KnowledgeBackendRegistration {
            descriptor: descriptor(
                root.clone(),
                "alpha",
                true,
                KnowledgePromptRetrievalPolicy::Disabled,
            ),
            retriever: Arc::new(ZeroMatchRetriever),
        },
    ];
    let registry = Arc::new(StaticKnowledgeBackendRegistry::new(
        registrations,
        Vec::new(),
    ));
    let coordinator = Arc::new(KnowledgeCoordinator::new(
        registry.clone(),
        Arc::new(AllowHits),
    ));
    let deps = RuntimeKnowledgeDeps::new(
        registry,
        coordinator,
        [backend_id("zeta"), backend_id("alpha")],
    )?
    .with_operator_deps(RuntimeKnowledgeOperatorDeps {
        checker: checker.clone(),
        check_store: check_store.clone(),
        catalog: Arc::new(KnowledgeOperatorCatalogInput {
            sources: vec![source("zeta", true), source("alpha", true)],
            validation_errors: Vec::new(),
        }),
        workspace_id: WorkspaceId("operator-workspace".to_owned()),
        authorization_root: root,
    })?;
    RuntimeTestBuilder::sqlite()
        .with_knowledge_deps(deps)
        .build_app()
        .await
}

async fn filesystem_app(
    backend_root: PathBuf,
    authorization_root: PathBuf,
    operator_root: PathBuf,
    enabled: bool,
) -> Result<zen_agent_app::ZenAgentApp> {
    let mut descriptor = descriptor(
        backend_root,
        "docs",
        enabled,
        KnowledgePromptRetrievalPolicy::Disabled,
    );
    descriptor.capabilities = filesystem_knowledge_capabilities();
    let checker = Arc::new(FilesystemKnowledgeBackendChecker::new(
        descriptor.clone(),
        authorization_root.clone(),
    )?);
    let registration = filesystem_knowledge_registration(descriptor, authorization_root)
        .expect("real filesystem registration");
    let registry = Arc::new(StaticKnowledgeBackendRegistry::new(
        vec![registration],
        Vec::new(),
    ));
    let coordinator = Arc::new(KnowledgeCoordinator::new(
        registry.clone(),
        Arc::new(AllowHits),
    ));
    let mut source = source("docs", true);
    source.enabled = Some(enabled);
    let deps = RuntimeKnowledgeDeps::new(registry, coordinator, [backend_id("docs")])?
        .with_operator_deps(RuntimeKnowledgeOperatorDeps {
            checker,
            check_store: Arc::new(RecordingCheckStore::default()),
            catalog: Arc::new(KnowledgeOperatorCatalogInput {
                sources: vec![source],
                validation_errors: Vec::new(),
            }),
            workspace_id: WorkspaceId("operator-workspace".to_owned()),
            authorization_root: operator_root,
        })?;
    RuntimeTestBuilder::sqlite()
        .with_knowledge_deps(deps)
        .build_app()
        .await
}

fn chinese_search_request() -> KnowledgeOperatorSearchRequest {
    KnowledgeOperatorSearchRequest {
        query_text: "知识库".to_owned(),
        backend_ids: vec![backend_id("docs")],
        source_ids: Vec::new(),
        metadata_filter: KnowledgeMetadata::empty(),
        top_k: 4,
        token_budget: 4_096,
        deadline: OffsetDateTime::now_utc() + Duration::seconds(30),
    }
}

#[tokio::test]
async fn v0220_operator_queries_real_filesystem_through_runtime_and_coordinator() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let docs = temp.path().join("docs");
    std::fs::create_dir(&docs)?;
    std::fs::write(docs.join("a.md"), "# 指南\n知识库支持文档写作。")?;
    std::fs::write(docs.join("b.md"), "# 指南\nRust知识库支持日常编程。")?;
    let app = filesystem_app(
        docs,
        temp.path().to_path_buf(),
        temp.path().to_path_buf(),
        true,
    )
    .await?;
    assert!(app.runtime_options_for_test().knowledge_configured);
    assert_eq!(
        app.check_knowledge_backend_for_operator("docs")
            .await?
            .evidence
            .state,
        KnowledgeCheckState::Ready
    );
    let all = app
        .search_knowledge_for_operator(chinese_search_request())
        .await?;
    assert_eq!(all.hits.len(), 2);
    assert_eq!(all.diagnostics.state, KnowledgeSearchState::Ready);
    assert_eq!(all.diagnostics.ready_backend_count, 1);
    assert_eq!(all.diagnostics.candidate_count, 2);
    assert_eq!(all.diagnostics.citation_count, 2);
    for hit in &all.hits {
        assert_eq!(hit.citation.reference.backend_id, backend_id("docs"));
        assert!(hit.citation.reference.content_digest.is_some());
        assert!(hit.citation.reference.chunk_id.is_some());
        assert!(hit.excerpt.as_str().contains("知识库支持"));
        let mut request = chinese_search_request();
        request.source_ids = vec![hit.citation.reference.source_id.clone()];
        let selected = app.search_knowledge_for_operator(request).await?;
        assert_eq!(selected.hits.len(), 1);
        assert_eq!(selected.hits[0].citation, hit.citation);
        assert_eq!(selected.diagnostics.candidate_count, 1);
    }
    let mut unknown = chinese_search_request();
    unknown.source_ids = vec![KnowledgeSourceId::new("fs-unknown")?];
    let unknown = app.search_knowledge_for_operator(unknown).await?;
    assert!(unknown.hits.is_empty());
    assert_eq!(unknown.diagnostics.state, KnowledgeSearchState::ZeroMatch);
    assert_eq!(unknown.diagnostics.zero_match_backend_count, 1);
    let mut mixed = chinese_search_request();
    mixed.query_text = "RUST知识库".to_owned();
    let mixed = app.search_knowledge_for_operator(mixed).await?;
    assert_eq!(mixed.hits.len(), 2);
    assert_eq!(mixed.hits[0].metadata.as_map()["relative_path"], "b.md");
    let rendered = format!("{all:?}");
    assert!(!rendered.contains(temp.path().to_string_lossy().as_ref()));
    Ok(())
}

#[tokio::test]
async fn v0220_operator_preserves_real_filesystem_degraded_and_timeout_diagnostics() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let docs = temp.path().join("docs");
    std::fs::create_dir(&docs)?;
    std::fs::write(docs.join("guide.md"), "# 指南\n知识库支持检索。")?;
    std::fs::write(docs.join("invalid.txt"), [0xff, 0xfe])?;
    let app = filesystem_app(
        docs,
        temp.path().to_path_buf(),
        temp.path().to_path_buf(),
        true,
    )
    .await?;
    let degraded = app
        .search_knowledge_for_operator(chinese_search_request())
        .await?;
    assert_eq!(degraded.hits.len(), 1);
    assert_eq!(degraded.diagnostics.state, KnowledgeSearchState::Degraded);
    assert_eq!(
        degraded.diagnostics.reason_code,
        KnowledgeReasonCode::SearchDegraded
    );
    assert_eq!(degraded.diagnostics.degraded_backend_count, 1);
    assert_eq!(degraded.diagnostics.zero_match_backend_count, 0);
    assert_eq!(degraded.diagnostics.citation_count, 1);
    assert_eq!(
        degraded.diagnostics.backend_diagnostics[0].state,
        KnowledgeSearchState::Degraded
    );
    let mut expired = chinese_search_request();
    expired.deadline = OffsetDateTime::now_utc() - Duration::seconds(1);
    let timed_out = app.search_knowledge_for_operator(expired).await?;
    assert!(timed_out.hits.is_empty());
    assert_eq!(timed_out.diagnostics.state, KnowledgeSearchState::Degraded);
    assert_eq!(timed_out.diagnostics.timeout_backend_count, 1);
    assert_eq!(timed_out.diagnostics.zero_match_backend_count, 0);
    assert_eq!(
        timed_out.diagnostics.backend_diagnostics[0].state,
        KnowledgeSearchState::Timeout
    );
    assert_eq!(
        timed_out.diagnostics.backend_diagnostics[0].reason_code,
        KnowledgeReasonCode::BackendTimeout
    );
    let rendered = format!("{degraded:?} {timed_out:?}");
    assert!(!rendered.contains("invalid.txt"));
    assert!(!rendered.contains(temp.path().to_string_lossy().as_ref()));
    Ok(())
}

#[tokio::test]
async fn v0220_operator_cannot_expand_real_filesystem_authorization_root() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let outside = tempfile::tempdir()?;
    let docs = temp.path().join("docs");
    std::fs::create_dir(&docs)?;
    std::fs::write(docs.join("guide.md"), "# 指南\n知识库根内秘密不应泄露。")?;
    let app = filesystem_app(
        docs,
        temp.path().to_path_buf(),
        outside.path().to_path_buf(),
        true,
    )
    .await?;
    let denied = app
        .search_knowledge_for_operator(chinese_search_request())
        .await?;
    assert!(denied.hits.is_empty());
    assert_eq!(denied.diagnostics.state, KnowledgeSearchState::Degraded);
    assert_eq!(denied.diagnostics.degraded_backend_count, 1);
    assert_eq!(denied.diagnostics.zero_match_backend_count, 0);
    assert_eq!(
        denied.diagnostics.backend_diagnostics[0].reason_code,
        KnowledgeReasonCode::BackendFailed
    );
    let rendered = format!("{denied:?}");
    assert!(!rendered.contains("根内秘密"));
    assert!(!rendered.contains(temp.path().to_string_lossy().as_ref()));
    assert!(!rendered.contains(outside.path().to_string_lossy().as_ref()));
    Ok(())
}

#[tokio::test]
async fn v0220_operator_rejects_disabled_real_filesystem_backend() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let docs = temp.path().join("docs");
    std::fs::create_dir(&docs)?;
    std::fs::write(docs.join("guide.md"), "# 指南\n知识库支持检索。")?;
    let app = filesystem_app(
        docs,
        temp.path().to_path_buf(),
        temp.path().to_path_buf(),
        false,
    )
    .await?;
    let error = app
        .search_knowledge_for_operator(chinese_search_request())
        .await
        .expect_err("disabled filesystem backend cannot be queried");
    assert_eq!(error.kind, KnowledgeServiceErrorKind::InvalidArgument);
    assert_eq!(error.reason_code, KnowledgeReasonCode::BackendDisabled);
    assert!(!error
        .to_string()
        .contains(temp.path().to_string_lossy().as_ref()));
    Ok(())
}

#[tokio::test]
async fn no_config_list_is_empty() -> Result<()> {
    let app = RuntimeTestBuilder::sqlite().build_app().await?;

    let snapshot = app.list_knowledge_backends_for_operator().await?;

    assert!(snapshot.backends.is_empty());
    assert!(snapshot.sources.is_empty());
    assert!(snapshot.invalid_sources.is_empty());
    Ok(())
}

#[tokio::test]
async fn operator_list_inspect_check_and_search_use_trusted_scope() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = std::fs::canonicalize(temp.path())?;
    let (app, checker, check_store) = configured_app(root.clone()).await?;

    let list = app.list_knowledge_backends_for_operator().await?;
    assert_eq!(
        list.backends
            .iter()
            .map(|item| item.backend_id.as_str())
            .collect::<Vec<_>>(),
        vec!["alpha", "zeta"]
    );

    let disabled = app.inspect_knowledge_backend_for_operator("zeta").await?;
    assert!(!disabled.descriptor.policy.enabled);
    assert_eq!(
        disabled
            .source
            .as_ref()
            .expect("source evidence")
            .source_label,
        ".zen-agent/knowledge/zeta.toml"
    );
    assert_eq!(
        disabled
            .source
            .as_ref()
            .expect("source evidence")
            .shadowed_sources,
        vec!["profile/knowledge/zeta.toml"]
    );

    let check = app.check_knowledge_backend_for_operator("zeta").await?;
    assert_eq!(check.evidence.state, KnowledgeCheckState::Ready);
    assert!(check_store.latest(&backend_id("zeta")).await?.is_some());
    {
        let scopes = checker.scopes.lock().expect("checker lock");
        assert_eq!(scopes.len(), 1);
        assert_eq!(scopes[0].workspace_id().0, "operator-workspace");
        assert_eq!(scopes[0].authorization_root(), root);
        assert_eq!(scopes[0].origin(), KnowledgeRequestOrigin::Operator);
        assert_eq!(
            scopes[0].allowed_backend_ids(),
            &BTreeSet::from([backend_id("alpha"), backend_id("zeta")])
        );
    }

    let search = app
        .search_knowledge_for_operator(KnowledgeOperatorSearchRequest {
            query_text: "bounded query".to_owned(),
            backend_ids: vec![backend_id("alpha")],
            source_ids: Vec::new(),
            metadata_filter: KnowledgeMetadata::empty(),
            top_k: 4,
            token_budget: 256,
            deadline: OffsetDateTime::now_utc() + Duration::seconds(5),
        })
        .await?;
    assert!(search.hits.is_empty());
    assert_eq!(search.diagnostics.zero_match_backend_count, 1);

    let intersected = app
        .search_knowledge_for_operator(KnowledgeOperatorSearchRequest {
            query_text: "bounded query".to_owned(),
            backend_ids: vec![backend_id("unknown"), backend_id("alpha")],
            source_ids: Vec::new(),
            metadata_filter: KnowledgeMetadata::empty(),
            top_k: 4,
            token_budget: 256,
            deadline: OffsetDateTime::now_utc() + Duration::seconds(5),
        })
        .await?;
    assert_eq!(intersected.diagnostics.zero_match_backend_count, 1);
    Ok(())
}

#[tokio::test]
async fn unknown_backend_is_not_found_without_invoking_checker() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = std::fs::canonicalize(temp.path())?;
    let (app, checker, _) = configured_app(root).await?;

    let error = app
        .check_knowledge_backend_for_operator("unknown")
        .await
        .expect_err("unknown backend must be hidden");

    assert_eq!(error.kind, KnowledgeServiceErrorKind::NotFound);
    assert_eq!(error.reason_code, KnowledgeReasonCode::BackendNotFound);
    assert!(checker.scopes.lock().expect("checker lock").is_empty());

    let search_error = app
        .search_knowledge_for_operator(KnowledgeOperatorSearchRequest {
            query_text: "bounded query".to_owned(),
            backend_ids: vec![backend_id("unknown")],
            source_ids: Vec::new(),
            metadata_filter: KnowledgeMetadata::empty(),
            top_k: 4,
            token_budget: 256,
            deadline: OffsetDateTime::now_utc() + Duration::seconds(5),
        })
        .await
        .expect_err("unknown-only filter must not expand to every backend");
    assert_eq!(search_error.kind, KnowledgeServiceErrorKind::NotFound);
    assert_eq!(
        search_error.reason_code,
        KnowledgeReasonCode::BackendNotFound
    );
    Ok(())
}

#[tokio::test]
async fn checker_and_persistence_failures_are_stable_and_redacted() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = std::fs::canonicalize(temp.path())?;
    let app = app_with_operator_deps(
        root.clone(),
        Arc::new(FailingChecker),
        Arc::new(RecordingCheckStore::default()),
    )
    .await?;

    let checker_error = app
        .check_knowledge_backend_for_operator("alpha")
        .await
        .expect_err("checker failure");
    assert_eq!(
        checker_error.kind,
        KnowledgeServiceErrorKind::CheckUnavailable
    );
    assert_eq!(
        checker_error.reason_code,
        KnowledgeReasonCode::BackendFailed
    );
    assert!(!checker_error.to_string().contains("raw-secret"));

    let checker = Arc::new(ScopeRecordingChecker {
        scopes: Mutex::new(Vec::new()),
    });
    let app = app_with_operator_deps(root, checker, Arc::new(FailingCheckStore)).await?;
    let persistence_error = app
        .check_knowledge_backend_for_operator("alpha")
        .await
        .expect_err("persistence failure");
    assert_eq!(
        persistence_error.kind,
        KnowledgeServiceErrorKind::PersistenceUnavailable
    );
    assert!(!persistence_error.to_string().contains("raw-secret"));
    Ok(())
}
