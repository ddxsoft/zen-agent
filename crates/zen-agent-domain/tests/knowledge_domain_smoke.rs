use zen_agent_domain::knowledge::{
    KnowledgeBackendId, KnowledgeChunkId, KnowledgeContentDigest, KnowledgeDocumentId,
    KnowledgeMetadata, KnowledgeQuery, KnowledgeQueryText, KnowledgeReasonCode,
    KnowledgeRequestOrigin, KnowledgeRequestScope, KnowledgeSourceId,
    MAX_KNOWLEDGE_ALLOWED_BACKENDS, MAX_KNOWLEDGE_BACKEND_FILTERS, MAX_KNOWLEDGE_ID_BYTES,
    MAX_KNOWLEDGE_METADATA_ENTRIES, MAX_KNOWLEDGE_QUERY_BYTES, MAX_KNOWLEDGE_SOURCE_FILTERS,
    MAX_KNOWLEDGE_TOKEN_BUDGET, MAX_KNOWLEDGE_TOP_K,
};
use zen_agent_domain::{SessionId, WorkspaceId};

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
