use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    KnowledgeBackendCapabilities, KnowledgeBackendDescriptor, KnowledgeBackendId,
    KnowledgeDocument, KnowledgeQuery, KnowledgeReasonCode, KnowledgeReference,
    KnowledgeRequestScope, KnowledgeSearchResult, KnowledgeStaticValidationError,
};

/// Deadline for this fetch operation; existing adapters retain their fetch implementation.
#[derive(Debug, Clone)]
pub struct KnowledgeFetchRequest {
    pub scope: Option<KnowledgeRequestScope>,
    pub reference: KnowledgeReference,
    pub deadline: time::OffsetDateTime,
}

#[async_trait]
pub trait KnowledgeRetrieverPort: Send + Sync {
    /// True only when source_ids constrain the backend before retrieval.
    fn supports_source_scope(&self) -> bool {
        false
    }
    async fn capabilities(&self) -> Result<KnowledgeBackendCapabilities>;

    async fn search(&self, query: KnowledgeQuery) -> Result<KnowledgeSearchResult>;

    async fn fetch(&self, reference: KnowledgeReference) -> Result<Option<KnowledgeDocument>>;

    async fn fetch_with_request(
        &self,
        request: KnowledgeFetchRequest,
    ) -> Result<Option<KnowledgeDocument>> {
        self.fetch(request.reference).await
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KnowledgeDescriptorLookup {
    Found(KnowledgeBackendDescriptor),
    NotFound {
        backend_id: KnowledgeBackendId,
        reason_code: KnowledgeReasonCode,
    },
}

pub enum KnowledgeRetrieverLookup {
    Found(Arc<dyn KnowledgeRetrieverPort>),
    NotFound {
        backend_id: KnowledgeBackendId,
        reason_code: KnowledgeReasonCode,
    },
}

#[async_trait]
pub trait KnowledgeBackendRegistryPort: Send + Sync {
    /// Discover automatic sources, or revalidate an existing selection. Registries
    /// that need to resolve access asynchronously can use the shared deadline to
    /// report unavailable bindings before the caller's overall timeout.
    async fn prompt_descriptors(
        &self,
        scope: &KnowledgeRequestScope,
        _deadline: time::OffsetDateTime,
        selected: Option<&[KnowledgeBackendDescriptor]>,
    ) -> Result<Vec<KnowledgeBackendDescriptor>> {
        match selected {
            None => self.list_descriptors(scope).await,
            Some(_) => self.resolve_workspace_descriptors(scope).await,
        }
    }

    async fn list_descriptors(
        &self,
        scope: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeBackendDescriptor>>;

    async fn inspect_descriptor(
        &self,
        scope: &KnowledgeRequestScope,
        backend_id: &KnowledgeBackendId,
    ) -> Result<KnowledgeDescriptorLookup>;

    async fn resolve_workspace_descriptors(
        &self,
        scope: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeBackendDescriptor>>;

    async fn resolve_retriever(
        &self,
        scope: &KnowledgeRequestScope,
        backend_id: &KnowledgeBackendId,
    ) -> Result<KnowledgeRetrieverLookup>;

    async fn static_validation_errors(
        &self,
        scope: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeStaticValidationError>>;
}
