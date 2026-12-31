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
    async fn visible_descriptors(
        &self,
        scope: &KnowledgeRequestScope,
        descriptors: Vec<KnowledgeBackendDescriptor>,
        deadline: Option<time::OffsetDateTime>,
    ) -> Result<Vec<KnowledgeBackendDescriptor>> {
        let mut visible = Vec::new();
        let mut unavailable = false;
        let cutoff = deadline.map(|end| {
            // Allow the adapter to report a failed binding before the enclosing
            // prompt deadline. Do not spend the remaining search time waiting
            // for optional bindings in a mixed request.
            let now = time::OffsetDateTime::now_utc();
            let budget = (end - now).max(time::Duration::ZERO);
            let required = end - (budget / 10i32).min(time::Duration::milliseconds(50));
            let optional = if descriptors.iter().any(|d| d.policy.required) {
                now + budget / 2i32
            } else {
                required
            };
            (required, optional)
        });
        for descriptor in descriptors {
            let lookup = lookup_binding(self.store.as_ref(), scope, &descriptor.backend_id);
            let binding = if let Some((required, optional)) = cutoff {
                let end = if descriptor.policy.required {
                    required
                } else {
                    optional
                };
                let remaining = (end - time::OffsetDateTime::now_utc())
                    .try_into()
                    .unwrap_or(std::time::Duration::ZERO);
                match tokio::time::timeout(remaining, lookup).await {
                    Ok(binding) if time::OffsetDateTime::now_utc() < end => binding,
                    _ => Err(anyhow::anyhow!("knowledge.binding_timeout")),
                }
            } else {
                lookup.await
            };
            match binding {
                Ok(Binding::Authorized(_)) => visible.push(descriptor),
                Ok(Binding::Denied(_)) => {}
                Err(_)
                    if descriptor.policy.enabled
                        && descriptor.policy.required
                        && descriptor.policy.prompt_retrieval
                            == KnowledgePromptRetrievalPolicy::Automatic =>
                {
                    // The project binding could not be verified. Never return the
                    // descriptor, its identifier or the underlying storage error.
                    return Err(KnowledgeBackendFailure::new(
                        KnowledgeBackendFailureKind::BindingUnavailable,
                    )
                    .into());
                }
                Err(_) => unavailable = true,
            }
        }
        if unavailable && visible.is_empty() {
            return Err(KnowledgeBackendFailure::new(
                KnowledgeBackendFailureKind::BackendUnavailable,
            )
            .into());
        }
        Ok(visible)
    }
}

enum Binding {
    Authorized(Vec<KnowledgeSourceId>),
    Denied(&'static str),
}

async fn lookup_binding(
    store: &dyn TeamKnowledgeStorePort,
    scope: &KnowledgeRequestScope,
    id: &KnowledgeBackendId,
) -> Result<Binding> {
    let Some(owner) = scope.retrieval_owner() else {
        return Ok(Binding::Denied("knowledge.team_scope_required"));
    };
    if owner.user_id == UserId::local_single_user() || !scope.allowed_backend_ids().contains(id) {
        return Ok(Binding::Denied("knowledge.access_denied"));
    }
    let Some(session) = store
        .get_session_for_owner(&owner.user_id, &owner.session_id)
        .await?
    else {
        return Ok(Binding::Denied("knowledge.access_denied"));
    };
    let Some(project_id) = owner.project_id else {
        return Ok(Binding::Denied("knowledge.access_denied"));
    };
    if session.project_id != Some(project_id)
        || session.workspace_id != owner.workspace_id
        || session.authorization_root != scope.authorization_root()
    {
        return Ok(Binding::Denied("knowledge.access_denied"));
    }
    let ids = store
        .list_project_knowledge_sources(&project_id, &owner.user_id, id)
        .await?;
    if ids.is_empty() {
        return Ok(Binding::Denied("knowledge.binding_unavailable"));
    }
    Ok(Binding::Authorized(ids))
}

async fn sources(
    store: &dyn TeamKnowledgeStorePort,
    scope: &KnowledgeRequestScope,
    id: &KnowledgeBackendId,
) -> Result<Vec<KnowledgeSourceId>> {
    match lookup_binding(store, scope, id).await? {
        Binding::Authorized(ids) => Ok(ids),
        Binding::Denied(reason) => anyhow::bail!(reason),
    }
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
    async fn prompt_descriptors(
        &self,
        scope: &KnowledgeRequestScope,
        deadline: time::OffsetDateTime,
        selected: Option<&[KnowledgeBackendDescriptor]>,
    ) -> Result<Vec<KnowledgeBackendDescriptor>> {
        let mut descriptors = self
            .inner
            .prompt_descriptors(scope, deadline, selected)
            .await?;
        descriptors.retain(|d| {
            d.policy.enabled
                && d.policy.prompt_retrieval == KnowledgePromptRetrievalPolicy::Automatic
                && scope.allowed_backend_ids().contains(&d.backend_id)
                && selected.is_none_or(|existing| existing.contains(d))
        });
        descriptors.sort_by_key(|d| !d.policy.required);
        self.visible_descriptors(scope, descriptors, Some(deadline))
            .await
    }

    async fn list_descriptors(
        &self,
        scope: &KnowledgeRequestScope,
    ) -> Result<Vec<KnowledgeBackendDescriptor>> {
        self.visible_descriptors(scope, self.inner.list_descriptors(scope).await?, None)
            .await
    }
    async fn inspect_descriptor(
        &self,
        scope: &KnowledgeRequestScope,
        id: &KnowledgeBackendId,
    ) -> Result<KnowledgeDescriptorLookup> {
        if matches!(
            lookup_binding(self.store.as_ref(), scope, id)
                .await
                .map_err(|_| {
                    KnowledgeBackendFailure::new(KnowledgeBackendFailureKind::BackendUnavailable)
                })?,
            Binding::Denied(_)
        ) {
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
        self.visible_descriptors(
            scope,
            self.inner.resolve_workspace_descriptors(scope).await?,
            None,
        )
        .await
    }
    async fn resolve_retriever(
        &self,
        scope: &KnowledgeRequestScope,
        id: &KnowledgeBackendId,
    ) -> Result<KnowledgeRetrieverLookup> {
        sources(self.store.as_ref(), scope, id).await?;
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
