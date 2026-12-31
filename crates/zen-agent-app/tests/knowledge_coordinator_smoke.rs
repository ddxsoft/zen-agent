use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
};

use anyhow::Result;
use async_trait::async_trait;
use time::{Duration, OffsetDateTime};
use zen_agent_adapters::{KnowledgeBackendRegistration, StaticKnowledgeBackendRegistry};
use zen_agent_app::KnowledgeLatencyBucket;
use zen_agent_app::{
    KnowledgeCoordinator, KnowledgeCoordinatorErrorKind, KnowledgeCoordinatorRequest,
    KnowledgeHitPolicy, KnowledgeHitPolicyDecision, KnowledgeTrustTier,
};
use zen_agent_domain::{
    KnowledgeAdapterKind, KnowledgeBackendAccessPolicy, KnowledgeBackendCapabilities,
    KnowledgeBackendDescriptor, KnowledgeBackendId, KnowledgeBackendLocation,
    KnowledgeBackendPolicy, KnowledgeBackendSourceScope, KnowledgeChunkId, KnowledgeCitation,
    KnowledgeContentDigest, KnowledgeDocument, KnowledgeDocumentId, KnowledgeExcerpt,
    KnowledgeFreshness, KnowledgeHit, KnowledgeMetadata, KnowledgePromptRetrievalPolicy,
    KnowledgeQuery, KnowledgeQueryText, KnowledgeReasonCode, KnowledgeReference,
    KnowledgeRelevance, KnowledgeRequestOrigin, KnowledgeRequestScope, KnowledgeSearchDiagnostics,
    KnowledgeSearchResult, KnowledgeSearchState, KnowledgeSourceId, KnowledgeTitle, KnowledgeUri,
    WorkspaceId,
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

struct SleepingRetriever {
    active: Arc<AtomicUsize>,
    completed_after_sleep: Arc<AtomicBool>,
}

struct DelayedRetriever {
    delay: std::time::Duration,
    result: KnowledgeSearchResult,
}

#[async_trait]
impl KnowledgeRetrieverPort for DelayedRetriever {
    async fn capabilities(&self) -> Result<KnowledgeBackendCapabilities> {
        Ok(capabilities())
    }

    async fn search(&self, _query: KnowledgeQuery) -> Result<KnowledgeSearchResult> {
        tokio::time::sleep(self.delay).await;
        Ok(self.result.clone())
    }

    async fn fetch(&self, _reference: KnowledgeReference) -> Result<Option<KnowledgeDocument>> {
        Ok(None)
    }
}

struct ActiveGuard(Arc<AtomicUsize>);

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

#[async_trait]
impl KnowledgeRetrieverPort for SleepingRetriever {
    async fn capabilities(&self) -> Result<KnowledgeBackendCapabilities> {
        Ok(capabilities())
    }

    async fn search(&self, _query: KnowledgeQuery) -> Result<KnowledgeSearchResult> {
        self.active.fetch_add(1, Ordering::SeqCst);
        let _guard = ActiveGuard(Arc::clone(&self.active));
        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        self.completed_after_sleep.store(true, Ordering::SeqCst);
        Ok(result(KnowledgeSearchState::ZeroMatch, Vec::new()))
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

struct MetadataPolicy;

impl KnowledgeHitPolicy for MetadataPolicy {
    fn evaluate(
        &self,
        _descriptor: &KnowledgeBackendDescriptor,
        hit: &KnowledgeHit,
    ) -> KnowledgeHitPolicyDecision {
        let metadata = hit.metadata.as_map();
        if metadata.get("blocked").is_some_and(|value| value == "true") {
            return KnowledgeHitPolicyDecision::Block {
                reason_code: KnowledgeReasonCode::BackendTrustBlocked,
            };
        }
        let trust_tier = match metadata.get("trust").map(String::as_str) {
            Some("trusted") => KnowledgeTrustTier::Trusted,
            Some("reviewed") => KnowledgeTrustTier::Reviewed,
            _ => KnowledgeTrustTier::Unverified,
        };
        KnowledgeHitPolicyDecision::Allow { trust_tier }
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
            backend_request_id: None,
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
    query_with_budget(allowed, selected, top_k, 1_024)
}

fn query_with_budget(
    allowed: &[&str],
    selected: &[&str],
    top_k: usize,
    token_budget: usize,
) -> KnowledgeQuery {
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
        token_budget,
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

fn coordinator_from_registrations(
    registrations: Vec<KnowledgeBackendRegistration>,
) -> KnowledgeCoordinator {
    KnowledgeCoordinator::new(
        Arc::new(StaticKnowledgeBackendRegistry::new(
            registrations,
            Vec::new(),
        )),
        Arc::new(AllowTrusted),
    )
}

fn coordinator_with_policy(
    registrations: Vec<KnowledgeBackendRegistration>,
    policy: Arc<dyn KnowledgeHitPolicy>,
) -> KnowledgeCoordinator {
    KnowledgeCoordinator::new(
        Arc::new(StaticKnowledgeBackendRegistry::new(
            registrations,
            Vec::new(),
        )),
        policy,
    )
}

#[allow(clippy::too_many_arguments)]
fn ranked_hit(
    backend: &str,
    source: &str,
    document: &str,
    chunk: Option<&str>,
    uri: Option<&str>,
    digest: Option<&str>,
    rank: u32,
    score: u16,
    updated_at: Option<OffsetDateTime>,
    metadata: &[(&str, &str)],
    excerpt: &str,
) -> KnowledgeHit {
    KnowledgeHit {
        citation: KnowledgeCitation {
            reference: KnowledgeReference {
                backend_id: backend_id(backend),
                source_id: KnowledgeSourceId::new(source).unwrap(),
                document_id: KnowledgeDocumentId::new(document).unwrap(),
                chunk_id: chunk.map(|value| KnowledgeChunkId::new(value).unwrap()),
                uri: uri.map(|value| KnowledgeUri::new(value).unwrap()),
                content_digest: digest.map(|value| KnowledgeContentDigest::new(value).unwrap()),
            },
            title: KnowledgeTitle::new(format!("Document {document}")).unwrap(),
        },
        excerpt: KnowledgeExcerpt::new(excerpt).unwrap(),
        relevance: KnowledgeRelevance::new(rank, Some(score)).unwrap(),
        freshness: KnowledgeFreshness { updated_at },
        metadata: KnowledgeMetadata::try_from_iter(metadata.iter().copied()).unwrap(),
    }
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

#[tokio::test]
async fn optional_backend_failure_preserves_other_ready_hits() {
    let coordinator = coordinator_from_registrations(vec![
        KnowledgeBackendRegistration {
            descriptor: descriptor("ready", true, false),
            retriever: Arc::new(FixedRetriever {
                result: result(KnowledgeSearchState::Ready, vec![hit("ready", "winner")]),
            }),
        },
        KnowledgeBackendRegistration {
            descriptor: descriptor("zero", true, false),
            retriever: Arc::new(FixedRetriever {
                result: result(KnowledgeSearchState::ZeroMatch, Vec::new()),
            }),
        },
        KnowledgeBackendRegistration {
            descriptor: descriptor("failed", true, false),
            retriever: Arc::new(FailingRetriever),
        },
    ]);
    let outcome = coordinator
        .search(KnowledgeCoordinatorRequest {
            query: query(&["failed", "ready", "zero"], &[], 5),
        })
        .await
        .unwrap();

    assert_eq!(outcome.hits.len(), 1);
    assert_eq!(
        outcome.hits[0].citation.reference.backend_id.as_str(),
        "ready"
    );
    assert_eq!(outcome.diagnostics.state, KnowledgeSearchState::Degraded);
    assert_eq!(
        outcome.diagnostics.reason_code,
        KnowledgeReasonCode::SearchDegraded
    );
    assert_eq!(outcome.diagnostics.ready_backend_count, 1);
    assert_eq!(outcome.diagnostics.zero_match_backend_count, 1);
    assert_eq!(outcome.diagnostics.degraded_backend_count, 1);
}

#[tokio::test]
async fn selected_required_failure_is_fail_closed() {
    for failed_state in [None, Some(KnowledgeSearchState::Degraded)] {
        let required_retriever: Arc<dyn KnowledgeRetrieverPort> = match failed_state {
            None => Arc::new(FailingRetriever),
            Some(state) => Arc::new(FixedRetriever {
                result: result(state, Vec::new()),
            }),
        };
        let coordinator = coordinator_from_registrations(vec![
            KnowledgeBackendRegistration {
                descriptor: descriptor("optional", true, false),
                retriever: Arc::new(FixedRetriever {
                    result: result(KnowledgeSearchState::Ready, vec![hit("optional", "kept")]),
                }),
            },
            KnowledgeBackendRegistration {
                descriptor: descriptor("required", true, true),
                retriever: required_retriever,
            },
        ]);
        let error = coordinator
            .search(KnowledgeCoordinatorRequest {
                query: query(&["optional", "required"], &[], 5),
            })
            .await
            .unwrap_err();
        assert_eq!(
            error.kind,
            KnowledgeCoordinatorErrorKind::RequiredBackendFailed
        );
        assert_eq!(error.backend_id.as_ref().unwrap().as_str(), "required");
    }

    let coordinator = coordinator_from_registrations(vec![
        KnowledgeBackendRegistration {
            descriptor: descriptor("optional", true, false),
            retriever: Arc::new(FixedRetriever {
                result: result(KnowledgeSearchState::Ready, vec![hit("optional", "kept")]),
            }),
        },
        KnowledgeBackendRegistration {
            descriptor: descriptor("required", true, true),
            retriever: Arc::new(FailingRetriever),
        },
    ]);
    let outcome = coordinator
        .search(KnowledgeCoordinatorRequest {
            query: query(&["optional", "required"], &["optional"], 5),
        })
        .await
        .unwrap();
    assert_eq!(outcome.hits.len(), 1);
    assert_eq!(outcome.diagnostics.state, KnowledgeSearchState::Ready);
}

#[tokio::test(start_paused = true)]
async fn coordinator_deadline_aborts_and_drains_pending_work() {
    let active = Arc::new(AtomicUsize::new(0));
    let completed_after_sleep = Arc::new(AtomicBool::new(false));
    let coordinator = coordinator_from_registrations(vec![
        KnowledgeBackendRegistration {
            descriptor: descriptor("ready", true, false),
            retriever: Arc::new(FixedRetriever {
                result: result(KnowledgeSearchState::Ready, vec![hit("ready", "winner")]),
            }),
        },
        KnowledgeBackendRegistration {
            descriptor: descriptor("slow", true, false),
            retriever: Arc::new(SleepingRetriever {
                active: Arc::clone(&active),
                completed_after_sleep: Arc::clone(&completed_after_sleep),
            }),
        },
    ]);
    let mut request_query = query(&["ready", "slow"], &[], 5);
    request_query.deadline = OffsetDateTime::now_utc() + Duration::seconds(5);
    let task = tokio::spawn(async move {
        coordinator
            .search(KnowledgeCoordinatorRequest {
                query: request_query,
            })
            .await
    });
    tokio::task::yield_now().await;
    assert_eq!(active.load(Ordering::SeqCst), 1);
    tokio::time::advance(std::time::Duration::from_secs(5)).await;
    let outcome = task.await.unwrap().unwrap();

    assert_eq!(outcome.hits.len(), 1);
    assert_eq!(outcome.diagnostics.timeout_backend_count, 1);
    assert_eq!(active.load(Ordering::SeqCst), 0);
    tokio::time::advance(std::time::Duration::from_secs(60)).await;
    assert!(!completed_after_sleep.load(Ordering::SeqCst));
}

#[tokio::test]
async fn manual_top_k_keeps_identity_tie_breaker_for_automatic_required_sources() {
    let backend = |id: &str, required| {
        let mut config = descriptor(id, true, required);
        config.policy.prompt_retrieval = KnowledgePromptRetrievalPolicy::Automatic;
        (
            config,
            result(KnowledgeSearchState::Ready, vec![hit(id, id)]),
        )
    };
    let result = coordinator(vec![
        backend("a-optional", false),
        backend("z-required", true),
    ])
    .search(KnowledgeCoordinatorRequest {
        query: query(&["a-optional", "z-required"], &[], 1),
    })
    .await
    .unwrap();
    assert_eq!(result.hits.len(), 1);
    assert_eq!(
        result.hits[0].citation.reference.backend_id,
        backend_id("a-optional")
    );
    assert_eq!(result.diagnostics.state, KnowledgeSearchState::Ready);
}

#[tokio::test]
async fn ranking_is_deterministic_and_uses_normalized_cross_backend_score() {
    let ranking_at = OffsetDateTime::now_utc() + Duration::seconds(30);
    let candidates = vec![
        ranked_hit(
            "docs",
            "source",
            "reviewed",
            None,
            None,
            None,
            1,
            1_000,
            Some(ranking_at - Duration::days(10)),
            &[("trust", "reviewed"), ("match_kind", "keyword")],
            "reviewed",
        ),
        ranked_hit(
            "docs",
            "source",
            "trusted",
            None,
            None,
            None,
            1,
            1,
            Some(ranking_at - Duration::days(300)),
            &[("trust", "trusted")],
            "trusted",
        ),
        ranked_hit(
            "docs",
            "source",
            "exact",
            None,
            None,
            None,
            1,
            999,
            Some(ranking_at - Duration::days(20)),
            &[("trust", "reviewed"), ("match_kind", "exact")],
            "exact",
        ),
    ];
    let execute = |mut hits: Vec<KnowledgeHit>| {
        let coordinator = coordinator_with_policy(
            vec![KnowledgeBackendRegistration {
                descriptor: descriptor("docs", true, false),
                retriever: Arc::new(FixedRetriever {
                    result: result(KnowledgeSearchState::Ready, {
                        hits.shrink_to_fit();
                        hits
                    }),
                }),
            }],
            Arc::new(MetadataPolicy),
        );
        async move {
            coordinator
                .search(KnowledgeCoordinatorRequest {
                    query: query(&["docs"], &[], 5),
                })
                .await
                .unwrap()
                .hits
                .into_iter()
                .map(|hit| hit.citation.reference.document_id.as_str().to_owned())
                .collect::<Vec<_>>()
        }
    };
    let forward = execute(candidates.clone()).await;
    let reverse = execute(candidates.into_iter().rev().collect()).await;
    assert_eq!(forward, reverse);
    assert_eq!(forward, vec!["reviewed", "exact", "trusted"]);
}

#[tokio::test]
async fn dedupe_uses_uri_identity_and_digest() {
    let candidates = vec![
        ranked_hit(
            "docs",
            "source",
            "uri-winner",
            None,
            Some("HTTPS://Docs.Example/a/#fragment"),
            None,
            1,
            500,
            None,
            &[],
            "one",
        ),
        ranked_hit(
            "docs",
            "source",
            "uri-loser",
            None,
            Some("https://docs.example/a"),
            None,
            2,
            500,
            None,
            &[],
            "two",
        ),
        ranked_hit(
            "docs",
            "source",
            "same-document",
            Some("chunk-a"),
            None,
            None,
            3,
            500,
            None,
            &[],
            "three",
        ),
        ranked_hit(
            "docs",
            "source",
            "same-document",
            Some("chunk-b"),
            None,
            None,
            4,
            500,
            None,
            &[],
            "four",
        ),
        ranked_hit(
            "docs",
            "source",
            "digest-winner",
            None,
            None,
            Some("same-digest"),
            5,
            500,
            None,
            &[],
            "five",
        ),
        ranked_hit(
            "docs",
            "other",
            "digest-loser",
            None,
            None,
            Some("same-digest"),
            6,
            500,
            None,
            &[],
            "six",
        ),
    ];
    let coordinator = coordinator_with_policy(
        vec![KnowledgeBackendRegistration {
            descriptor: descriptor("docs", true, false),
            retriever: Arc::new(FixedRetriever {
                result: result(KnowledgeSearchState::Ready, candidates),
            }),
        }],
        Arc::new(MetadataPolicy),
    );
    let outcome = coordinator
        .search(KnowledgeCoordinatorRequest {
            query: query(&["docs"], &[], 10),
        })
        .await
        .unwrap();
    assert_eq!(
        outcome
            .hits
            .iter()
            .map(|hit| hit.citation.reference.document_id.as_str())
            .collect::<Vec<_>>(),
        vec![
            "uri-winner",
            "uri-loser",
            "same-document",
            "same-document",
            "digest-winner"
        ]
    );
    assert_eq!(outcome.diagnostics.deduplicated_count, 1);
}

#[tokio::test]
async fn policy_and_total_budgets_preserve_citations() {
    let candidates = vec![
        ranked_hit(
            "docs",
            "source",
            "blocked",
            None,
            None,
            None,
            1,
            500,
            None,
            &[("blocked", "true")],
            "blocked",
        ),
        ranked_hit(
            "docs",
            "source",
            "too-large",
            None,
            None,
            None,
            2,
            500,
            None,
            &[("trust", "trusted")],
            "this excerpt is intentionally too large for the tiny token budget",
        ),
        ranked_hit(
            "docs",
            "source",
            "fits",
            None,
            None,
            None,
            3,
            500,
            None,
            &[("trust", "reviewed")],
            "ok",
        ),
    ];
    let coordinator = coordinator_with_policy(
        vec![KnowledgeBackendRegistration {
            descriptor: descriptor("docs", true, false),
            retriever: Arc::new(FixedRetriever {
                result: result(KnowledgeSearchState::Ready, candidates),
            }),
        }],
        Arc::new(MetadataPolicy),
    );
    let outcome = coordinator
        .search(KnowledgeCoordinatorRequest {
            query: query_with_budget(&["docs"], &[], 3, 8),
        })
        .await
        .unwrap();
    assert_eq!(outcome.hits.len(), 1);
    assert_eq!(
        outcome.hits[0].citation.reference.document_id.as_str(),
        "fits"
    );
    assert_eq!(outcome.diagnostics.citation_count, 1);
    assert!(outcome.diagnostics.truncated);
}

#[tokio::test(start_paused = true)]
async fn aggregate_diagnostics_are_bounded_and_explainable() {
    let coordinator = coordinator_from_registrations(vec![
        KnowledgeBackendRegistration {
            descriptor: descriptor("ready", true, false),
            retriever: Arc::new(DelayedRetriever {
                delay: std::time::Duration::from_millis(20),
                result: result(KnowledgeSearchState::Ready, vec![hit("ready", "selected")]),
            }),
        },
        KnowledgeBackendRegistration {
            descriptor: descriptor("zero", true, false),
            retriever: Arc::new(DelayedRetriever {
                delay: std::time::Duration::from_millis(20),
                result: result(KnowledgeSearchState::ZeroMatch, Vec::new()),
            }),
        },
        KnowledgeBackendRegistration {
            descriptor: descriptor("failed", true, false),
            retriever: Arc::new(FailingRetriever),
        },
    ]);
    let task = tokio::spawn(async move {
        coordinator
            .search(KnowledgeCoordinatorRequest {
                query: query(&["failed", "ready", "zero"], &[], 5),
            })
            .await
    });
    tokio::task::yield_now().await;
    tokio::time::advance(std::time::Duration::from_millis(20)).await;
    let outcome = task.await.unwrap().unwrap();
    let diagnostics = outcome.diagnostics;

    assert_eq!(diagnostics.configured_backend_count, 3);
    assert_eq!(diagnostics.selected_backend_count, 3);
    assert_eq!(diagnostics.ready_backend_count, 1);
    assert_eq!(diagnostics.zero_match_backend_count, 1);
    assert_eq!(diagnostics.degraded_backend_count, 1);
    assert_eq!(diagnostics.timeout_backend_count, 0);
    assert_eq!(diagnostics.candidate_count, 1);
    assert_eq!(diagnostics.deduplicated_count, 0);
    assert_eq!(diagnostics.selected_hit_count, 1);
    assert_eq!(diagnostics.citation_count, 1);
    assert_eq!(
        diagnostics.latency_bucket,
        KnowledgeLatencyBucket::Under50Ms
    );
    assert_eq!(
        diagnostics
            .backend_diagnostics
            .iter()
            .map(|item| item.backend_id.as_str())
            .collect::<Vec<_>>(),
        vec!["failed", "ready", "zero"]
    );
    assert_eq!(
        diagnostics.backend_diagnostics[1].latency_bucket,
        KnowledgeLatencyBucket::Under50Ms
    );
}

#[tokio::test]
async fn coordinator_outputs_are_redacted_and_serialization_is_bounded() {
    let coordinator = coordinator(vec![(
        descriptor("docs", true, false),
        result(KnowledgeSearchState::Ready, vec![hit("docs", "safe")]),
    )]);
    let outcome = coordinator
        .search(KnowledgeCoordinatorRequest {
            query: query(&["docs"], &[], 5),
        })
        .await
        .unwrap();
    let rendered = format!("{} {outcome:?}", serde_json::to_string(&outcome).unwrap());
    for forbidden in [
        "query_vector",
        "embedding_vector",
        "credential_value",
        "raw vendor response",
        "secret-token",
        "document_content",
        "query_text",
    ] {
        assert!(!rendered.contains(forbidden));
    }
    assert!(rendered.contains("SearchReady"));
}

#[test]
fn coordinator_depends_on_ports_not_concrete_adapters() {
    let source = include_str!("../src/knowledge/coordinator.rs");
    assert!(source.contains("KnowledgeBackendRegistryPort"));
    for forbidden in [
        "zen_agent_adapters",
        "FilesystemKnowledge",
        "profile_config",
        "proto::",
        "zen-agent-cli",
    ] {
        assert!(!source.contains(forbidden));
    }
}

struct TypedFailingRetriever(zen_agent_domain::KnowledgeBackendFailureKind);
#[async_trait]
impl KnowledgeRetrieverPort for TypedFailingRetriever {
    async fn capabilities(&self) -> Result<KnowledgeBackendCapabilities> {
        Ok(capabilities())
    }
    async fn search(&self, _: KnowledgeQuery) -> Result<KnowledgeSearchResult> {
        Err(
            anyhow::Error::new(zen_agent_domain::KnowledgeBackendFailure::new(self.0))
                .context("timeout word is misleading context"),
        )
    }
    async fn fetch(&self, _: KnowledgeReference) -> Result<Option<KnowledgeDocument>> {
        Ok(None)
    }
}
#[tokio::test]
async fn typed_backend_failures_take_precedence_over_misleading_error_strings() {
    use zen_agent_domain::KnowledgeBackendFailureKind as Kind;
    for (kind, expected) in [
        (
            Kind::Authentication,
            KnowledgeReasonCode::BackendCredentialMissing,
        ),
        (Kind::ScopeDenied, KnowledgeReasonCode::BackendTrustBlocked),
        (
            Kind::ResponseLimit,
            KnowledgeReasonCode::BackendResponseLimitExceeded,
        ),
        (Kind::Timeout, KnowledgeReasonCode::BackendTimeout),
        (Kind::ModelUnavailable, KnowledgeReasonCode::BackendFailed),
    ] {
        let coordinator = coordinator_from_registrations(vec![KnowledgeBackendRegistration {
            descriptor: descriptor("required", true, true),
            retriever: Arc::new(TypedFailingRetriever(kind)),
        }]);
        let error = coordinator
            .search(KnowledgeCoordinatorRequest {
                query: query(&["required"], &[], 5),
            })
            .await
            .unwrap_err();
        assert_eq!(error.reason_code, expected);
        assert_eq!(
            error.kind,
            KnowledgeCoordinatorErrorKind::RequiredBackendFailed
        );
    }
}
