use zen_agent_domain::{
    KnowledgeBackendId, KnowledgeCandidateIdentity, KnowledgeChunkId, KnowledgeContentDigest,
    KnowledgeDocumentId, KnowledgeReference, KnowledgeSourceId,
};

#[test]
fn knowledge_candidate_identity_preserves_document_and_chunk_tuple_semantics() {
    let document = identity(None);
    let chunk = identity(Some("install"));

    assert_ne!(document, chunk);
    assert_ne!(
        document.context_candidate_id(),
        chunk.context_candidate_id()
    );
    assert!(document
        .context_candidate_id()
        .as_str()
        .contains("document"));
    assert!(chunk
        .context_candidate_id()
        .as_str()
        .contains("chunk:install"));
    assert_ne!(identity(Some("install")), identity(Some("verify")));
}

#[test]
fn identity_ignores_digest_and_backend_rank_like_display_data() {
    let mut first = reference(Some("install"));
    first.content_digest = Some(KnowledgeContentDigest::new("sha256-a").unwrap());
    let mut conflicting = first.clone();
    conflicting.content_digest = Some(KnowledgeContentDigest::new("sha256-b").unwrap());

    let first_identity = KnowledgeCandidateIdentity::from_reference(&first);
    let conflicting_identity = KnowledgeCandidateIdentity::from_reference(&conflicting);
    assert_eq!(first_identity, conflicting_identity);
    assert_eq!(
        first_identity.context_candidate_id().as_str(),
        "knowledge:docs:guide:setup:chunk:install"
    );
    assert!(!first_identity.context_candidate_id().as_str().contains('1'));
}

fn identity(chunk: Option<&str>) -> KnowledgeCandidateIdentity {
    KnowledgeCandidateIdentity::from_reference(&reference(chunk))
}

fn reference(chunk: Option<&str>) -> KnowledgeReference {
    KnowledgeReference {
        backend_id: KnowledgeBackendId::new("docs").unwrap(),
        source_id: KnowledgeSourceId::new("guide").unwrap(),
        document_id: KnowledgeDocumentId::new("setup").unwrap(),
        chunk_id: chunk.map(|value| KnowledgeChunkId::new(value).unwrap()),
        uri: None,
        content_digest: None,
    }
}
