use zen_agent_domain::{CredentialReference, ExternalSourceTrustPolicyId, SessionId, WorkspaceId};
use zen_agent_domain::{
    KnowledgeAdapterKind, KnowledgeBackendAccessPolicy, KnowledgeBackendCapabilities,
    KnowledgeBackendDescriptor, KnowledgeBackendId, KnowledgeBackendLocation,
    KnowledgeBackendPolicy, KnowledgeBackendSourceScope, KnowledgeChunkId, KnowledgeCitation,
    KnowledgeContentDigest, KnowledgeContentType, KnowledgeDocument, KnowledgeDocumentContent,
    KnowledgeDocumentId, KnowledgeExcerpt, KnowledgeFreshness, KnowledgeHit, KnowledgeMetadata,
    KnowledgePromptRetrievalPolicy, KnowledgeQuery, KnowledgeQueryText, KnowledgeReasonCode,
    KnowledgeReasonMessage, KnowledgeReference, KnowledgeRelevance, KnowledgeRequestOrigin,
    KnowledgeRequestScope, KnowledgeSearchDiagnostics, KnowledgeSearchResult, KnowledgeSearchState,
    KnowledgeSourceId, KnowledgeStaticValidationError, KnowledgeTitle, KnowledgeUri,
    MAX_KNOWLEDGE_ALLOWED_BACKENDS, MAX_KNOWLEDGE_BACKEND_FILTERS,
    MAX_KNOWLEDGE_CONTENT_TYPE_BYTES, MAX_KNOWLEDGE_CREDENTIAL_REFS, MAX_KNOWLEDGE_DOCUMENT_BYTES,
    MAX_KNOWLEDGE_EXCERPT_BYTES, MAX_KNOWLEDGE_ID_BYTES, MAX_KNOWLEDGE_METADATA_ENTRIES,
    MAX_KNOWLEDGE_QUERY_BYTES, MAX_KNOWLEDGE_REASON_MESSAGE_BYTES, MAX_KNOWLEDGE_RESULT_BYTES,
    MAX_KNOWLEDGE_SOURCE_FILTERS, MAX_KNOWLEDGE_TITLE_BYTES, MAX_KNOWLEDGE_TOKEN_BUDGET,
    MAX_KNOWLEDGE_TOP_K, MAX_KNOWLEDGE_URI_BYTES,
};

#[test]
fn knowledge_identity_and_metadata_are_bounded() {
    assert!(KnowledgeBackendId::new("docs-v1").is_ok());
    assert!(KnowledgeBackendId::new("").is_err());
    assert!(KnowledgeBackendId::new("docs/v1").is_err());
    assert!(KnowledgeBackendId::new("x".repeat(MAX_KNOWLEDGE_ID_BYTES + 1)).is_err());
    assert!(KnowledgeSourceId::new("handbook").is_ok());
    assert!(KnowledgeSourceId::new("hand book").is_err());
    assert!(KnowledgeDocumentId::new("architecture.md").is_ok());
    assert!(KnowledgeDocumentId::new("architecture:md").is_err());
    assert!(KnowledgeChunkId::new("section_1").is_ok());
    assert!(KnowledgeContentDigest::new("a".repeat(64)).is_ok());

    let too_many = (0..=MAX_KNOWLEDGE_METADATA_ENTRIES)
        .map(|index| (format!("key_{index}"), "value".to_owned()));
    assert!(KnowledgeMetadata::try_from_iter(too_many).is_err());

    assert!(KnowledgeMetadata::try_from_iter([("x".repeat(65), "value".to_owned())]).is_err());
    assert!(KnowledgeMetadata::try_from_iter([("key".to_owned(), "x".repeat(513))]).is_err());
    assert!(KnowledgeMetadata::try_from_iter([
        ("duplicate".to_owned(), "first".to_owned()),
        ("duplicate".to_owned(), "second".to_owned()),
    ])
    .is_err());
}

fn trusted_scope(
    allowed_backend_ids: impl IntoIterator<Item = KnowledgeBackendId>,
) -> anyhow::Result<KnowledgeRequestScope> {
    KnowledgeRequestScope::from_trusted_context(
        WorkspaceId("workspace-a".to_owned()),
        std::env::current_dir()?,
        Some(SessionId(uuid::Uuid::new_v4())),
        KnowledgeRequestOrigin::Prompt,
        allowed_backend_ids,
    )
}

#[test]
fn knowledge_query_enforces_scope_and_limits() -> anyhow::Result<()> {
    let empty_scope = trusted_scope([])?;
    assert!(empty_scope.allowed_backend_ids().is_empty());

    assert!(KnowledgeRequestScope::from_trusted_context(
        WorkspaceId("workspace-a".to_owned()),
        "relative/root".into(),
        None,
        KnowledgeRequestOrigin::Operator,
        [],
    )
    .is_err());
    assert!(trusted_scope([
        KnowledgeBackendId::new("docs")?,
        KnowledgeBackendId::new("docs")?,
    ])
    .is_err());
    assert!(trusted_scope(
        (0..=MAX_KNOWLEDGE_ALLOWED_BACKENDS)
            .map(|index| KnowledgeBackendId::new(format!("backend-{index}")))
            .collect::<anyhow::Result<Vec<_>>>()?,
    )
    .is_err());

    assert!(KnowledgeQueryText::new("x").is_ok());
    assert!(KnowledgeQueryText::new("x".repeat(MAX_KNOWLEDGE_QUERY_BYTES)).is_ok());
    assert!(KnowledgeQueryText::new("   ").is_err());
    assert!(KnowledgeQueryText::new("x".repeat(MAX_KNOWLEDGE_QUERY_BYTES + 1)).is_err());

    let allowed = KnowledgeBackendId::new("docs")?;
    let scope = trusted_scope([allowed.clone()])?;
    let deadline = time::OffsetDateTime::now_utc();
    assert!(KnowledgeQuery::new(
        scope.clone(),
        KnowledgeQueryText::new("architecture")?,
        vec![allowed.clone()],
        vec![KnowledgeSourceId::new("handbook")?],
        KnowledgeMetadata::empty(),
        1,
        512,
        deadline,
    )
    .is_ok());

    for (top_k, token_budget) in [
        (0, 512),
        (MAX_KNOWLEDGE_TOP_K + 1, 512),
        (1, 0),
        (1, MAX_KNOWLEDGE_TOKEN_BUDGET + 1),
    ] {
        assert!(KnowledgeQuery::new(
            scope.clone(),
            KnowledgeQueryText::new("architecture")?,
            vec![allowed.clone()],
            Vec::new(),
            KnowledgeMetadata::empty(),
            top_k,
            token_budget,
            deadline,
        )
        .is_err());
    }

    let backend_filters = (0..=MAX_KNOWLEDGE_BACKEND_FILTERS)
        .map(|index| KnowledgeBackendId::new(format!("backend-{index}")))
        .collect::<anyhow::Result<Vec<_>>>()?;
    assert!(KnowledgeQuery::new(
        scope.clone(),
        KnowledgeQueryText::new("architecture")?,
        backend_filters,
        Vec::new(),
        KnowledgeMetadata::empty(),
        1,
        512,
        deadline,
    )
    .is_err());

    let source_filters = (0..=MAX_KNOWLEDGE_SOURCE_FILTERS)
        .map(|index| KnowledgeSourceId::new(format!("source-{index}")))
        .collect::<anyhow::Result<Vec<_>>>()?;
    assert!(KnowledgeQuery::new(
        scope.clone(),
        KnowledgeQueryText::new("architecture")?,
        Vec::new(),
        source_filters,
        KnowledgeMetadata::empty(),
        1,
        512,
        deadline,
    )
    .is_err());

    assert!(KnowledgeQuery::new(
        scope.clone(),
        KnowledgeQueryText::new("architecture")?,
        vec![allowed.clone(), allowed],
        Vec::new(),
        KnowledgeMetadata::empty(),
        1,
        512,
        deadline,
    )
    .is_err());
    assert!(KnowledgeQuery::new(
        scope,
        KnowledgeQueryText::new("architecture")?,
        vec![KnowledgeBackendId::new("private")?],
        Vec::new(),
        KnowledgeMetadata::empty(),
        1,
        512,
        deadline,
    )
    .is_err());
    Ok(())
}

#[test]
fn knowledge_reason_code_strings_are_stable_and_unknown_is_safe() {
    let cases = [
        (
            KnowledgeReasonCode::BackendNoneConfigured,
            "knowledge.backend.none_configured",
        ),
        (
            KnowledgeReasonCode::BackendInvalidConfig,
            "knowledge.backend.invalid_config",
        ),
        (
            KnowledgeReasonCode::BackendDisabled,
            "knowledge.backend.disabled",
        ),
        (
            KnowledgeReasonCode::BackendNotFound,
            "knowledge.backend.not_found",
        ),
        (
            KnowledgeReasonCode::BackendCredentialMissing,
            "knowledge.backend.credential_missing",
        ),
        (
            KnowledgeReasonCode::BackendTrustBlocked,
            "knowledge.backend.trust_blocked",
        ),
        (
            KnowledgeReasonCode::BackendTimeout,
            "knowledge.backend.timeout",
        ),
        (
            KnowledgeReasonCode::BackendResponseLimitExceeded,
            "knowledge.backend.response_limit_exceeded",
        ),
        (
            KnowledgeReasonCode::BackendCheckReady,
            "knowledge.backend.check_ready",
        ),
        (
            KnowledgeReasonCode::BackendFailed,
            "knowledge.backend.failed",
        ),
        (
            KnowledgeReasonCode::SearchZeroMatch,
            "knowledge.search.zero_match",
        ),
        (
            KnowledgeReasonCode::SearchDegraded,
            "knowledge.search.degraded",
        ),
        (KnowledgeReasonCode::SearchReady, "knowledge.search.ready"),
    ];

    for (reason_code, expected) in cases {
        assert_eq!(reason_code.as_str(), expected);
        assert_eq!(KnowledgeReasonCode::from_code_lossy(expected), reason_code);
    }
    assert_eq!(
        KnowledgeReasonCode::from_code_lossy("vendor.secret.raw_error"),
        KnowledgeReasonCode::BackendFailed
    );
}

fn sample_reference() -> anyhow::Result<KnowledgeReference> {
    Ok(KnowledgeReference {
        backend_id: KnowledgeBackendId::new("docs")?,
        source_id: KnowledgeSourceId::new("handbook")?,
        document_id: KnowledgeDocumentId::new("architecture.md")?,
        chunk_id: Some(KnowledgeChunkId::new("knowledge")?),
        uri: Some(KnowledgeUri::new("https://example.test/architecture")?),
        content_digest: Some(KnowledgeContentDigest::new("a".repeat(64))?),
    })
}

#[test]
fn selected_hit_always_contains_a_bounded_citation() -> anyhow::Result<()> {
    let citation = KnowledgeCitation {
        reference: sample_reference()?,
        title: KnowledgeTitle::new("Architecture guide")?,
    };
    let hit = KnowledgeHit {
        citation: citation.clone(),
        excerpt: KnowledgeExcerpt::new("Knowledge is external reference material.")?,
        relevance: KnowledgeRelevance::new(1, Some(900))?,
        freshness: KnowledgeFreshness { updated_at: None },
        metadata: KnowledgeMetadata::empty(),
    };
    let document = KnowledgeDocument {
        citation,
        content: KnowledgeDocumentContent::new("# Architecture")?,
        content_type: Some(KnowledgeContentType::new("text/markdown")?),
        freshness: KnowledgeFreshness { updated_at: None },
        metadata: KnowledgeMetadata::empty(),
    };

    assert_eq!(hit.citation.reference.backend_id.as_str(), "docs");
    assert_eq!(hit.relevance.score_millis, Some(900));
    assert_eq!(
        document.citation.reference.document_id.as_str(),
        "architecture.md"
    );
    assert!(KnowledgeRelevance::new(0, None).is_err());
    assert!(KnowledgeRelevance::new(1, Some(1_001)).is_err());

    assert!(KnowledgeTitle::new("x".repeat(MAX_KNOWLEDGE_TITLE_BYTES + 1)).is_err());
    assert!(KnowledgeUri::new("x".repeat(MAX_KNOWLEDGE_URI_BYTES + 1)).is_err());
    assert!(KnowledgeExcerpt::new("x".repeat(MAX_KNOWLEDGE_EXCERPT_BYTES + 1)).is_err());
    assert!(KnowledgeDocumentContent::new("x".repeat(MAX_KNOWLEDGE_DOCUMENT_BYTES + 1)).is_err());
    assert!(KnowledgeContentType::new("x".repeat(MAX_KNOWLEDGE_CONTENT_TYPE_BYTES + 1)).is_err());
    assert!(
        KnowledgeReasonMessage::new("x".repeat(MAX_KNOWLEDGE_REASON_MESSAGE_BYTES + 1)).is_err()
    );
    Ok(())
}

fn sample_hit() -> anyhow::Result<KnowledgeHit> {
    Ok(KnowledgeHit {
        citation: KnowledgeCitation {
            reference: sample_reference()?,
            title: KnowledgeTitle::new("Architecture guide")?,
        },
        excerpt: KnowledgeExcerpt::new("Knowledge is external reference material.")?,
        relevance: KnowledgeRelevance::new(1, Some(900))?,
        freshness: KnowledgeFreshness { updated_at: None },
        metadata: KnowledgeMetadata::empty(),
    })
}

fn diagnostics(
    state: KnowledgeSearchState,
    reason_code: KnowledgeReasonCode,
    candidate_count: usize,
    returned_count: usize,
) -> KnowledgeSearchDiagnostics {
    KnowledgeSearchDiagnostics {
        backend_request_id: None,
        state,
        reason_code,
        message: None,
        candidate_count,
        returned_count,
        truncated: false,
    }
}

#[test]
fn knowledge_search_result_rejects_inconsistent_diagnostics() -> anyhow::Result<()> {
    let hit = sample_hit()?;
    assert!(KnowledgeSearchResult::new(
        vec![hit.clone()],
        diagnostics(
            KnowledgeSearchState::Ready,
            KnowledgeReasonCode::SearchReady,
            1,
            1,
        ),
    )
    .is_ok());
    assert!(KnowledgeSearchResult::new(
        Vec::new(),
        diagnostics(
            KnowledgeSearchState::ZeroMatch,
            KnowledgeReasonCode::SearchZeroMatch,
            0,
            0,
        ),
    )
    .is_ok());
    assert!(KnowledgeSearchResult::new(
        vec![hit.clone()],
        diagnostics(
            KnowledgeSearchState::Ready,
            KnowledgeReasonCode::SearchReady,
            1,
            0,
        ),
    )
    .is_err());
    assert!(KnowledgeSearchResult::new(
        vec![hit.clone()],
        diagnostics(
            KnowledgeSearchState::ZeroMatch,
            KnowledgeReasonCode::SearchZeroMatch,
            1,
            1,
        ),
    )
    .is_err());
    assert!(KnowledgeSearchResult::new(
        vec![hit.clone()],
        diagnostics(
            KnowledgeSearchState::Timeout,
            KnowledgeReasonCode::SearchDegraded,
            1,
            1,
        ),
    )
    .is_err());
    assert!(KnowledgeSearchResult::new(
        vec![hit.clone()],
        diagnostics(
            KnowledgeSearchState::Blocked,
            KnowledgeReasonCode::BackendTrustBlocked,
            1,
            1,
        ),
    )
    .is_ok());
    assert!(KnowledgeSearchResult::new(
        vec![hit.clone()],
        diagnostics(
            KnowledgeSearchState::Blocked,
            KnowledgeReasonCode::SearchReady,
            1,
            1,
        ),
    )
    .is_err());
    assert!(KnowledgeSearchResult::new(
        vec![hit; MAX_KNOWLEDGE_TOP_K + 1],
        diagnostics(
            KnowledgeSearchState::Ready,
            KnowledgeReasonCode::SearchReady,
            MAX_KNOWLEDGE_TOP_K + 1,
            MAX_KNOWLEDGE_TOP_K + 1,
        ),
    )
    .is_err());

    let large_hit = KnowledgeHit {
        citation: KnowledgeCitation {
            reference: sample_reference()?,
            title: KnowledgeTitle::new("Large result")?,
        },
        excerpt: KnowledgeExcerpt::new("x".repeat(MAX_KNOWLEDGE_EXCERPT_BYTES))?,
        relevance: KnowledgeRelevance::new(1, None)?,
        freshness: KnowledgeFreshness { updated_at: None },
        metadata: KnowledgeMetadata::empty(),
    };
    let large_hit_count = (MAX_KNOWLEDGE_RESULT_BYTES / MAX_KNOWLEDGE_EXCERPT_BYTES) + 1;
    assert!(large_hit_count <= MAX_KNOWLEDGE_TOP_K);
    assert!(KnowledgeSearchResult::new(
        vec![large_hit; large_hit_count],
        diagnostics(
            KnowledgeSearchState::Ready,
            KnowledgeReasonCode::SearchReady,
            large_hit_count,
            large_hit_count,
        ),
    )
    .is_err());
    Ok(())
}

#[test]
fn knowledge_result_serialization_exposes_only_bounded_public_fields() -> anyhow::Result<()> {
    let hit = sample_hit()?;
    let result = KnowledgeSearchResult::new(
        vec![hit],
        diagnostics(
            KnowledgeSearchState::Ready,
            KnowledgeReasonCode::SearchReady,
            1,
            1,
        ),
    )?;
    let json = serde_json::to_string(&result)?;
    let debug = format!("{result:?}");

    assert!(json.contains("\"citation\""));
    assert!(json.contains("\"reference\""));
    for forbidden in ["credential_value", "raw_response", "vendor_client"] {
        assert!(!json.contains(forbidden));
        assert!(!debug.contains(forbidden));
    }
    Ok(())
}

#[test]
fn knowledge_capabilities_are_static_bounded_data() -> anyhow::Result<()> {
    let capabilities = KnowledgeBackendCapabilities::new(
        true,
        false,
        false,
        true,
        true,
        true,
        true,
        MAX_KNOWLEDGE_QUERY_BYTES,
        MAX_KNOWLEDGE_TOP_K,
        MAX_KNOWLEDGE_TOP_K,
        MAX_KNOWLEDGE_RESULT_BYTES,
    )?;
    assert!(capabilities.keyword);
    assert!(capabilities.citations);
    assert!(!capabilities.vector);

    assert!(KnowledgeBackendCapabilities::new(
        true, false, false, false, false, false, true, 0, 1, 1, 1,
    )
    .is_err());
    assert!(KnowledgeBackendCapabilities::new(
        true,
        false,
        false,
        false,
        false,
        false,
        true,
        MAX_KNOWLEDGE_QUERY_BYTES,
        MAX_KNOWLEDGE_TOP_K + 1,
        MAX_KNOWLEDGE_TOP_K,
        MAX_KNOWLEDGE_RESULT_BYTES,
    )
    .is_err());
    assert!(KnowledgeBackendCapabilities::new(
        true,
        false,
        false,
        false,
        false,
        false,
        true,
        MAX_KNOWLEDGE_QUERY_BYTES,
        MAX_KNOWLEDGE_TOP_K,
        MAX_KNOWLEDGE_TOP_K,
        MAX_KNOWLEDGE_RESULT_BYTES + 1,
    )
    .is_err());
    Ok(())
}

fn sample_capabilities() -> anyhow::Result<KnowledgeBackendCapabilities> {
    KnowledgeBackendCapabilities::new(
        true,
        false,
        false,
        true,
        true,
        true,
        true,
        MAX_KNOWLEDGE_QUERY_BYTES,
        MAX_KNOWLEDGE_TOP_K,
        MAX_KNOWLEDGE_TOP_K,
        MAX_KNOWLEDGE_RESULT_BYTES,
    )
}

#[test]
fn knowledge_descriptor_carries_policy_references_and_static_capabilities() -> anyhow::Result<()> {
    let default_policy = KnowledgeBackendPolicy::default();
    assert!(default_policy.enabled);
    assert!(!default_policy.required);
    assert_eq!(
        default_policy.prompt_retrieval,
        KnowledgePromptRetrievalPolicy::Disabled
    );

    let credential_ref = CredentialReference::new("docs-api")?;
    let descriptor = KnowledgeBackendDescriptor::new(
        KnowledgeBackendId::new("docs")?,
        KnowledgeTitle::new("Documentation")?,
        KnowledgeAdapterKind::new("filesystem")?,
        KnowledgeBackendPolicy {
            enabled: true,
            required: true,
            prompt_retrieval: KnowledgePromptRetrievalPolicy::Automatic,
        },
        KnowledgeBackendLocation::FilesystemRoot(std::env::current_dir()?),
        KnowledgeBackendSourceScope::Workspace,
        vec![credential_ref.clone()],
        Some(ExternalSourceTrustPolicyId::new_for_test(
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
        )?),
        KnowledgeBackendAccessPolicy {
            allow_network: false,
            allow_local_process: false,
        },
        sample_capabilities()?,
    )?;

    assert!(descriptor.policy.required);
    assert_eq!(descriptor.adapter_kind.as_str(), "filesystem");
    assert_eq!(descriptor.credential_refs, vec![credential_ref.clone()]);
    assert!(!descriptor.access_policy.allow_network);
    assert!(matches!(
        descriptor.source_scope,
        KnowledgeBackendSourceScope::Workspace
    ));

    assert!(KnowledgeBackendDescriptor::new(
        KnowledgeBackendId::new("docs")?,
        KnowledgeTitle::new("Documentation")?,
        KnowledgeAdapterKind::new("remote")?,
        KnowledgeBackendPolicy::default(),
        KnowledgeBackendLocation::Endpoint(KnowledgeUri::new("https://example.test/search")?),
        KnowledgeBackendSourceScope::Profile,
        vec![credential_ref.clone(), credential_ref],
        None,
        KnowledgeBackendAccessPolicy {
            allow_network: true,
            allow_local_process: false,
        },
        sample_capabilities()?,
    )
    .is_err());

    let too_many_refs = (0..=MAX_KNOWLEDGE_CREDENTIAL_REFS)
        .map(|index| CredentialReference::new(format!("credential-{index}")))
        .collect::<anyhow::Result<Vec<_>>>()?;
    assert!(KnowledgeBackendDescriptor::new(
        KnowledgeBackendId::new("docs")?,
        KnowledgeTitle::new("Documentation")?,
        KnowledgeAdapterKind::new("remote")?,
        KnowledgeBackendPolicy::default(),
        KnowledgeBackendLocation::Endpoint(KnowledgeUri::new("https://example.test/search")?),
        KnowledgeBackendSourceScope::Profile,
        too_many_refs,
        None,
        KnowledgeBackendAccessPolicy {
            allow_network: true,
            allow_local_process: false,
        },
        sample_capabilities()?,
    )
    .is_err());

    let error = KnowledgeStaticValidationError {
        backend_id: Some(KnowledgeBackendId::new("docs")?),
        reason_code: KnowledgeReasonCode::BackendInvalidConfig,
        message: KnowledgeReasonMessage::new("invalid descriptor")?,
    };
    assert_eq!(
        error.reason_code.as_str(),
        "knowledge.backend.invalid_config"
    );
    Ok(())
}

#[test]
fn knowledge_request_scope_is_not_wire_deserializable() {
    let source = include_str!("../src/knowledge.rs");
    let start = source
        .find("pub struct KnowledgeRequestScope")
        .expect("scope declaration");
    let declaration_start = source[..start]
        .rfind("#[derive")
        .expect("scope derive declaration");
    let declaration_end = source[start..]
        .find("\n}\n")
        .map(|offset| start + offset + 3)
        .expect("scope declaration end");
    let declaration = &source[declaration_start..declaration_end];

    assert!(declaration.contains("Serialize"));
    assert!(!declaration.contains("Deserialize"));
    for field in [
        "workspace_id",
        "authorization_root",
        "session_id",
        "origin",
        "allowed_backend_ids",
    ] {
        assert!(declaration.contains(field));
        assert!(!declaration.contains(&format!("pub {field}")));
    }
}

#[test]
fn knowledge_capability_surface_contains_no_health_or_management_fields() {
    let source = include_str!("../src/knowledge.rs");
    let start = source
        .find("pub struct KnowledgeBackendCapabilities")
        .expect("capability declaration");
    let end = source[start..]
        .find("\n}\n")
        .map(|offset| start + offset + 3)
        .expect("capability declaration end");
    let declaration = &source[start..end];

    for forbidden in [
        "healthy:", "ready:", "admin:", "ingest:", "delete:", "rebuild:",
    ] {
        assert!(!declaration.contains(forbidden));
    }
}
