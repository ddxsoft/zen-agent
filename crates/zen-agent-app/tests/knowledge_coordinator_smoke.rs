use std::{path::PathBuf, sync::Arc};

use anyhow::Result;
use async_trait::async_trait;
use time::{Duration, OffsetDateTime};
use zen_agent_adapters::{KnowledgeBackendRegistration, StaticKnowledgeBackendRegistry};
use zen_agent_app::{
    KnowledgeCoordinator, KnowledgeCoordinatorErrorKind, KnowledgeCoordinatorRequest,
    KnowledgeHitPolicy, KnowledgeHitPolicyDecision, KnowledgeTrustTier,
};
use zen_agent_domain::{
    KnowledgeAdapterKind, KnowledgeBackendAccessPolicy, KnowledgeBackendCapabilities,
    KnowledgeBackendDescriptor, KnowledgeBackendId, KnowledgeBackendLocation,
    KnowledgeBackendPolicy, KnowledgeBackendSourceScope, KnowledgeCitation, KnowledgeDocument,
    KnowledgeDocumentId, KnowledgeExcerpt, KnowledgeFreshness, KnowledgeHit, KnowledgeMetadata,
    KnowledgePromptRetrievalPolicy, KnowledgeQuery, KnowledgeQueryText, KnowledgeReasonCode,
    KnowledgeReference, KnowledgeRelevance, KnowledgeRequestOrigin, KnowledgeRequestScope,
    KnowledgeSearchDiagnostics, KnowledgeSearchResult, KnowledgeSearchState, KnowledgeSourceId,
    KnowledgeTitle, KnowledgeUri, WorkspaceId,
};
use zen_agent_ports::KnowledgeRetrieverPort;

#[derive(Clone)]
struct FixedRetriever {
    result: KnowledgeSearchResult,
}

struct FailingRetriever;

#[async_trait]
impl KnowledgeRetrieverPort for FailingRetriever {
    async fn capabilities(&self) -> Result<KnowledgeBackendCapabilities> {
        Ok(capabilities())
    }

    async fn search(&self, _query: KnowledgeQuery) -> Result<KnowledgeSearchResult> {
        Err(anyhow::anyhow!(
            "secret-token raw vendor response credential_value"
        ))
    }

    async fn fetch(&self, _reference: KnowledgeReference) -> Result<Option<KnowledgeDocument>> {
        Ok(None)
    }
}

#[async_trait]
impl KnowledgeRetrieverPort for FixedRetriever {
    async fn capabilities(&self) -> Result<KnowledgeBackendCapabilities> {
        Ok(capabilities())
    }

    async fn search(&self, _query: KnowledgeQuery) -> Result<KnowledgeSearchResult> {
        Ok(self.result.clone())
    }

    async fn fetch(&self, _reference: KnowledgeReference) -> Result<Option<KnowledgeDocument>> {
        Ok(None)
    }
}

struct AllowTrusted;

impl KnowledgeHitPolicy for AllowTrusted {
    fn evaluate(
        &self,
        _descriptor: &KnowledgeBackendDescriptor,
        _hit: &KnowledgeHit,
    ) -> KnowledgeHitPolicyDecision {
        KnowledgeHitPolicyDecision::Allow {
            trust_tier: KnowledgeTrustTier::Trusted,
        }
    }
}

fn backend_id(value: &str) -> KnowledgeBackendId {
    KnowledgeBackendId::new(value).unwrap()
}

fn capabilities() -> KnowledgeBackendCapabilities {
    KnowledgeBackendCapabilities::new(
        true, false, false, true, true, true, true, 4_096, 10, 10, 65_536,
    )
    .unwrap()
}

fn descriptor(id: &str, enabled: bool, required: bool) -> KnowledgeBackendDescriptor {
    KnowledgeBackendDescriptor::new(
        backend_id(id),
        KnowledgeTitle::new(format!("{id} backend")).unwrap(),
        KnowledgeAdapterKind::new("test").unwrap(),
        KnowledgeBackendPolicy {
            enabled,
            required,
            prompt_retrieval: KnowledgePromptRetrievalPolicy::Disabled,
        },
        KnowledgeBackendLocation::Endpoint(
            KnowledgeUri::new(format!("https://{id}.example")).unwrap(),
        ),
        KnowledgeBackendSourceScope::Workspace,
        Vec::new(),
        None,
        KnowledgeBackendAccessPolicy {
            allow_network: false,
            allow_local_process: false,
        },
        capabilities(),
    )
    .unwrap()
}

fn hit(backend: &str, document: &str) -> KnowledgeHit {
    KnowledgeHit {
        citation: KnowledgeCitation {
            reference: KnowledgeReference {
                backend_id: backend_id(backend),
                source_id: KnowledgeSourceId::new("source").unwrap(),
                document_id: KnowledgeDocumentId::new(document).unwrap(),
                chunk_id: None,
                uri: Some(KnowledgeUri::new(format!("https://docs.example/{document}")).unwrap()),
                content_digest: None,
            },
            title: KnowledgeTitle::new(format!("Document {document}")).unwrap(),
        },
        excerpt: KnowledgeExcerpt::new(format!("Excerpt for {document}")).unwrap(),
        relevance: KnowledgeRelevance::new(1, Some(900)).unwrap(),
        freshness: KnowledgeFreshness {
            updated_at: Some(OffsetDateTime::UNIX_EPOCH),
        },
        metadata: KnowledgeMetadata::empty(),
    }
}

fn result(state: KnowledgeSearchState, hits: Vec<KnowledgeHit>) -> KnowledgeSearchResult {
    let reason_code = match state {
        KnowledgeSearchState::Ready => KnowledgeReasonCode::SearchReady,
        KnowledgeSearchState::ZeroMatch => KnowledgeReasonCode::SearchZeroMatch,
        KnowledgeSearchState::Degraded => KnowledgeReasonCode::SearchDegraded,
        KnowledgeSearchState::Blocked => KnowledgeReasonCode::BackendFailed,
        KnowledgeSearchState::Timeout => KnowledgeReasonCode::BackendTimeout,
    };
    KnowledgeSearchResult::new(
        hits.clone(),
        KnowledgeSearchDiagnostics {
            state,
            reason_code,
            message: None,
            candidate_count: hits.len(),
            returned_count: hits.len(),
            truncated: false,
        },
    )
    .unwrap()
}

fn query(allowed: &[&str], selected: &[&str], top_k: usize) -> KnowledgeQuery {
    let scope = KnowledgeRequestScope::from_trusted_context(
        WorkspaceId("workspace".to_owned()),
        PathBuf::from(env!("CARGO_MANIFEST_DIR")),
        None,
        KnowledgeRequestOrigin::Operator,
        allowed.iter().copied().map(backend_id),
    )
    .unwrap();
    KnowledgeQuery::new(
        scope,
        KnowledgeQueryText::new("bounded query").unwrap(),
        selected.iter().copied().map(backend_id).collect(),
        Vec::new(),
        KnowledgeMetadata::empty(),
        top_k,
        1_024,
        OffsetDateTime::now_utc() + Duration::seconds(30),
    )
    .unwrap()
}

fn coordinator(
    registrations: Vec<(KnowledgeBackendDescriptor, KnowledgeSearchResult)>,
) -> KnowledgeCoordinator {
    let registrations = registrations
        .into_iter()
        .map(|(descriptor, result)| KnowledgeBackendRegistration {
            descriptor,
            retriever: Arc::new(FixedRetriever { result }),
        })
        .collect();
    KnowledgeCoordinator::new(
        Arc::new(StaticKnowledgeBackendRegistry::new(
            registrations,
            Vec::new(),
        )),
        Arc::new(AllowTrusted),
    )
}

#[tokio::test]
async fn coordinator_distinguishes_ready_and_zero_match() {
    let ready = coordinator(vec![(
        descriptor("docs", true, false),
        result(KnowledgeSearchState::Ready, vec![hit("docs", "ready")]),
    )]);
    let ready_result = ready
        .search(KnowledgeCoordinatorRequest {
            query: query(&["docs"], &[], 5),
        })
        .await
        .unwrap();
    assert_eq!(ready_result.hits.len(), 1);
    assert_eq!(
        ready_result.hits[0].citation.reference.backend_id.as_str(),
        "docs"
    );
    assert_eq!(
        ready_result.diagnostics.reason_code,
        KnowledgeReasonCode::SearchReady
    );

    let empty = coordinator(vec![(
        descriptor("docs", true, false),
        result(KnowledgeSearchState::ZeroMatch, Vec::new()),
    )]);
    let empty_result = empty
        .search(KnowledgeCoordinatorRequest {
            query: query(&["docs"], &[], 5),
        })
        .await
        .unwrap();
    assert!(empty_result.hits.is_empty());
    assert_eq!(
        empty_result.diagnostics.reason_code,
        KnowledgeReasonCode::SearchZeroMatch
    );
}

#[tokio::test]
async fn coordinator_rejects_invalid_selection_and_redacts_failures() {
    let disabled = coordinator(vec![(
        descriptor("docs", false, false),
        result(KnowledgeSearchState::ZeroMatch, Vec::new()),
    )]);
    let error = disabled
        .search(KnowledgeCoordinatorRequest {
            query: query(&["docs"], &["docs"], 5),
        })
        .await
        .unwrap_err();
    assert_eq!(error.kind, KnowledgeCoordinatorErrorKind::SelectionRejected);
    assert_eq!(error.reason_code, KnowledgeReasonCode::BackendDisabled);

    let unknown = coordinator(Vec::new());
    let error = unknown
        .search(KnowledgeCoordinatorRequest {
            query: query(&["ghost"], &["ghost"], 5),
        })
        .await
        .unwrap_err();
    assert_eq!(error.kind, KnowledgeCoordinatorErrorKind::SelectionRejected);
    assert_eq!(error.reason_code, KnowledgeReasonCode::BackendNotFound);

    let empty = unknown
        .search(KnowledgeCoordinatorRequest {
            query: query(&["ghost"], &[], 5),
        })
        .await
        .unwrap();
    assert_eq!(
        empty.diagnostics.reason_code,
        KnowledgeReasonCode::BackendNoneConfigured
    );

    let failing_registry = StaticKnowledgeBackendRegistry::new(
        vec![KnowledgeBackendRegistration {
            descriptor: descriptor("required", true, true),
            retriever: Arc::new(FailingRetriever),
        }],
        Vec::new(),
    );
    let failing = KnowledgeCoordinator::new(Arc::new(failing_registry), Arc::new(AllowTrusted));
    let error = failing
        .search(KnowledgeCoordinatorRequest {
            query: query(&["required"], &[], 5),
        })
        .await
        .unwrap_err();
    assert_eq!(
        error.kind,
        KnowledgeCoordinatorErrorKind::RequiredBackendFailed
    );
    assert_eq!(error.reason_code, KnowledgeReasonCode::BackendFailed);
    let rendered = format!("{error:?} {error}");
    for forbidden in ["secret-token", "raw vendor response", "credential_value"] {
        assert!(!rendered.contains(forbidden));
    }

    let mismatched = coordinator(vec![(
        descriptor("docs", true, false),
        result(
            KnowledgeSearchState::Ready,
            vec![hit("another-backend", "wrong-citation")],
        ),
    )]);
    let limited = mismatched
        .search(KnowledgeCoordinatorRequest {
            query: query(&["docs"], &[], 5),
        })
        .await
        .unwrap();
    assert!(limited.hits.is_empty());
    assert_eq!(
        limited.diagnostics.backend_diagnostics[0].reason_code,
        KnowledgeReasonCode::BackendResponseLimitExceeded
    );
}
