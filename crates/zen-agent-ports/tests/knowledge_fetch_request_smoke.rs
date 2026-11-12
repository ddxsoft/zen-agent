use anyhow::Result;
use async_trait::async_trait;
use std::sync::Mutex;
use time::{Duration, OffsetDateTime};
use zen_agent_domain::*;
use zen_agent_ports::{KnowledgeFetchRequest, KnowledgeRetrieverPort};
#[derive(Default)]
struct LegacyRetriever(Mutex<Option<KnowledgeReference>>);
#[async_trait]
impl KnowledgeRetrieverPort for LegacyRetriever {
    async fn capabilities(&self) -> Result<KnowledgeBackendCapabilities> {
        anyhow::bail!("unused in compatibility test")
    }
    async fn search(&self, _query: KnowledgeQuery) -> Result<KnowledgeSearchResult> {
        anyhow::bail!("unused in compatibility test")
    }
    async fn fetch(&self, reference: KnowledgeReference) -> Result<Option<KnowledgeDocument>> {
        *self.0.lock().unwrap() = Some(reference);
        Ok(None)
    }
}
#[tokio::test]
async fn existing_retriever_implements_only_legacy_fetch_and_receives_exact_reference() -> Result<()>
{
    let retriever = LegacyRetriever::default();
    let reference = KnowledgeReference {
        backend_id: KnowledgeBackendId::new("legacy")?,
        source_id: KnowledgeSourceId::new("source")?,
        document_id: KnowledgeDocumentId::new("document")?,
        chunk_id: None,
        uri: None,
        content_digest: None,
    };
    let result = retriever
        .fetch_with_request(KnowledgeFetchRequest {
            scope: None,
            reference: reference.clone(),
            deadline: OffsetDateTime::now_utc() + Duration::seconds(5),
        })
        .await?;
    assert!(result.is_none());
    assert_eq!(*retriever.0.lock().unwrap(), Some(reference));
    Ok(())
}
