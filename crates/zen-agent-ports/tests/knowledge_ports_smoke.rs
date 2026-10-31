use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::WorkspaceId;
use zen_agent_domain::{
    KnowledgeAdapterKind, KnowledgeBackendAccessPolicy, KnowledgeBackendCapabilities,
    KnowledgeBackendDescriptor, KnowledgeBackendId, KnowledgeBackendLocation,
    KnowledgeBackendPolicy, KnowledgeBackendSourceScope, KnowledgeCitation, KnowledgeDocument,
    KnowledgeDocumentContent, KnowledgeDocumentId, KnowledgeExcerpt, KnowledgeFreshness,
    KnowledgeHit, KnowledgeMetadata, KnowledgeQuery, KnowledgeQueryText, KnowledgeReasonCode,
    KnowledgeReasonMessage, KnowledgeReference, KnowledgeRelevance, KnowledgeRequestOrigin,
    KnowledgeRequestScope, KnowledgeSearchDiagnostics, KnowledgeSearchResult, KnowledgeSearchState,
    KnowledgeSourceId, KnowledgeStaticValidationError, KnowledgeTitle, MAX_KNOWLEDGE_QUERY_BYTES,
    MAX_KNOWLEDGE_RESULT_BYTES, MAX_KNOWLEDGE_TOP_K,
};
use zen_agent_ports::{
    KnowledgeBackendRegistryPort, KnowledgeDescriptorLookup, KnowledgeRetrieverLookup,
    KnowledgeRetrieverPort,
};

fn sample_capabilities() -> Result<KnowledgeBackendCapabilities> {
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

fn sample_reference() -> Result<KnowledgeReference> {
    Ok(KnowledgeReference {
        backend_id: KnowledgeBackendId::new("docs")?,
        source_id: KnowledgeSourceId::new("handbook")?,
        document_id: KnowledgeDocumentId::new("architecture.md")?,
        chunk_id: None,
        uri: None,
        content_digest: None,
    })
}

fn sample_hit() -> Result<KnowledgeHit> {
    Ok(KnowledgeHit {
        citation: KnowledgeCitation {
            reference: sample_reference()?,
            title: KnowledgeTitle::new("Architecture")?,
        },
        excerpt: KnowledgeExcerpt::new("Knowledge backend contract")?,
        relevance: KnowledgeRelevance::new(1, Some(900))?,
        freshness: KnowledgeFreshness { updated_at: None },
        metadata: KnowledgeMetadata::empty(),
    })
}

fn sample_result() -> Result<KnowledgeSearchResult> {
    KnowledgeSearchResult::new(
        vec![sample_hit()?],
        KnowledgeSearchDiagnostics {
            backend_request_id: None,
            state: KnowledgeSearchState::Ready,
            reason_code: KnowledgeReasonCode::SearchReady,
            message: None,
            candidate_count: 1,
            returned_count: 1,
            truncated: false,
        },
    )
}

fn sample_document() -> Result<KnowledgeDocument> {
    Ok(KnowledgeDocument {
        citation: KnowledgeCitation {
            reference: sample_reference()?,
            title: KnowledgeTitle::new("Architecture")?,
        },
        content: KnowledgeDocumentContent::new("# Architecture")?,
        content_type: None,
        freshness: KnowledgeFreshness { updated_at: None },
        metadata: KnowledgeMetadata::empty(),
    })
}

fn sample_query() -> Result<KnowledgeQuery> {
    let backend_id = KnowledgeBackendId::new("docs")?;
    let scope = KnowledgeRequestScope::from_trusted_context(
        WorkspaceId("workspace-a".to_owned()),
        std::env::current_dir()?,
        None,
        KnowledgeRequestOrigin::Operator,
        [backend_id.clone()],
    )?;
    KnowledgeQuery::new(
        scope,
        KnowledgeQueryText::new("architecture")?,
        vec![backend_id],
        Vec::new(),
        KnowledgeMetadata::empty(),
        1,
        512,
        time::OffsetDateTime::now_utc(),
    )
}

struct FakeKnowledgeRetriever {
    capabilities: KnowledgeBackendCapabilities,
    result: KnowledgeSearchResult,
    document: KnowledgeDocument,
}

#[async_trait]
impl KnowledgeRetrieverPort for FakeKnowledgeRetriever {
    async fn capabilities(&self) -> Result<KnowledgeBackendCapabilities> {
        Ok(self.capabilities.clone())
    }

    async fn search(&self, _query: KnowledgeQuery) -> Result<KnowledgeSearchResult> {
        Ok(self.result.clone())
    }

    async fn fetch(&self, _reference: KnowledgeReference) -> Result<Option<KnowledgeDocument>> {
        Ok(Some(self.document.clone()))
    }
}

fn assert_send_sync<T: Send + Sync>(_: &T) {}

#[tokio::test]
async fn knowledge_retriever_is_object_safe_and_read_only() -> Result<()> {
    let retriever: Arc<dyn KnowledgeRetrieverPort> = Arc::new(FakeKnowledgeRetriever {
        capabilities: sample_capabilities()?,
        result: sample_result()?,
        document: sample_document()?,
    });
    assert_send_sync(&retriever);

    let capabilities = retriever.capabilities().await?;
    let result = retriever.search(sample_query()?).await?;
    let document = retriever.fetch(sample_reference()?).await?;

    assert!(capabilities.keyword);
    assert_eq!(result.hits.len(), 1);
    assert!(document.is_some());
    Ok(())
}

fn sample_descriptor() -> Result<KnowledgeBackendDescriptor> {
    KnowledgeBackendDescriptor::new(
        KnowledgeBackendId::new("docs")?,
        KnowledgeTitle::new("Documentation")?,
        KnowledgeAdapterKind::new("filesystem")?,
        KnowledgeBackendPolicy {
            enabled: true,
            required: true,
            ..KnowledgeBackendPolicy::default()
        },
        KnowledgeBackendLocation::FilesystemRoot(std::env::current_dir()?),
        KnowledgeBackendSourceScope::Workspace,
        Vec::new(),
        None,
        KnowledgeBackendAccessPolicy {
            allow_network: false,
            allow_local_process: false,
        },
        sample_capabilities()?,
    )
}

struct FakeKnowledgeBackendRegistry {
    descriptors: Vec<KnowledgeBackendDescriptor>,
    retriever: Option<Arc<dyn KnowledgeRetrieverPort>>,
    errors: Vec<KnowledgeStaticValidationError>,
}

#[async_trait]
impl KnowledgeBackendRegistryPort for FakeKnowledgeBackendRegistry {
    async fn list_descriptors(
        &self,
        _scope: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeBackendDescriptor>> {
        Ok(self.descriptors.clone())
    }

    async fn inspect_descriptor(
        &self,
        _scope: &KnowledgeRequestScope,
        backend_id: &KnowledgeBackendId,
    ) -> Result<KnowledgeDescriptorLookup> {
        Ok(self
            .descriptors
            .iter()
            .find(|descriptor| descriptor.backend_id == *backend_id)
            .cloned()
            .map(KnowledgeDescriptorLookup::Found)
            .unwrap_or_else(|| KnowledgeDescriptorLookup::NotFound {
                backend_id: backend_id.clone(),
                reason_code: KnowledgeReasonCode::BackendNotFound,
            }))
    }

    async fn resolve_workspace_descriptors(
        &self,
        _scope: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeBackendDescriptor>> {
        Ok(self.descriptors.clone())
    }

    async fn resolve_retriever(
        &self,
        _scope: &KnowledgeRequestScope,
        backend_id: &KnowledgeBackendId,
    ) -> Result<KnowledgeRetrieverLookup> {
        Ok(match &self.retriever {
            Some(retriever)
                if self
                    .descriptors
                    .iter()
                    .any(|descriptor| descriptor.backend_id == *backend_id) =>
            {
                KnowledgeRetrieverLookup::Found(Arc::clone(retriever))
            }
            _ => KnowledgeRetrieverLookup::NotFound {
                backend_id: backend_id.clone(),
                reason_code: KnowledgeReasonCode::BackendNotFound,
            },
        })
    }

    async fn static_validation_errors(
        &self,
        _scope: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeStaticValidationError>> {
        Ok(self.errors.clone())
    }
}

#[tokio::test]
async fn knowledge_registry_supports_empty_not_found_and_visible_descriptors() -> Result<()> {
    let scope = sample_query()?.scope;
    let unknown = KnowledgeBackendId::new("unknown")?;
    let empty: Arc<dyn KnowledgeBackendRegistryPort> = Arc::new(FakeKnowledgeBackendRegistry {
        descriptors: Vec::new(),
        retriever: None,
        errors: Vec::new(),
    });
    assert_send_sync(&empty);
    assert!(empty.list_descriptors(&scope).await?.is_empty());
    assert!(matches!(
        empty.inspect_descriptor(&scope, &unknown).await?,
        KnowledgeDescriptorLookup::NotFound {
            reason_code: KnowledgeReasonCode::BackendNotFound,
            ..
        }
    ));
    assert!(matches!(
        empty.resolve_retriever(&scope, &unknown).await?,
        KnowledgeRetrieverLookup::NotFound {
            reason_code: KnowledgeReasonCode::BackendNotFound,
            ..
        }
    ));

    let retriever: Arc<dyn KnowledgeRetrieverPort> = Arc::new(FakeKnowledgeRetriever {
        capabilities: sample_capabilities()?,
        result: sample_result()?,
        document: sample_document()?,
    });
    let registry: Arc<dyn KnowledgeBackendRegistryPort> = Arc::new(FakeKnowledgeBackendRegistry {
        descriptors: vec![sample_descriptor()?],
        retriever: Some(retriever),
        errors: vec![KnowledgeStaticValidationError {
            backend_id: Some(KnowledgeBackendId::new("invalid")?),
            reason_code: KnowledgeReasonCode::BackendInvalidConfig,
            message: KnowledgeReasonMessage::new("invalid descriptor")?,
        }],
    });

    let visible = registry.resolve_workspace_descriptors(&scope).await?;
    assert_eq!(visible.len(), 1);
    assert!(visible[0].policy.required);
    assert!(visible[0].capabilities.keyword);
    assert!(matches!(
        registry
            .inspect_descriptor(&scope, &KnowledgeBackendId::new("docs")?)
            .await?,
        KnowledgeDescriptorLookup::Found(_)
    ));
    assert!(matches!(
        registry
            .resolve_retriever(&scope, &KnowledgeBackendId::new("docs")?)
            .await?,
        KnowledgeRetrieverLookup::Found(_)
    ));
    assert_eq!(registry.static_validation_errors(&scope).await?.len(), 1);
    Ok(())
}

#[test]
fn knowledge_port_trait_shapes_are_frozen() {
    let source = include_str!("../src/knowledge.rs");
    let retriever_start = source
        .find("pub trait KnowledgeRetrieverPort")
        .expect("retriever trait");
    let retriever_end = source
        .find("pub enum KnowledgeDescriptorLookup")
        .expect("descriptor lookup");
    let retriever = &source[retriever_start..retriever_end];
    assert_eq!(retriever.matches("async fn ").count(), 4);
    for method in ["capabilities", "search", "fetch", "fetch_with_request"] {
        assert_eq!(retriever.matches(&format!("async fn {method}(")).count(), 1);
    }

    let registry_start = source
        .find("pub trait KnowledgeBackendRegistryPort")
        .expect("registry trait");
    let registry = &source[registry_start..];
    assert_eq!(registry.matches("async fn ").count(), 5);
    for method in [
        "list_descriptors",
        "inspect_descriptor",
        "resolve_workspace_descriptors",
        "resolve_retriever",
        "static_validation_errors",
    ] {
        assert_eq!(registry.matches(&format!("async fn {method}")).count(), 1);
    }

    for forbidden_method in ["ingest", "write", "delete", "rebuild", "rank", "check"] {
        assert!(!retriever.contains(&format!("async fn {forbidden_method}")));
        assert!(!registry.contains(&format!("async fn {forbidden_method}")));
    }
    assert!(!source.contains("zen_agent_domain::memory"));
}

#[test]
fn knowledge_public_surface_has_no_admin_or_vector_payload() {
    let domain = include_str!("../../zen-agent-domain/src/knowledge.rs");
    let ports = include_str!("../src/knowledge.rs");
    let public_contract = format!("{domain}\n{ports}");
    let forbidden = [
        "KnowledgeAdminPort",
        "MemoryId",
        "MemoryRecord",
        "MemoryRecallQuery",
        "embedding_vector",
        "query_vector",
        "credential_value",
    ];

    for token in forbidden {
        assert!(
            !public_contract.contains(token),
            "Knowledge public contract contains forbidden token: {token}"
        );
    }
}
