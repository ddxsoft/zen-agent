use zen_agent_app::normalize_knowledge_hits;
use zen_agent_domain::{
    KnowledgeBackendId, KnowledgeChunkId, KnowledgeCitation, KnowledgeContentDigest,
    KnowledgeDocumentId, KnowledgeExcerpt, KnowledgeFreshness, KnowledgeHit, KnowledgeMetadata,
    KnowledgeReference, KnowledgeRelevance, KnowledgeSourceId, KnowledgeTitle, KnowledgeUri,
    RecallDecisionReason,
};

#[test]
fn knowledge_identity_keeps_distinct_chunks_and_is_permutation_stable() {
    let first = hit(
        "docs",
        "guide",
        "setup",
        Some("a"),
        None,
        None,
        700,
        2,
        "first",
    );
    let second = hit(
        "docs",
        "guide",
        "setup",
        Some("b"),
        None,
        None,
        800,
        1,
        "second",
    );

    let left = normalize_knowledge_hits(vec![first.clone(), second.clone()]);
    let right = normalize_knowledge_hits(vec![second, first]);

    assert_eq!(left, right);
    assert_eq!(left.hits.len(), 2);
    assert_eq!(
        left.hits[0]
            .citation
            .reference
            .chunk_id
            .as_ref()
            .unwrap()
            .as_str(),
        "b"
    );
    assert_eq!(
        left.hits[1]
            .citation
            .reference
            .chunk_id
            .as_ref()
            .unwrap()
            .as_str(),
        "a"
    );
}

#[test]
fn knowledge_digest_alias_keeps_stable_best_representative() {
    let lower = hit(
        "zeta",
        "guide",
        "setup",
        None,
        None,
        Some("same"),
        700,
        1,
        "lower",
    );
    let best = hit(
        "alpha",
        "guide",
        "setup",
        None,
        None,
        Some("same"),
        900,
        99,
        "best",
    );

    let output = normalize_knowledge_hits(vec![lower, best]);

    assert_eq!(output.hits.len(), 1);
    assert_eq!(output.hits[0].excerpt.as_str(), "best");
    assert_eq!(
        reason_count(&output, RecallDecisionReason::KnowledgeContentAlias),
        1
    );
}

#[test]
fn knowledge_identity_conflict_drops_every_tuple_member() {
    let first = hit(
        "docs",
        "guide",
        "setup",
        Some("a"),
        None,
        Some("digest-a"),
        900,
        1,
        "unsafe-a",
    );
    let second = hit(
        "docs",
        "guide",
        "setup",
        Some("a"),
        None,
        Some("digest-b"),
        800,
        2,
        "unsafe-b",
    );

    let output = normalize_knowledge_hits(vec![first, second]);

    assert!(output.hits.is_empty());
    assert_eq!(
        reason_count(&output, RecallDecisionReason::KnowledgeIdentityConflict),
        2
    );
}

#[test]
fn canonical_uri_preserves_query_and_fragment_identity() {
    let first = hit(
        "docs",
        "guide",
        "a",
        None,
        Some("HTTPS://EXAMPLE.COM/guide/#chunk-a"),
        None,
        900,
        1,
        "a",
    );
    let second = hit(
        "docs",
        "guide",
        "b",
        None,
        Some("https://example.com/guide/#chunk-b"),
        None,
        800,
        2,
        "b",
    );

    let output = normalize_knowledge_hits(vec![first, second]);

    assert_eq!(output.hits.len(), 2);
}

#[test]
fn invalid_deserialized_relevance_is_rejected_before_selection() {
    let valid = hit(
        "docs", "guide", "setup", None, None, None, 900, 1, "invalid",
    );
    let mut value = serde_json::to_value(valid).unwrap();
    value["relevance"]["score_millis"] = serde_json::json!(1001);
    let invalid: KnowledgeHit = serde_json::from_value(value).unwrap();

    let output = normalize_knowledge_hits(vec![invalid]);

    assert!(output.hits.is_empty());
    assert_eq!(
        reason_count(&output, RecallDecisionReason::InvalidChannelScore),
        1
    );
}

fn reason_count(
    output: &zen_agent_app::KnowledgeIdentitySelection,
    reason: RecallDecisionReason,
) -> u32 {
    output
        .reason_counts
        .iter()
        .find(|item| item.reason == reason)
        .map_or(0, |item| item.count)
}

#[allow(clippy::too_many_arguments)]
fn hit(
    backend: &str,
    source: &str,
    document: &str,
    chunk: Option<&str>,
    uri: Option<&str>,
    digest: Option<&str>,
    score: u16,
    backend_rank: u32,
    excerpt: &str,
) -> KnowledgeHit {
    KnowledgeHit {
        citation: KnowledgeCitation {
            reference: KnowledgeReference {
                backend_id: KnowledgeBackendId::new(backend).unwrap(),
                source_id: KnowledgeSourceId::new(source).unwrap(),
                document_id: KnowledgeDocumentId::new(document).unwrap(),
                chunk_id: chunk.map(|value| KnowledgeChunkId::new(value).unwrap()),
                uri: uri.map(|value| KnowledgeUri::new(value).unwrap()),
                content_digest: digest.map(|value| KnowledgeContentDigest::new(value).unwrap()),
            },
            title: KnowledgeTitle::new(document).unwrap(),
        },
        excerpt: KnowledgeExcerpt::new(excerpt).unwrap(),
        relevance: KnowledgeRelevance::new(backend_rank, Some(score)).unwrap(),
        freshness: KnowledgeFreshness { updated_at: None },
        metadata: KnowledgeMetadata::empty(),
    }
}
