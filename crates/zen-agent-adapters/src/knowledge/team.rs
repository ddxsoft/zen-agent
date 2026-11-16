//! Team project bindings are checked before delegating any retrieval or fetch.
use crate::SqliteRuntimeStateStore;
use anyhow::{ensure, Result};
use async_trait::async_trait;
use std::sync::Arc;
use zen_agent_domain::*;
use zen_agent_ports::*;
pub struct TeamKnowledgeRegistry {
    inner: Arc<dyn KnowledgeBackendRegistryPort>,
    store: Arc<dyn TeamKnowledgeStorePort>,
}
impl TeamKnowledgeRegistry {
    pub fn new(
        inner: Arc<dyn KnowledgeBackendRegistryPort>,
        store: Arc<dyn TeamKnowledgeStorePort>,
    ) -> Self {
        Self { inner, store }
    }
    async fn sources(
        &self,
        scope: &KnowledgeRequestScope,
        id: &KnowledgeBackendId,
    ) -> Result<Vec<KnowledgeSourceId>> {
        sources(self.store.as_ref(), scope, id).await
    }
}
async fn sources(
    store: &dyn TeamKnowledgeStorePort,
    scope: &KnowledgeRequestScope,
    id: &KnowledgeBackendId,
) -> Result<Vec<KnowledgeSourceId>> {
    let owner = scope
        .retrieval_owner()
        .ok_or_else(|| anyhow::anyhow!("knowledge.team_scope_required"))?;
    ensure!(
        owner.user_id != UserId::local_single_user() && scope.allowed_backend_ids().contains(id),
        "knowledge.access_denied"
    );
    let session = store
        .get_session_for_owner(&owner.user_id, &owner.session_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("knowledge.access_denied"))?;
    ensure!(
        session.project_id.is_some()
            && session.project_id == owner.project_id
            && session.workspace_id == owner.workspace_id
            && session.authorization_root == scope.authorization_root(),
        "knowledge.access_denied"
    );
    let project_id = owner.project_id.unwrap();
    let ids = store
        .list_project_knowledge_sources(&project_id, &owner.user_id, id)
        .await?;
    ensure!(!ids.is_empty(), "knowledge.binding_unavailable");
    Ok(ids)
}

#[async_trait]
impl TeamKnowledgeSourceBindingPort for SqliteRuntimeStateStore {
    async fn list_project_knowledge_sources(
        &self,
        project_id: &ProjectId,
        user_id: &UserId,
        backend_id: &KnowledgeBackendId,
    ) -> Result<Vec<KnowledgeSourceId>> {
        let ids: Vec<String> = sqlx::query_scalar("SELECT k.source_id FROM team_knowledge_sources k JOIN team_projects p ON p.project_id=k.project_id JOIN team_project_members m ON m.project_id=k.project_id WHERE k.project_id=? AND k.backend_id=? AND p.enabled=1 AND m.user_id=? ORDER BY k.source_id")
            .bind(project_id.0.to_string())
            .bind(backend_id.as_str())
            .bind(user_id.0.to_string())
            .fetch_all(&self.pool)
            .await?;
        ids.into_iter().map(KnowledgeSourceId::new).collect()
    }
}
#[async_trait]
impl KnowledgeBackendRegistryPort for TeamKnowledgeRegistry {
    async fn list_descriptors(
        &self,
        scope: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeBackendDescriptor>> {
        let mut result = Vec::new();
        for d in self.inner.list_descriptors(scope).await? {
            if self.sources(scope, &d.backend_id).await.is_ok() {
                result.push(d);
            }
        }
        Ok(result)
    }
    async fn inspect_descriptor(
        &self,
        scope: &KnowledgeRequestScope,
        id: &KnowledgeBackendId,
    ) -> Result<KnowledgeDescriptorLookup> {
        if self.sources(scope, id).await.is_err() {
            return Ok(KnowledgeDescriptorLookup::NotFound {
                backend_id: id.clone(),
                reason_code: KnowledgeReasonCode::BackendNotFound,
            });
        }
        self.inner.inspect_descriptor(scope, id).await
    }
    async fn resolve_workspace_descriptors(
        &self,
        scope: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeBackendDescriptor>> {
        let mut result = Vec::new();
        for d in self.inner.resolve_workspace_descriptors(scope).await? {
            if self.sources(scope, &d.backend_id).await.is_ok() {
                result.push(d);
            }
        }
        Ok(result)
    }
    async fn resolve_retriever(
        &self,
        scope: &KnowledgeRequestScope,
        id: &KnowledgeBackendId,
    ) -> Result<KnowledgeRetrieverLookup> {
        self.sources(scope, id).await?;
        match self.inner.resolve_retriever(scope, id).await? {
            KnowledgeRetrieverLookup::Found(inner) => {
                ensure!(
                    inner.supports_source_scope(),
                    "knowledge.backend_scope_unsupported"
                );
                Ok(KnowledgeRetrieverLookup::Found(Arc::new(TeamRetriever {
                    inner,
                    store: self.store.clone(),
                    scope: scope.clone(),
                    backend: id.clone(),
                })))
            }
            other => Ok(other),
        }
    }
    async fn static_validation_errors(
        &self,
        _scope: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeStaticValidationError>> {
        Ok(Vec::new())
    }
}
struct TeamRetriever {
    inner: Arc<dyn KnowledgeRetrieverPort>,
    store: Arc<dyn TeamKnowledgeStorePort>,
    scope: KnowledgeRequestScope,
    backend: KnowledgeBackendId,
}
#[async_trait]
impl KnowledgeRetrieverPort for TeamRetriever {
    fn supports_source_scope(&self) -> bool {
        true
    }
    async fn capabilities(&self) -> Result<KnowledgeBackendCapabilities> {
        sources(self.store.as_ref(), &self.scope, &self.backend).await?;
        self.inner.capabilities().await
    }
    async fn search(&self, mut query: KnowledgeQuery) -> Result<KnowledgeSearchResult> {
        ensure!(
            query.scope == self.scope && query.backend_ids.iter().all(|id| *id == self.backend),
            "knowledge.access_denied"
        );
        let allowed = sources(self.store.as_ref(), &self.scope, &self.backend).await?;
        ensure!(
            query.source_ids.iter().all(|id| allowed.contains(id)),
            "knowledge.access_denied"
        );
        if query.source_ids.is_empty() {
            query.source_ids = allowed.clone();
        }
        let result = self.inner.search(query).await?;
        ensure!(
            result
                .hits
                .iter()
                .all(|h| h.citation.reference.backend_id == self.backend
                    && allowed.contains(&h.citation.reference.source_id)),
            "knowledge.backend_scope_escaped"
        );
        ensure!(
            sources(self.store.as_ref(), &self.scope, &self.backend).await? == allowed,
            "knowledge.authorization_changed"
        );
        Ok(result)
    }
    async fn fetch(&self, reference: KnowledgeReference) -> Result<Option<KnowledgeDocument>> {
        self.fetch_with_request(KnowledgeFetchRequest {
            scope: Some(self.scope.clone()),
            reference,
            deadline: time::OffsetDateTime::now_utc() + time::Duration::seconds(5),
        })
        .await
    }
    async fn fetch_with_request(
        &self,
        mut request: KnowledgeFetchRequest,
    ) -> Result<Option<KnowledgeDocument>> {
        ensure!(
            request.scope.as_ref().is_none_or(|s| *s == self.scope),
            "knowledge.access_denied"
        );
        let allowed = sources(self.store.as_ref(), &self.scope, &self.backend).await?;
        ensure!(
            request.reference.backend_id == self.backend
                && allowed.contains(&request.reference.source_id),
            "knowledge.access_denied"
        );
        request.scope = Some(self.scope.clone());
        let reference = request.reference.clone();
        let result = self.inner.fetch_with_request(request).await?;
        ensure!(
            result
                .as_ref()
                .is_none_or(|d| d.citation.reference == reference),
            "knowledge.backend_scope_escaped"
        );
        ensure!(
            sources(self.store.as_ref(), &self.scope, &self.backend).await? == allowed,
            "knowledge.authorization_changed"
        );
        Ok(result)
    }
}
