use time::OffsetDateTime;
use zen_agent_domain::{
    KnowledgeBackendId, KnowledgeBackendLocation, KnowledgeMetadata, KnowledgeRequestOrigin,
    KnowledgeRequestScope, KnowledgeSourceId, SessionId, WorkspaceId,
};
use zen_agent_ports::KnowledgeDescriptorLookup;

use super::{
    qwen_budget_enabled, search_deadline, KnowledgeOperatorSearchRequest, KnowledgeSearchResponse,
    KnowledgeService,
};

impl KnowledgeService {
    /// Recheck the saved citations without searching, fetching, or issuing references.
    pub(crate) async fn authorize_replayed_knowledge(
        &self,
        session: &zen_agent_domain::SessionRecord,
        team: Option<&dyn zen_agent_ports::TeamKnowledgeStorePort>,
        hits: &[zen_agent_domain::KnowledgeHit],
        fetched: Option<&zen_agent_domain::KnowledgeReference>,
    ) -> anyhow::Result<()> {
        use anyhow::ensure;
        const DENIED: &str = "replay.source_denied";
        let runtime = self.deps.runtime.snapshot();
        let scope = self
            .resolve_scope(&session.session_id, KnowledgeRequestOrigin::Prompt)
            .await?;
        ensure!(
            scope.workspace_id().0 == session.workspace_id
                && scope.authorization_root() == session.authorization_root
                && scope.session_id() == Some(&session.session_id)
                && scope
                    .retrieval_owner()
                    .map(|owner| (owner.user_id, owner.project_id))
                    == (session.owner_id != zen_agent_domain::UserId::local_single_user())
                        .then_some((session.owner_id, session.project_id)),
            DENIED
        );
        let mut backends = std::collections::BTreeMap::new();
        for (reference, hit) in hits
            .iter()
            .map(|hit| (&hit.citation.reference, Some(hit)))
            .chain(fetched.map(|reference| (reference, None)))
        {
            let id = &reference.backend_id;
            if !backends.contains_key(id) {
                let descriptor = self.tool_descriptor(&runtime, &scope, id).await?;
                ensure!(
                    descriptor.policy.enabled && tool_backend_supported(&descriptor),
                    DENIED
                );
                if let KnowledgeBackendLocation::FilesystemRoot(path) = &descriptor.location {
                    ensure!(
                        std::fs::canonicalize(path)?
                            .starts_with(std::fs::canonicalize(scope.authorization_root())?),
                        DENIED
                    );
                }
                let sources = match scope.retrieval_owner() {
                    Some(owner) => Some(
                        team.ok_or_else(|| anyhow::anyhow!(DENIED))?
                            .list_project_knowledge_sources(
                                &owner.project_id.ok_or_else(|| anyhow::anyhow!(DENIED))?,
                                &owner.user_id,
                                id,
                            )
                            .await?,
                    ),
                    None => None,
                };
                backends.insert(id, (descriptor, sources));
            }
            let (descriptor, sources) = &backends[id];
            ensure!(
                sources
                    .as_ref()
                    .is_none_or(|allowed| allowed.contains(&reference.source_id)),
                DENIED
            );
            let allowed = match hit {
                Some(hit) => runtime.coordinator.authorizes_tool_hit(descriptor, hit),
                None => runtime
                    .coordinator
                    .authorizes_tool_reference(descriptor, reference),
            };
            ensure!(allowed, DENIED);
        }
        Ok(())
    }

    pub(crate) async fn search_for_tool(
        &self,
        context: &zen_agent_ports::ToolExecutionContext,
        input: crate::retrieval::contract::KnowledgeToolSearchInput,
        deadline: OffsetDateTime,
    ) -> Result<KnowledgeSearchResponse, zen_agent_domain::RetrievalError> {
        input.validate()?;
        let started = OffsetDateTime::now_utc();
        let initial_deadline = deadline.min(started + time::Duration::seconds(5));
        let runtime = self.deps.runtime.snapshot();
        // Scope/selection must finish within the original budget, even with opt-in.
        let (scope, selected, zenkb_only) =
            tokio::time::timeout(tool_remaining(initial_deadline)?, async {
                let scope = self.tool_scope(context).await?;
                let mut selected = Vec::new();
                if input.backend_ids.is_empty() {
                    let descriptors = runtime
                        .registry
                        .list_descriptors(&scope)
                        .await
                        .map_err(|_| tool_error("knowledge.backend_unavailable"))?;
                    for descriptor in descriptors {
                        if scope.allowed_backend_ids().contains(&descriptor.backend_id)
                            && tool_backend_supported(&descriptor)
                        {
                            selected.push(descriptor.backend_id);
                        }
                    }
                    selected.sort();
                    selected.dedup();
                } else {
                    for raw in &input.backend_ids {
                        let id = KnowledgeBackendId::new(raw.clone())
                            .map_err(|_| zen_agent_domain::invalid_argument())?;
                        let descriptor = self.tool_descriptor(&runtime, &scope, &id).await?;
                        if !tool_backend_supported(&descriptor) {
                            return Err(tool_error("knowledge.backend_unsupported"));
                        }
                        selected.push(id);
                    }
                }
                let mut zenkb_only = !selected.is_empty();
                for id in &selected {
                    let descriptor = self.tool_descriptor(&runtime, &scope, id).await?;
                    zenkb_only &= descriptor.adapter_kind.as_str() == "zenkb_http";
                    if descriptor.adapter_kind.as_str() == "zenkb_http"
                        && !context
                            .sandbox_profile
                            .allows(zen_agent_domain::SandboxCapability::Network)
                    {
                        return Err(tool_error("knowledge.scope_denied"));
                    }
                }
                Ok::<_, zen_agent_domain::RetrievalError>((scope, selected, zenkb_only))
            })
            .await
            .map_err(|_| tool_error("knowledge.timeout"))??;
        let deadline = search_deadline(deadline, started, 5000, zenkb_only, qwen_budget_enabled());
        tokio::time::timeout(tool_remaining(deadline)?, async {
            // Empty selection must not let the coordinator reselect unsupported backends.
            let scope = if let Some(owner) = scope.retrieval_owner() {
                KnowledgeRequestScope::from_team_context(
                    owner.clone(),
                    scope.authorization_root().to_path_buf(),
                    selected.clone(),
                )
            } else {
                KnowledgeRequestScope::from_trusted_context(
                    scope.workspace_id().clone(),
                    scope.authorization_root().to_path_buf(),
                    scope.session_id().cloned(),
                    KnowledgeRequestOrigin::Prompt,
                    selected.clone(),
                )
            }
            .map_err(|_| tool_error("knowledge.scope_denied"))?;
            self.search_in_scope(
                scope,
                KnowledgeOperatorSearchRequest {
                    query_text: input.query,
                    backend_ids: selected,
                    source_ids: input
                        .source_ids
                        .into_iter()
                        .map(KnowledgeSourceId::new)
                        .collect::<anyhow::Result<_>>()
                        .map_err(|_| zen_agent_domain::invalid_argument())?,
                    metadata_filter: KnowledgeMetadata::empty(),
                    top_k: input.top_k,
                    token_budget: input.token_budget,
                    deadline,
                },
            )
            .await
            .map_err(|error| {
                let failure = tool_error(crate::retrieval::contract::knowledge_failure_reason(
                    error.reason_code,
                ));
                let backend = error.diagnostics.as_ref().and_then(|d| {
                    d.backend_diagnostics.iter().find(|d| {
                        error
                            .backend_id
                            .as_ref()
                            .is_none_or(|id| id == &d.backend_id)
                    })
                });
                if let Some(backend) = backend {
                    failure.with_knowledge_backend(
                        backend.backend_id.clone(),
                        backend.adapter_kind.clone(),
                        backend.backend_request_id.as_deref(),
                    )
                } else {
                    failure
                }
            })
        })
        .await
        .map_err(|_| tool_error("knowledge.timeout"))?
    }

    pub(crate) async fn fetch_for_tool(
        &self,
        context: &zen_agent_ports::ToolExecutionContext,
        reference: zen_agent_domain::KnowledgeReference,
        deadline: OffsetDateTime,
    ) -> Result<
        (
            zen_agent_domain::KnowledgeDocument,
            zen_agent_domain::KnowledgeAdapterKind,
        ),
        zen_agent_domain::RetrievalError,
    > {
        let runtime = self.deps.runtime.snapshot();
        let deadline = deadline.min(OffsetDateTime::now_utc() + time::Duration::seconds(5));
        tokio::time::timeout(tool_remaining(deadline)?, async {
            let scope = self.tool_scope(context).await?;
            let d = self.tool_descriptor(&runtime, &scope, &reference.backend_id).await?;
            if !tool_backend_supported(&d) {
                return Err(tool_error("knowledge.backend_unsupported"));
            }
            if d.adapter_kind.as_str() == "zenkb_http"
                && !context
                    .sandbox_profile
                    .allows(zen_agent_domain::SandboxCapability::Network)
            {
                return Err(tool_error("knowledge.scope_denied"));
            }
            if !d.policy.enabled
                || !runtime
                    .coordinator
                    .authorizes_tool_reference(&d, &reference)
            {
                return Err(tool_error("knowledge.scope_denied"));
            }
            let retriever = match runtime
                .registry
                .resolve_retriever(&scope, &reference.backend_id)
                .await
                .map_err(|_| tool_error("knowledge.backend_unavailable"))?
            {
                zen_agent_ports::KnowledgeRetrieverLookup::Found(r) => r,
                _ => return Err(tool_error("knowledge.backend_unavailable")),
            };
            let document = retriever
                .fetch_with_request(zen_agent_ports::KnowledgeFetchRequest {
                    scope: None,
                    reference: reference.clone(),
                    deadline,
                })
                .await
                .map_err(|e| {
                    use zen_agent_domain::{
                        KnowledgeBackendFailure, KnowledgeBackendFailureKind as K,
                        KnowledgeFetchError,
                    };
                    let reason = if e.downcast_ref::<KnowledgeFetchError>()
                        == Some(&KnowledgeFetchError::ResourceChanged)
                    {
                        "knowledge.resource_changed"
                    } else if let Some(f) = e.downcast_ref::<KnowledgeBackendFailure>() {
                        match f.kind {
                            K::Timeout => "knowledge.timeout",
                            K::ScopeDenied | K::Authentication | K::CredentialMissing => {
                                "knowledge.scope_denied"
                            }
                            K::BindingUnavailable => "knowledge.reference_unavailable",
                            K::ResponseLimit => "knowledge.backend_response_limit",
                            _ => "knowledge.backend_unavailable",
                        }
                    } else {
                        "knowledge.backend_unavailable"
                    };
                    tool_error(reason).with_knowledge_backend(
                        d.backend_id.clone(),
                        d.adapter_kind.clone(),
                        e.downcast_ref::<KnowledgeBackendFailure>()
                            .and_then(|f| f.request_id.as_deref()),
                    )
                })?
                .ok_or_else(|| tool_error("knowledge.reference_unavailable"))?;
            if document.citation.reference != reference {
                return Err(tool_error("knowledge.resource_changed"));
            }
            crate::retrieval::knowledge_projection::validate_document(&document)?;
            Ok((document, d.adapter_kind))
        })
        .await
        .map_err(|_| tool_error("knowledge.timeout"))?
    }

    pub(crate) async fn tool_scope(
        &self,
        context: &zen_agent_ports::ToolExecutionContext,
    ) -> Result<KnowledgeRequestScope, zen_agent_domain::RetrievalError> {
        let id = SessionId(
            uuid::Uuid::parse_str(&context.session_id)
                .map_err(|_| tool_error("knowledge.scope_denied"))?,
        );
        let scope = self
            .resolve_scope(&id, KnowledgeRequestOrigin::Prompt)
            .await
            .map_err(|_| tool_error("knowledge.scope_denied"))?;
        if scope.workspace_id().0 != context.workspace_id
            || scope.authorization_root() != context.authorization_root
        {
            return Err(tool_error("knowledge.scope_denied"));
        }
        Ok(scope)
    }

    async fn tool_descriptor(
        &self,
        runtime: &crate::RuntimeKnowledgeDeps,
        scope: &KnowledgeRequestScope,
        id: &KnowledgeBackendId,
    ) -> Result<zen_agent_domain::KnowledgeBackendDescriptor, zen_agent_domain::RetrievalError>
    {
        if !scope.allowed_backend_ids().contains(id) {
            return Err(tool_error("knowledge.scope_denied"));
        }
        match runtime
            .registry
            .inspect_descriptor(scope, id)
            .await
            .map_err(|_| tool_error("knowledge.backend_unavailable"))?
        {
            KnowledgeDescriptorLookup::Found(d) if d.backend_id == *id => Ok(d),
            _ => Err(tool_error("knowledge.scope_denied")),
        }
    }

    pub(crate) async fn tool_available(
        &self,
        root: &std::path::Path,
        context: Option<&zen_agent_ports::ToolExecutionContext>,
    ) -> bool {
        let runtime = self.deps.runtime.snapshot();
        let scope = match context {
            Some(c) => self.tool_scope(c).await.ok(),
            None => KnowledgeRequestScope::from_trusted_context(
                WorkspaceId("local".to_owned()),
                root.to_path_buf(),
                None,
                KnowledgeRequestOrigin::Prompt,
                runtime.allowed_backend_ids.iter().cloned(),
            )
            .ok(),
        };
        let Some(scope) = scope else {
            return false;
        };
        let Ok(descriptors) = runtime.registry.list_descriptors(&scope).await else {
            return false;
        };
        for d in descriptors {
            if d.adapter_kind.as_str() == "zenkb_http"
                && context.is_some_and(|c| {
                    !c.sandbox_profile
                        .allows(zen_agent_domain::SandboxCapability::Network)
                })
            {
                continue;
            }
            if d.policy.enabled
                && scope.allowed_backend_ids().contains(&d.backend_id)
                && tool_backend_supported(&d)
                && match &d.location {
                    KnowledgeBackendLocation::FilesystemRoot(path) => std::fs::canonicalize(path)
                        .ok()
                        .zip(std::fs::canonicalize(scope.authorization_root()).ok())
                        .is_some_and(|(path, root)| path.starts_with(root)),
                    KnowledgeBackendLocation::Endpoint(_) => match runtime
                        .registry
                        .resolve_retriever(&scope, &d.backend_id)
                        .await
                    {
                        Ok(zen_agent_ports::KnowledgeRetrieverLookup::Found(r)) => {
                            r.capabilities().await.is_ok()
                        }
                        _ => false,
                    },
                }
                && matches!(
                    runtime
                        .registry
                        .resolve_retriever(&scope, &d.backend_id)
                        .await,
                    Ok(zen_agent_ports::KnowledgeRetrieverLookup::Found(_))
                )
            {
                return true;
            }
        }
        false
    }
}

fn tool_error(reason: &'static str) -> zen_agent_domain::RetrievalError {
    zen_agent_domain::RetrievalError::new(reason)
}

fn tool_remaining(
    deadline: OffsetDateTime,
) -> Result<std::time::Duration, zen_agent_domain::RetrievalError> {
    let left = deadline - OffsetDateTime::now_utc();
    if left <= time::Duration::ZERO {
        return Err(tool_error("knowledge.timeout"));
    }
    left.try_into().map_err(|_| tool_error("knowledge.timeout"))
}

fn tool_backend_supported(d: &zen_agent_domain::KnowledgeBackendDescriptor) -> bool {
    let filesystem = matches!(d.location, KnowledgeBackendLocation::FilesystemRoot(_))
        && d.adapter_kind.as_str() == "filesystem"
        && !d.access_policy.allow_network
        && !d.access_policy.allow_local_process
        && d.credential_refs.is_empty();
    let http = matches!(d.location, KnowledgeBackendLocation::Endpoint(_))
        && d.adapter_kind.as_str() == "zenkb_http"
        && d.access_policy.allow_network
        && !d.access_policy.allow_local_process
        && d.credential_refs.len() == 1
        && d.trust_policy_id.is_some();
    (filesystem || http)
        && d.capabilities.keyword
        && d.capabilities.fetch
        && d.capabilities.citations
}
