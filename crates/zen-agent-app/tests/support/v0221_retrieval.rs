#![allow(dead_code)]
use sha2::{Digest, Sha256};
use zen_agent_app::retrieval_test_support::*;
use zen_agent_domain::*;
pub fn now() -> time::OffsetDateTime {
    time::OffsetDateTime::UNIX_EPOCH + time::Duration::days(20000)
}
pub fn scope(session: &str) -> RetrievalScope {
    RetrievalScope::from_context(&zen_agent_ports::ToolExecutionContext {
        session_id: session.into(),
        ..zen_agent_ports::ToolExecutionContext::test_default()
    })
    .unwrap()
}
pub fn result(contents: &[String]) -> WebExtractResult {
    let pages = contents
        .iter()
        .enumerate()
        .map(|(i, content)| {
            let url = format!("https://example.com/{i}");
            let url_hash = format!("{:x}", Sha256::digest(url.as_bytes()));
            let hash = format!("{:x}", Sha256::digest(content.as_bytes()));
            WebPageSource {
                url: url.clone(),
                content: content.clone(),
                format: ExtractFormat::Markdown,
                source_truncated: false,
                citation: WebCitation {
                    reference: KnowledgeReference {
                        backend_id: KnowledgeBackendId::new("web.tavily").unwrap(),
                        source_id: KnowledgeSourceId::new(format!("web.{url_hash}")).unwrap(),
                        document_id: KnowledgeDocumentId::new(format!("url.{url_hash}")).unwrap(),
                        chunk_id: Some(KnowledgeChunkId::new(format!("extract.{hash}")).unwrap()),
                        uri: Some(KnowledgeUri::new(&url).unwrap()),
                        content_digest: Some(
                            KnowledgeContentDigest::from_sha256_hex(&hash).unwrap(),
                        ),
                    },
                    title: KnowledgeTitle::new(url).unwrap(),
                    kind: WebCitationKind::ExtractedPage,
                    fetched_at: now(),
                    provider: "tavily".into(),
                },
            }
        })
        .collect();
    WebExtractResult {
        pages,
        failures: vec![],
        usage: ProviderUsage::default(),
    }
}
pub fn insert(store: &WebSnapshotStore, scope: &RetrievalScope, body: &str) -> SnapshotId {
    store
        .prepare(scope, result(&[body.into()]), 1, now())
        .unwrap()
        .commit(now())
        .unwrap()
}
pub fn reason<T>(r: Result<T, RetrievalError>) -> String {
    r.err().expect("must reject").reason_code().into()
}
