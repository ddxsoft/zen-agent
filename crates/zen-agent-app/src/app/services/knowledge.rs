use std::{collections::BTreeSet, fmt, sync::Arc};

use time::OffsetDateTime;
use zen_agent_domain::{
    KnowledgeBackendAccessPolicy, KnowledgeBackendCapabilities, KnowledgeBackendId,
    KnowledgeBackendLocation, KnowledgeBackendPolicy, KnowledgeBackendSourceScope, KnowledgeHit,
    KnowledgeMetadata, KnowledgePromptRetrievalPolicy, KnowledgeQuery, KnowledgeQueryText,
    KnowledgeReasonCode, KnowledgeRequestOrigin, KnowledgeRequestScope,
    KnowledgeRetrievalCompletedPayload, KnowledgeSourceId, KnowledgeStaticValidationError,
    PromptGuardSourceKind, PromptGuardVerdictOutcome, SessionId, WorkspaceId,
};
use zen_agent_ports::{
    KnowledgeBackendRegistryPort, KnowledgeCheckEvidence, KnowledgeDescriptorLookup,
    PromptGuardPort, PromptGuardRequest,
};

use crate::{
    app::contracts::SessionRuntimeReader,
    app::runtime_builder::{KnowledgeOperatorSourceInput, RuntimeKnowledgeOperatorDeps},
    knowledge::{
        project_guarded_knowledge_hits, KnowledgeAggregateDiagnostics, KnowledgeContextProjection,
        KnowledgeCoordinator, KnowledgeCoordinatorErrorKind, KnowledgeCoordinatorRequest,
    },
};

pub(crate) const PROMPT_KNOWLEDGE_TOP_K: usize = 8;
pub(crate) const PROMPT_KNOWLEDGE_TOKEN_BUDGET: usize = 1_024;
pub(crate) const PROMPT_KNOWLEDGE_RENDERED_BYTES: usize = 4_096;
pub(crate) const PROMPT_KNOWLEDGE_TIMEOUT_MILLIS: i64 = 500;

// Explicit personal-profile opt-in; shorter caller deadlines always win.
fn qwen_budget_enabled() -> bool {
    std::env::var("ZENKB_SEARCH_BUDGET_MS").as_deref() == Ok("15000")
}
// Reserve the opted-in search window at the caller; source selection below
// still has 500 ms, and mixed sources keep the default search deadline.
pub(crate) fn prompt_knowledge_timeout_millis() -> i64 {
    if qwen_budget_enabled() {
        15000
    } else {
        PROMPT_KNOWLEDGE_TIMEOUT_MILLIS
    }
}
fn search_deadline(
    upstream: OffsetDateTime,
    started: OffsetDateTime,
    default_ms: i64,
    zenkb_only: bool,
    enabled: bool,
) -> OffsetDateTime {
    upstream.min(
        started
            + time::Duration::milliseconds(if enabled && zenkb_only {
                15000
            } else {
                default_ms
            }),
    )
}
fn prompt_timeout() -> KnowledgeServiceError {
    service_error_with_reason(
        KnowledgeServiceErrorKind::CheckUnavailable,
        None,
        KnowledgeReasonCode::BackendTimeout,
    )
}
fn prompt_active(
    cancellation: &tokio_util::sync::CancellationToken,
    deadline: OffsetDateTime,
) -> Result<(), KnowledgeServiceError> {
    if cancellation.is_cancelled() {
        Err(service_error(KnowledgeServiceErrorKind::Cancelled))
    } else if OffsetDateTime::now_utc() >= deadline {
        Err(prompt_timeout())
    } else {
        Ok(())
    }
}

#[derive(Clone)]
pub(crate) struct KnowledgeServiceDeps {
    pub sessions: Arc<dyn SessionRuntimeReader>,
    pub registry: Arc<dyn KnowledgeBackendRegistryPort>,
    pub coordinator: Arc<KnowledgeCoordinator>,
    pub prompt_guard: Arc<dyn PromptGuardPort>,
    pub allowed_backend_ids: Arc<BTreeSet<KnowledgeBackendId>>,
    pub operator: Option<RuntimeKnowledgeOperatorDeps>,
}

#[derive(Clone)]
pub(crate) struct KnowledgeService {
    deps: KnowledgeServiceDeps,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnowledgeServiceErrorKind {
    InvalidArgument,
    NotFound,
    SessionNotFound,
    RegistryUnavailable,
    RequiredBackendUnavailable,
    CheckUnavailable,
    PersistenceUnavailable,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeServiceError {
    pub diagnostics: Option<KnowledgeAggregateDiagnostics>,
    pub kind: KnowledgeServiceErrorKind,
    pub backend_id: Option<KnowledgeBackendId>,
    pub reason_code: KnowledgeReasonCode,
}

impl fmt::Display for KnowledgeServiceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "knowledge service {:?} backend={} reason={}",
            self.kind,
            self.backend_id
                .as_ref()
                .map_or("-", KnowledgeBackendId::as_str),
            self.reason_code.as_str()
        )
    }
}

impl std::error::Error for KnowledgeServiceError {}

pub(crate) struct KnowledgeSearchRequest {
    pub session_id: SessionId,
    pub query_text: String,
    pub backend_ids: Vec<KnowledgeBackendId>,
    pub source_ids: Vec<KnowledgeSourceId>,
    pub metadata_filter: KnowledgeMetadata,
    pub top_k: usize,
    pub token_budget: usize,
    pub deadline: OffsetDateTime,
    pub origin: KnowledgeRequestOrigin,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeSearchResponse {
    pub hits: Vec<KnowledgeHit>,
    pub diagnostics: KnowledgeAggregateDiagnostics,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeOperatorSearchRequest {
    pub query_text: String,
    pub backend_ids: Vec<KnowledgeBackendId>,
    pub source_ids: Vec<KnowledgeSourceId>,
    pub metadata_filter: KnowledgeMetadata,
    pub top_k: usize,
    pub token_budget: usize,
    pub deadline: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeBackendDescriptorSnapshot {
    pub backend_id: KnowledgeBackendId,
    pub display_name: String,
    pub adapter_kind: String,
    pub policy: KnowledgeBackendPolicy,
    pub source_scope: KnowledgeBackendSourceScope,
    pub location_label: String,
    pub access_policy: KnowledgeBackendAccessPolicy,
    pub capabilities: KnowledgeBackendCapabilities,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeBackendOperatorSnapshot {
    pub backend_id: KnowledgeBackendId,
    pub descriptor: KnowledgeBackendDescriptorSnapshot,
    pub source: Option<KnowledgeOperatorSourceInput>,
    pub latest_check: Option<KnowledgeCheckEvidence>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KnowledgeListSnapshot {
    pub backends: Vec<KnowledgeBackendOperatorSnapshot>,
    pub sources: Vec<KnowledgeOperatorSourceInput>,
    pub invalid_sources: Vec<KnowledgeOperatorSourceInput>,
    pub validation_errors: Vec<KnowledgeStaticValidationError>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeCheckSnapshot {
    pub backend_id: KnowledgeBackendId,
    pub evidence: KnowledgeCheckEvidence,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeReadinessSnapshot {
    pub configured_count: u32,
    pub enabled_count: u32,
    pub required_count: u32,
    pub invalid_count: u32,
    pub automatic_count: u32,
    pub ready_check_count: u32,
    pub warning_count: u32,
    pub blocker_count: u32,
    pub state: String,
    pub reason_code: String,
    pub backends: Vec<KnowledgeBackendOperatorSnapshot>,
    pub side_effects: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KnowledgeRequiredBlocker {
    pub backend_id: Option<KnowledgeBackendId>,
    pub reason_code: KnowledgeReasonCode,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct KnowledgePromptOutcome {
    pub attempted: bool,
    pub selected_backend_ids: Vec<KnowledgeBackendId>,
    pub projection: KnowledgeContextProjection,
    pub diagnostics: Option<KnowledgeAggregateDiagnostics>,
    pub required_blocker: Option<KnowledgeRequiredBlocker>,
    pub failure_reason_code: Option<KnowledgeReasonCode>,
}

impl KnowledgePromptOutcome {
    pub(crate) fn to_runtime_payload(&self) -> Option<KnowledgeRetrievalCompletedPayload> {
        if !self.attempted {
            return None;
        }
        let aggregate = self.diagnostics.as_ref();
        let mut selected_backend_ids = self
            .selected_backend_ids
            .iter()
            .map(|id| id.as_str().to_owned())
            .collect::<Vec<_>>();
        selected_backend_ids.sort();
        selected_backend_ids.dedup();
        let mut reason_codes = aggregate
            .into_iter()
            .flat_map(|diagnostics| {
                std::iter::once(diagnostics.reason_code).chain(
                    diagnostics
                        .backend_diagnostics
                        .iter()
                        .map(|item| item.reason_code),
                )
            })
            .map(|reason| reason.as_str().to_owned())
            .collect::<Vec<_>>();
        if let Some(blocker) = &self.required_blocker {
            reason_codes.push(blocker.reason_code.as_str().to_owned());
        }
        if let Some(reason) = self.failure_reason_code {
            reason_codes.push(reason.as_str().to_owned());
        }
        reason_codes.sort();
        reason_codes.dedup();
        Some(KnowledgeRetrievalCompletedPayload {
            backend_diagnostics: aggregate
                .into_iter()
                .flat_map(|d| d.backend_diagnostics.iter())
                .map(|d| zen_agent_domain::KnowledgeRetrievalBackendEvidence {
                    backend_id: d.backend_id.clone(),
                    adapter_kind: d.adapter_kind.clone(),
                    backend_request_id: d.backend_request_id.clone(),
                    state: d.state,
                    reason_code: d.reason_code,
                    latency_bucket: latency_bucket_name(d.latency_bucket).to_owned(),
                })
                .collect(),
            rendered_bytes: bounded_u32(self.projection.rendered_bytes),
            selected_backend_ids,
            state: if self.required_blocker.is_some() || self.failure_reason_code.is_some() {
                "degraded".to_owned()
            } else {
                aggregate
                    .map(|item| search_state_name(item.state).to_owned())
                    .unwrap_or_else(|| "degraded".to_owned())
            },
            reason_codes,
            ready_backend_count: bounded_u32(aggregate.map_or(0, |item| item.ready_backend_count)),
            zero_match_backend_count: bounded_u32(
                aggregate.map_or(0, |item| item.zero_match_backend_count),
            ),
            degraded_backend_count: bounded_u32(
                aggregate.map_or(1, |item| item.degraded_backend_count),
            ),
            blocked_backend_count: bounded_u32(self.projection.guard_blocked_count),
            timeout_backend_count: bounded_u32(
                aggregate.map_or(0, |item| item.timeout_backend_count),
            ),
            candidate_count: bounded_u32(aggregate.map_or(0, |item| item.candidate_count)),
            selected_hit_count: bounded_u32(self.projection.selected_hit_count),
            citation_count: bounded_u32(self.projection.citation_count),
            latency_bucket: aggregate
                .map(|item| latency_bucket_name(item.latency_bucket).to_owned())
                .unwrap_or_else(|| "under_one_second".to_owned()),
            token_budget: PROMPT_KNOWLEDGE_TOKEN_BUDGET as u32,
            truncated: self.projection.truncated || aggregate.is_some_and(|item| item.truncated),
        })
    }
}

impl KnowledgeService {
    pub(crate) async fn search_for_tool(
        &self,
        context: &zen_agent_ports::ToolExecutionContext,
        input: crate::retrieval::contract::KnowledgeToolSearchInput,
        deadline: OffsetDateTime,
    ) -> Result<KnowledgeSearchResponse, zen_agent_domain::RetrievalError> {
        input.validate()?;
        let started = OffsetDateTime::now_utc();
        let initial_deadline = deadline.min(started + time::Duration::seconds(5));
        // Scope/selection must finish within the original budget, even with opt-in.
        let (scope, selected, zenkb_only) =
            tokio::time::timeout(tool_remaining(initial_deadline)?, async {
                let scope = self.tool_scope(context).await?;
                let mut selected = Vec::new();
                if input.backend_ids.is_empty() {
                    let descriptors = self
                        .deps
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
                        let descriptor = self.tool_descriptor(&scope, &id).await?;
                        if !tool_backend_supported(&descriptor) {
                            return Err(tool_error("knowledge.backend_unsupported"));
                        }
                        selected.push(id);
                    }
                }
                let mut zenkb_only = !selected.is_empty();
                for id in &selected {
                    let descriptor = self.tool_descriptor(&scope, id).await?;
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
        let deadline = deadline.min(OffsetDateTime::now_utc() + time::Duration::seconds(5));
        tokio::time::timeout(tool_remaining(deadline)?, async {
            let scope = self.tool_scope(context).await?;
            let d = self.tool_descriptor(&scope, &reference.backend_id).await?;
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
                || !self
                    .deps
                    .coordinator
                    .authorizes_tool_reference(&d, &reference)
            {
                return Err(tool_error("knowledge.scope_denied"));
            }
            let retriever = match self
                .deps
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
        scope: &KnowledgeRequestScope,
        id: &KnowledgeBackendId,
    ) -> Result<zen_agent_domain::KnowledgeBackendDescriptor, zen_agent_domain::RetrievalError>
    {
        if !scope.allowed_backend_ids().contains(id) {
            return Err(tool_error("knowledge.scope_denied"));
        }
        match self
            .deps
            .registry
            .inspect_descriptor(scope, id)
            .await
            .map_err(|_| tool_error("knowledge.backend_unavailable"))?
        {
            KnowledgeDescriptorLookup::Found(d) if d.backend_id == *id => Ok(d),
            _ => Err(tool_error("knowledge.scope_denied")),
        }
    }

    pub(crate) fn new(deps: KnowledgeServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) async fn tool_available(
        &self,
        root: &std::path::Path,
        context: Option<&zen_agent_ports::ToolExecutionContext>,
    ) -> bool {
        let scope = match context {
            Some(c) => self.tool_scope(c).await.ok(),
            None => KnowledgeRequestScope::from_trusted_context(
                WorkspaceId("local".to_owned()),
                root.to_path_buf(),
                None,
                KnowledgeRequestOrigin::Prompt,
                self.deps.allowed_backend_ids.iter().cloned(),
            )
            .ok(),
        };
        let Some(scope) = scope else {
            return false;
        };
        let Ok(descriptors) = self.deps.registry.list_descriptors(&scope).await else {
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
                    KnowledgeBackendLocation::Endpoint(_) => match self
                        .deps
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
                    self.deps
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

    pub(crate) fn service_name(&self) -> &'static str {
        "knowledge"
    }

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (
            &self.deps.sessions,
            &self.deps.registry,
            &self.deps.coordinator,
            &self.deps.prompt_guard,
            &self.deps.allowed_backend_ids,
            &self.deps.operator,
        );
        6
    }

    pub(crate) async fn search(
        &self,
        request: KnowledgeSearchRequest,
    ) -> Result<KnowledgeSearchResponse, KnowledgeServiceError> {
        let scope = self
            .resolve_scope(&request.session_id, request.origin)
            .await?;
        self.search_in_scope(
            scope,
            KnowledgeOperatorSearchRequest {
                query_text: request.query_text,
                backend_ids: request.backend_ids,
                source_ids: request.source_ids,
                metadata_filter: request.metadata_filter,
                top_k: request.top_k,
                token_budget: request.token_budget,
                deadline: request.deadline,
            },
        )
        .await
    }

    pub(crate) async fn list_for_operator(
        &self,
    ) -> Result<KnowledgeListSnapshot, KnowledgeServiceError> {
        let Some(operator) = &self.deps.operator else {
            return Ok(KnowledgeListSnapshot::default());
        };
        let scope = self.operator_scope(operator)?;
        let mut descriptors = self
            .deps
            .registry
            .list_descriptors(&scope)
            .await
            .map_err(|_| service_error(KnowledgeServiceErrorKind::RegistryUnavailable))?;
        descriptors.sort_by(|left, right| left.backend_id.cmp(&right.backend_id));
        let checks = operator
            .check_store
            .list_latest()
            .await
            .map_err(|_| service_error(KnowledgeServiceErrorKind::PersistenceUnavailable))?
            .into_iter()
            .map(|evidence| (evidence.backend_id.clone(), evidence))
            .collect::<std::collections::BTreeMap<_, _>>();
        let backends = descriptors
            .into_iter()
            .map(|descriptor| {
                let backend_id = descriptor.backend_id.clone();
                KnowledgeBackendOperatorSnapshot {
                    descriptor: descriptor_snapshot(descriptor),
                    source: final_source_for(&operator.catalog.sources, &backend_id),
                    latest_check: checks.get(&backend_id).cloned(),
                    backend_id,
                }
            })
            .collect();
        let mut sources = operator.catalog.sources.clone();
        sources.sort_by(|left, right| left.source_label.cmp(&right.source_label));
        let invalid_sources = sources
            .iter()
            .filter(|source| source.state == "invalid")
            .cloned()
            .collect::<Vec<_>>();
        Ok(KnowledgeListSnapshot {
            backends,
            sources,
            invalid_sources,
            validation_errors: operator.catalog.validation_errors.clone(),
        })
    }

    pub(crate) async fn inspect_for_operator(
        &self,
        raw_backend_id: String,
    ) -> Result<KnowledgeBackendOperatorSnapshot, KnowledgeServiceError> {
        let backend_id = parse_backend_id(raw_backend_id)?;
        let operator = self.operator_or_not_found(Some(backend_id.clone()))?;
        let scope = self.operator_scope(operator)?;
        let descriptor = self.visible_descriptor(&scope, &backend_id).await?;
        let latest_check = operator
            .check_store
            .latest(&backend_id)
            .await
            .map_err(|_| service_error(KnowledgeServiceErrorKind::PersistenceUnavailable))?;
        Ok(KnowledgeBackendOperatorSnapshot {
            backend_id: backend_id.clone(),
            descriptor: descriptor_snapshot(descriptor),
            source: final_source_for(&operator.catalog.sources, &backend_id),
            latest_check,
        })
    }

    pub(crate) async fn check_for_operator(
        &self,
        raw_backend_id: String,
    ) -> Result<KnowledgeCheckSnapshot, KnowledgeServiceError> {
        let backend_id = parse_backend_id(raw_backend_id)?;
        let operator = self.operator_or_not_found(Some(backend_id.clone()))?;
        let scope = self.operator_scope(operator)?;
        self.visible_descriptor(&scope, &backend_id).await?;
        let probe = operator
            .checker
            .check_backend(&scope, &backend_id)
            .await
            .map_err(|_| {
                service_error_with_reason(
                    KnowledgeServiceErrorKind::CheckUnavailable,
                    Some(backend_id.clone()),
                    KnowledgeReasonCode::BackendFailed,
                )
            })?;
        let evidence = operator
            .check_store
            .upsert_latest(KnowledgeCheckEvidence {
                backend_id: backend_id.clone(),
                state: probe.state,
                reason_code: probe.reason_code,
                inspected_count: probe.inspected_count,
                readable_count: probe.readable_count,
                failure_count: probe.failure_count,
                latency_bucket: probe.latency_bucket,
                checked_at: OffsetDateTime::now_utc(),
            })
            .await
            .map_err(|_| service_error(KnowledgeServiceErrorKind::PersistenceUnavailable))?;
        Ok(KnowledgeCheckSnapshot {
            backend_id,
            evidence,
        })
    }

    pub(crate) async fn search_for_operator(
        &self,
        mut request: KnowledgeOperatorSearchRequest,
    ) -> Result<KnowledgeSearchResponse, KnowledgeServiceError> {
        let operator = self.deps.operator.as_ref().ok_or_else(|| {
            service_error_with_reason(
                KnowledgeServiceErrorKind::RegistryUnavailable,
                None,
                KnowledgeReasonCode::BackendNoneConfigured,
            )
        })?;
        let scope = self.operator_scope(operator)?;
        let explicitly_filtered = !request.backend_ids.is_empty();
        request
            .backend_ids
            .retain(|backend_id| scope.allowed_backend_ids().contains(backend_id));
        request.backend_ids.sort();
        request.backend_ids.dedup();
        if explicitly_filtered && request.backend_ids.is_empty() {
            return Err(service_error_with_reason(
                KnowledgeServiceErrorKind::NotFound,
                None,
                KnowledgeReasonCode::BackendNotFound,
            ));
        }
        self.search_in_scope(scope, request).await
    }

    pub(crate) async fn readiness_for_operator(
        &self,
        now: OffsetDateTime,
    ) -> Result<KnowledgeReadinessSnapshot, KnowledgeServiceError> {
        let list = self.list_for_operator().await?;
        let configured_sources = list
            .sources
            .iter()
            .filter(|source| source.final_source || source.state == "invalid")
            .collect::<Vec<_>>();
        let configured_count = if configured_sources.is_empty() {
            bounded_u32(list.backends.len())
        } else {
            bounded_u32(configured_sources.len())
        };
        let enabled_count = bounded_u32(
            list.backends
                .iter()
                .filter(|backend| backend.descriptor.policy.enabled)
                .count()
                + configured_sources
                    .iter()
                    .filter(|source| source.state == "invalid" && source.enabled == Some(true))
                    .count(),
        );
        let required_count = bounded_u32(
            list.backends
                .iter()
                .filter(|backend| backend.descriptor.policy.required)
                .count()
                + configured_sources
                    .iter()
                    .filter(|source| source.state == "invalid" && source.required == Some(true))
                    .count(),
        );
        let automatic_count = bounded_u32(
            list.backends
                .iter()
                .filter(|backend| {
                    backend.descriptor.policy.prompt_retrieval
                        == KnowledgePromptRetrievalPolicy::Automatic
                })
                .count()
                + configured_sources
                    .iter()
                    .filter(|source| {
                        source.state == "invalid"
                            && source.prompt_retrieval
                                == Some(KnowledgePromptRetrievalPolicy::Automatic)
                    })
                    .count(),
        );
        let invalid_sources = configured_sources
            .iter()
            .filter(|source| source.state == "invalid")
            .collect::<Vec<_>>();
        let invalid_count = bounded_u32(invalid_sources.len());
        let invalid_blockers = invalid_sources
            .iter()
            .filter(|source| {
                source.enabled == Some(true)
                    && source.required == Some(true)
                    && source.prompt_retrieval == Some(KnowledgePromptRetrievalPolicy::Automatic)
            })
            .count();
        let mut blocker_count = invalid_blockers;
        let mut warning_count = invalid_sources.len().saturating_sub(invalid_blockers);
        let mut ready_check_count = 0usize;
        let mut stale = false;
        let mut blocked_if_selected = invalid_sources.iter().any(|source| {
            source.required == Some(true)
                && (source.enabled != Some(true)
                    || source.prompt_retrieval != Some(KnowledgePromptRetrievalPolicy::Automatic))
        });
        for backend in &list.backends {
            let required_automatic = backend.descriptor.policy.enabled
                && backend.descriptor.policy.required
                && backend.descriptor.policy.prompt_retrieval
                    == KnowledgePromptRetrievalPolicy::Automatic;
            if !backend.descriptor.policy.enabled && backend.descriptor.policy.required {
                warning_count = warning_count.saturating_add(1);
                blocked_if_selected = true;
            }
            let Some(check) = &backend.latest_check else {
                continue;
            };
            if now - check.checked_at > time::Duration::hours(24) {
                warning_count = warning_count.saturating_add(1);
                stale = true;
                continue;
            }
            match check.state {
                zen_agent_ports::KnowledgeCheckState::Ready => {
                    ready_check_count = ready_check_count.saturating_add(1);
                }
                zen_agent_ports::KnowledgeCheckState::Degraded
                | zen_agent_ports::KnowledgeCheckState::Blocked
                    if required_automatic =>
                {
                    blocker_count = blocker_count.saturating_add(1);
                }
                zen_agent_ports::KnowledgeCheckState::Degraded
                | zen_agent_ports::KnowledgeCheckState::Blocked => {
                    warning_count = warning_count.saturating_add(1);
                }
            }
        }
        let (state, reason_code) = if configured_count == 0 {
            (
                "ready",
                KnowledgeReasonCode::BackendNoneConfigured
                    .as_str()
                    .to_owned(),
            )
        } else if blocker_count > 0 {
            (
                "blocked",
                if invalid_blockers > 0 {
                    KnowledgeReasonCode::BackendInvalidConfig.as_str()
                } else {
                    KnowledgeReasonCode::BackendFailed.as_str()
                }
                .to_owned(),
            )
        } else if warning_count > 0 {
            (
                "warning",
                if stale {
                    "knowledge.backend.check_stale"
                } else if blocked_if_selected {
                    "knowledge.backend.blocked_if_selected"
                } else if invalid_count > 0 {
                    KnowledgeReasonCode::BackendInvalidConfig.as_str()
                } else {
                    KnowledgeReasonCode::SearchDegraded.as_str()
                }
                .to_owned(),
            )
        } else {
            (
                "ready",
                KnowledgeReasonCode::BackendCheckReady.as_str().to_owned(),
            )
        };
        Ok(KnowledgeReadinessSnapshot {
            configured_count,
            enabled_count,
            required_count,
            invalid_count,
            automatic_count,
            ready_check_count: bounded_u32(ready_check_count),
            warning_count: bounded_u32(warning_count),
            blocker_count: bounded_u32(blocker_count),
            state: state.to_owned(),
            reason_code,
            backends: list.backends,
            side_effects: "none".to_owned(),
        })
    }

    async fn search_in_scope(
        &self,
        scope: KnowledgeRequestScope,
        request: KnowledgeOperatorSearchRequest,
    ) -> Result<KnowledgeSearchResponse, KnowledgeServiceError> {
        let text = KnowledgeQueryText::new(request.query_text)
            .map_err(|_| service_error(KnowledgeServiceErrorKind::InvalidArgument))?;
        let query = KnowledgeQuery::new(
            scope,
            text,
            request.backend_ids,
            request.source_ids,
            request.metadata_filter,
            request.top_k,
            request.token_budget,
            request.deadline,
        )
        .map_err(|_| service_error(KnowledgeServiceErrorKind::InvalidArgument))?;
        self.deps
            .coordinator
            .search(KnowledgeCoordinatorRequest { query })
            .await
            .map(|result| KnowledgeSearchResponse {
                hits: result.hits,
                diagnostics: result.diagnostics,
            })
            .map_err(|error| {
                let kind = match error.kind {
                    KnowledgeCoordinatorErrorKind::SelectionRejected => {
                        KnowledgeServiceErrorKind::InvalidArgument
                    }
                    KnowledgeCoordinatorErrorKind::RegistryUnavailable => {
                        KnowledgeServiceErrorKind::RegistryUnavailable
                    }
                    KnowledgeCoordinatorErrorKind::RequiredBackendFailed => {
                        KnowledgeServiceErrorKind::RequiredBackendUnavailable
                    }
                };
                let mut failure =
                    service_error_with_reason(kind, error.backend_id, error.reason_code);
                failure.diagnostics = error.diagnostics;
                failure
            })
    }

    fn operator_scope(
        &self,
        operator: &RuntimeKnowledgeOperatorDeps,
    ) -> Result<KnowledgeRequestScope, KnowledgeServiceError> {
        KnowledgeRequestScope::from_trusted_context(
            operator.workspace_id.clone(),
            operator.authorization_root.clone(),
            None,
            KnowledgeRequestOrigin::Operator,
            self.deps.allowed_backend_ids.iter().cloned(),
        )
        .map_err(|_| service_error(KnowledgeServiceErrorKind::InvalidArgument))
    }

    fn operator_or_not_found(
        &self,
        backend_id: Option<KnowledgeBackendId>,
    ) -> Result<&RuntimeKnowledgeOperatorDeps, KnowledgeServiceError> {
        self.deps.operator.as_ref().ok_or_else(|| {
            service_error_with_reason(
                KnowledgeServiceErrorKind::NotFound,
                backend_id,
                KnowledgeReasonCode::BackendNotFound,
            )
        })
    }

    async fn visible_descriptor(
        &self,
        scope: &KnowledgeRequestScope,
        backend_id: &KnowledgeBackendId,
    ) -> Result<zen_agent_domain::KnowledgeBackendDescriptor, KnowledgeServiceError> {
        match self
            .deps
            .registry
            .inspect_descriptor(scope, backend_id)
            .await
            .map_err(|_| service_error(KnowledgeServiceErrorKind::RegistryUnavailable))?
        {
            KnowledgeDescriptorLookup::Found(descriptor) => Ok(descriptor),
            KnowledgeDescriptorLookup::NotFound { .. } => Err(service_error_with_reason(
                KnowledgeServiceErrorKind::NotFound,
                Some(backend_id.clone()),
                KnowledgeReasonCode::BackendNotFound,
            )),
        }
    }

    pub(crate) async fn search_prompt_automatic(
        &self,
        session_id: SessionId,
        prompt_text: String,
        deadline: OffsetDateTime,
        cancellation: tokio_util::sync::CancellationToken,
    ) -> Result<KnowledgePromptOutcome, KnowledgeServiceError> {
        let started = OffsetDateTime::now_utc();
        let upstream_deadline = deadline;
        let enabled = qwen_budget_enabled();
        let initial_deadline = search_deadline(
            deadline,
            started,
            PROMPT_KNOWLEDGE_TIMEOUT_MILLIS,
            false,
            enabled,
        );
        let deadline = search_deadline(
            deadline,
            started,
            PROMPT_KNOWLEDGE_TIMEOUT_MILLIS,
            true,
            enabled,
        );
        let remaining: std::time::Duration = (deadline - OffsetDateTime::now_utc())
            .try_into()
            .unwrap_or_default();
        let mut audit_selected = Vec::new();
        let mut required_id = None;
        let mut last_diagnostics = None;
        let ensure_active = || prompt_active(&cancellation, initial_deadline);
        let outcome = {
            let work = async {
                ensure_active()?;
                if prompt_text.trim().is_empty() {
                    return Ok(KnowledgePromptOutcome::default());
                }
                let (scope, descriptors) = tokio::time::timeout(
                    (initial_deadline - OffsetDateTime::now_utc())
                        .try_into()
                        .unwrap_or_default(),
                    async {
                        let scope = self
                            .resolve_scope(&session_id, KnowledgeRequestOrigin::Prompt)
                            .await?;
                        let descriptors = self
                            .deps
                            .registry
                            .list_descriptors(&scope)
                            .await
                            .map_err(|_| {
                                service_error(KnowledgeServiceErrorKind::RegistryUnavailable)
                            })?;
                        Ok::<_, KnowledgeServiceError>((scope, descriptors))
                    },
                )
                .await
                .map_err(|_| prompt_timeout())??;
                let mut selected = descriptors
                    .into_iter()
                    .filter(|descriptor| {
                        descriptor.policy.enabled
                            && descriptor.policy.prompt_retrieval
                                == KnowledgePromptRetrievalPolicy::Automatic
                    })
                    .collect::<Vec<_>>();
                selected.sort_by(|left, right| left.backend_id.cmp(&right.backend_id));
                if selected.is_empty() {
                    return Ok(KnowledgePromptOutcome::default());
                }
                let deadline = search_deadline(
                    upstream_deadline,
                    started,
                    PROMPT_KNOWLEDGE_TIMEOUT_MILLIS,
                    selected
                        .iter()
                        .all(|d| d.adapter_kind.as_str() == "zenkb_http"),
                    enabled,
                );
                // Keep the original whole-request limit for non-ZenKB/mixed selections.
                let bounded_work = async {
                    let ensure_active = || prompt_active(&cancellation, deadline);
                    let selected_ids = selected
                        .iter()
                        .map(|descriptor| descriptor.backend_id.clone())
                        .collect::<Vec<_>>();
                    audit_selected = selected_ids.clone();
                    required_id = selected
                        .iter()
                        .find(|d| d.policy.required)
                        .map(|d| d.backend_id.clone());
                    ensure_active()?;
                    let response = match self
                        .search(KnowledgeSearchRequest {
                            session_id: session_id.clone(),
                            query_text: prompt_text,
                            backend_ids: selected_ids.clone(),
                            source_ids: Vec::new(),
                            metadata_filter: KnowledgeMetadata::empty(),
                            top_k: PROMPT_KNOWLEDGE_TOP_K,
                            token_budget: PROMPT_KNOWLEDGE_TOKEN_BUDGET,
                            deadline,
                            origin: KnowledgeRequestOrigin::Prompt,
                        })
                        .await
                    {
                        Ok(response) => response,
                        Err(error)
                            if error.kind
                                == KnowledgeServiceErrorKind::RequiredBackendUnavailable =>
                        {
                            return Ok(KnowledgePromptOutcome {
                                attempted: true,
                                selected_backend_ids: selected_ids,
                                diagnostics: error.diagnostics,
                                required_blocker: Some(KnowledgeRequiredBlocker {
                                    backend_id: error.backend_id,
                                    reason_code: error.reason_code,
                                }),
                                ..KnowledgePromptOutcome::default()
                            });
                        }
                        Err(error) => {
                            return Ok(KnowledgePromptOutcome {
                                attempted: true,
                                selected_backend_ids: selected_ids,
                                diagnostics: error.diagnostics,
                                failure_reason_code: Some(error.reason_code),
                                ..KnowledgePromptOutcome::default()
                            });
                        }
                    };

                    last_diagnostics = Some(response.diagnostics.clone());
                    ensure_active()?;
                    let mut guarded_hits = Vec::new();
                    let mut blocked_backend_ids = BTreeSet::new();
                    for hit in response.hits {
                        let source_text =
                            format!("{}\n{}", hit.citation.title.as_str(), hit.excerpt.as_str());
                        let verdict = self
                            .deps
                            .prompt_guard
                            .evaluate_prompt(PromptGuardRequest {
                                workspace_id: scope.workspace_id().0.clone(),
                                session_id: Some(session_id.0.to_string()),
                                task_id: None,
                                source_kind: PromptGuardSourceKind::ToolResultReentry,
                                source_text,
                            })
                            .await;
                        ensure_active()?;
                        if verdict.as_ref().is_ok_and(|verdict| {
                            verdict.outcome == PromptGuardVerdictOutcome::Allow
                        }) {
                            guarded_hits.push(hit);
                        } else {
                            blocked_backend_ids.insert(hit.citation.reference.backend_id);
                        }
                    }
                    for descriptor in &selected {
                        if descriptor.policy.required
                            && blocked_backend_ids.contains(&descriptor.backend_id)
                            && !guarded_hits.iter().any(|hit| {
                                hit.citation.reference.backend_id == descriptor.backend_id
                            })
                        {
                            return Ok(KnowledgePromptOutcome {
                                attempted: true,
                                selected_backend_ids: selected_ids,
                                diagnostics: Some(response.diagnostics),
                                projection: KnowledgeContextProjection {
                                    guard_blocked_count: blocked_backend_ids.len(),
                                    ..KnowledgeContextProjection::default()
                                },
                                required_blocker: Some(KnowledgeRequiredBlocker {
                                    backend_id: Some(descriptor.backend_id.clone()),
                                    reason_code: KnowledgeReasonCode::BackendTrustBlocked,
                                }),
                                ..KnowledgePromptOutcome::default()
                            });
                        }
                    }
                    let mut projection = project_guarded_knowledge_hits(
                        &guarded_hits,
                        PROMPT_KNOWLEDGE_RENDERED_BYTES,
                    );
                    projection.guard_blocked_count = blocked_backend_ids.len();
                    ensure_active()?;
                    Ok(KnowledgePromptOutcome {
                        attempted: true,
                        selected_backend_ids: selected_ids,
                        projection,
                        diagnostics: Some(response.diagnostics),
                        required_blocker: None,
                        failure_reason_code: (!blocked_backend_ids.is_empty())
                            .then_some(KnowledgeReasonCode::BackendTrustBlocked),
                    })
                };
                tokio::time::timeout(
                    (deadline - OffsetDateTime::now_utc())
                        .try_into()
                        .unwrap_or_default(),
                    bounded_work,
                )
                .await
                .unwrap_or_else(|_| Err(prompt_timeout()))
            };
            tokio::select! {biased;
                _=cancellation.cancelled()=>Err(service_error(KnowledgeServiceErrorKind::Cancelled)),
                result=tokio::time::timeout(remaining, work)=>result.unwrap_or_else(|_|Err(service_error_with_reason(KnowledgeServiceErrorKind::CheckUnavailable,None,KnowledgeReasonCode::BackendTimeout))),
            }
        };
        match outcome {
            Ok(outcome) => Ok(outcome),
            Err(error) if error.kind == KnowledgeServiceErrorKind::Cancelled => Err(error),
            Err(error) => Ok(KnowledgePromptOutcome {
                attempted: true,
                selected_backend_ids: audit_selected,
                diagnostics: last_diagnostics.or(error.diagnostics),
                required_blocker: required_id.map(|id| KnowledgeRequiredBlocker {
                    backend_id: Some(id),
                    reason_code: error.reason_code,
                }),
                failure_reason_code: Some(error.reason_code),
                ..KnowledgePromptOutcome::default()
            }),
        }
    }

    async fn resolve_scope(
        &self,
        session_id: &SessionId,
        origin: KnowledgeRequestOrigin,
    ) -> Result<KnowledgeRequestScope, KnowledgeServiceError> {
        let session = self
            .deps
            .sessions
            .get_session(session_id)
            .await
            .map_err(|_| service_error(KnowledgeServiceErrorKind::RegistryUnavailable))?
            .ok_or_else(|| {
                service_error_with_reason(
                    KnowledgeServiceErrorKind::SessionNotFound,
                    None,
                    KnowledgeReasonCode::BackendNotFound,
                )
            })?;
        if session.owner_id != zen_agent_domain::UserId::local_single_user() {
            let owner = crate::knowledge::tracking::owner_from_parts(
                session.owner_id,
                session.project_id,
                &session.workspace_id,
                &session.session_id.0.to_string(),
                "knowledge",
                "knowledge",
                &session.authorization_root,
            )
            .map_err(|_| service_error(KnowledgeServiceErrorKind::InvalidArgument))?;
            return KnowledgeRequestScope::from_team_context(
                owner,
                session.authorization_root,
                self.deps.allowed_backend_ids.iter().cloned(),
            )
            .map_err(|_| service_error(KnowledgeServiceErrorKind::InvalidArgument));
        }
        KnowledgeRequestScope::from_trusted_context(
            WorkspaceId(session.workspace_id),
            session.authorization_root,
            Some(session.session_id),
            origin,
            self.deps.allowed_backend_ids.iter().cloned(),
        )
        .map_err(|_| service_error(KnowledgeServiceErrorKind::InvalidArgument))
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

fn parse_backend_id(raw: String) -> Result<KnowledgeBackendId, KnowledgeServiceError> {
    KnowledgeBackendId::new(raw)
        .map_err(|_| service_error(KnowledgeServiceErrorKind::InvalidArgument))
}

fn final_source_for(
    sources: &[KnowledgeOperatorSourceInput],
    backend_id: &KnowledgeBackendId,
) -> Option<KnowledgeOperatorSourceInput> {
    sources
        .iter()
        .find(|source| source.final_source && source.backend_id.as_ref() == Some(backend_id))
        .cloned()
}

fn descriptor_snapshot(
    descriptor: zen_agent_domain::KnowledgeBackendDescriptor,
) -> KnowledgeBackendDescriptorSnapshot {
    let location_label = match descriptor.location {
        KnowledgeBackendLocation::FilesystemRoot(_) => "filesystem:authorized-root".to_owned(),
        KnowledgeBackendLocation::Endpoint(_) => "endpoint:redacted".to_owned(),
    };
    KnowledgeBackendDescriptorSnapshot {
        backend_id: descriptor.backend_id,
        display_name: descriptor.display_name.as_str().to_owned(),
        adapter_kind: descriptor.adapter_kind.as_str().to_owned(),
        policy: descriptor.policy,
        source_scope: descriptor.source_scope,
        location_label,
        access_policy: descriptor.access_policy,
        capabilities: descriptor.capabilities,
    }
}

fn bounded_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn latency_bucket_name(bucket: crate::knowledge::KnowledgeLatencyBucket) -> &'static str {
    match bucket {
        crate::knowledge::KnowledgeLatencyBucket::Under10Ms => "under_10_ms",
        crate::knowledge::KnowledgeLatencyBucket::Under50Ms => "under_50_ms",
        crate::knowledge::KnowledgeLatencyBucket::Under200Ms => "under_200_ms",
        crate::knowledge::KnowledgeLatencyBucket::UnderOneSecond => "under_one_second",
        crate::knowledge::KnowledgeLatencyBucket::AtLeastOneSecond => "at_least_one_second",
    }
}

fn search_state_name(state: zen_agent_domain::KnowledgeSearchState) -> &'static str {
    match state {
        zen_agent_domain::KnowledgeSearchState::Ready => "ready",
        zen_agent_domain::KnowledgeSearchState::ZeroMatch => "zero_match",
        zen_agent_domain::KnowledgeSearchState::Degraded => "degraded",
        zen_agent_domain::KnowledgeSearchState::Blocked => "blocked",
        zen_agent_domain::KnowledgeSearchState::Timeout => "timeout",
    }
}

fn service_error(kind: KnowledgeServiceErrorKind) -> KnowledgeServiceError {
    service_error_with_reason(kind, None, KnowledgeReasonCode::BackendFailed)
}

fn service_error_with_reason(
    kind: KnowledgeServiceErrorKind,
    backend_id: Option<KnowledgeBackendId>,
    reason_code: KnowledgeReasonCode,
) -> KnowledgeServiceError {
    KnowledgeServiceError {
        diagnostics: None,
        kind,
        backend_id,
        reason_code,
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::BTreeSet,
        path::PathBuf,
        sync::{Arc, Mutex},
    };

    use async_trait::async_trait;
    use time::{Duration, OffsetDateTime};
    use uuid::Uuid;
    use zen_agent_adapters::BuiltinPromptInjectionGuard;
    use zen_agent_domain::{
        KnowledgeBackendId, KnowledgeMetadata, KnowledgeReasonCode, KnowledgeRequestOrigin,
        KnowledgeRequestScope, SessionId, SessionLifecycleState, SessionRecord,
    };
    use zen_agent_ports::{
        KnowledgeBackendRegistryPort, KnowledgeDescriptorLookup, KnowledgeRetrieverLookup,
    };

    use crate::{
        app::contracts::SessionRuntimeReader,
        knowledge::{KnowledgeCoordinator, KnowledgeHitPolicy, KnowledgeHitPolicyDecision},
    };

    use super::{
        KnowledgeSearchRequest, KnowledgeService, KnowledgeServiceDeps, KnowledgeServiceErrorKind,
    };

    #[test]
    fn qwen_budget_requires_explicit_zenkb_selection_and_keeps_upstream_deadline() {
        let start = OffsetDateTime::now_utc();
        let upstream = start + Duration::seconds(30);
        for default_ms in [500, 5000] {
            assert_eq!(
                super::search_deadline(upstream, start, default_ms, true, true),
                start + Duration::seconds(15)
            );
            assert_eq!(
                super::search_deadline(upstream, start, default_ms, false, true),
                start + Duration::milliseconds(default_ms)
            );
            assert_eq!(
                super::search_deadline(upstream, start, default_ms, true, false),
                start + Duration::milliseconds(default_ms)
            );
            let short = start + Duration::milliseconds(100);
            assert_eq!(
                super::search_deadline(short, start, default_ms, true, true),
                short
            );
        }
    }

    #[derive(Clone)]
    struct StaticSessionReader {
        record: Option<SessionRecord>,
    }

    #[async_trait]
    impl SessionRuntimeReader for StaticSessionReader {
        async fn get_session(
            &self,
            _session_id: &SessionId,
        ) -> anyhow::Result<Option<SessionRecord>> {
            Ok(self.record.clone())
        }
    }

    #[derive(Default)]
    struct RecordingRegistry {
        scopes: Mutex<Vec<KnowledgeRequestScope>>,
    }

    #[async_trait]
    impl KnowledgeBackendRegistryPort for RecordingRegistry {
        async fn list_descriptors(
            &self,
            scope: &KnowledgeRequestScope,
        ) -> anyhow::Result<Vec<zen_agent_domain::KnowledgeBackendDescriptor>> {
            self.scopes.lock().expect("scope lock").push(scope.clone());
            Ok(Vec::new())
        }

        async fn inspect_descriptor(
            &self,
            _scope: &KnowledgeRequestScope,
            backend_id: &KnowledgeBackendId,
        ) -> anyhow::Result<KnowledgeDescriptorLookup> {
            Ok(KnowledgeDescriptorLookup::NotFound {
                backend_id: backend_id.clone(),
                reason_code: KnowledgeReasonCode::BackendNotFound,
            })
        }

        async fn resolve_workspace_descriptors(
            &self,
            scope: &KnowledgeRequestScope,
        ) -> anyhow::Result<Vec<zen_agent_domain::KnowledgeBackendDescriptor>> {
            self.scopes.lock().expect("scope lock").push(scope.clone());
            Ok(Vec::new())
        }

        async fn resolve_retriever(
            &self,
            _scope: &KnowledgeRequestScope,
            backend_id: &KnowledgeBackendId,
        ) -> anyhow::Result<KnowledgeRetrieverLookup> {
            Ok(KnowledgeRetrieverLookup::NotFound {
                backend_id: backend_id.clone(),
                reason_code: KnowledgeReasonCode::BackendNotFound,
            })
        }

        async fn static_validation_errors(
            &self,
            _scope: &KnowledgeRequestScope,
        ) -> anyhow::Result<Vec<zen_agent_domain::KnowledgeStaticValidationError>> {
            Ok(Vec::new())
        }
    }

    struct AllowHits;

    impl KnowledgeHitPolicy for AllowHits {
        fn evaluate(
            &self,
            _descriptor: &zen_agent_domain::KnowledgeBackendDescriptor,
            _hit: &zen_agent_domain::KnowledgeHit,
        ) -> KnowledgeHitPolicyDecision {
            KnowledgeHitPolicyDecision::Allow {
                trust_tier: crate::KnowledgeTrustTier::Unverified,
            }
        }
    }

    fn session_record(root: PathBuf) -> SessionRecord {
        let now = OffsetDateTime::now_utc();
        SessionRecord {
            owner_id: zen_agent_domain::UserId::local_single_user(),
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            session_id: SessionId(Uuid::new_v4()),
            workspace_id: "workspace-trusted".to_owned(),
            authorization_root: root.clone(),
            working_directory: root,
            lifecycle_state: SessionLifecycleState::Idle,
            created_at: now,
            updated_at: now,
        }
    }

    fn request(session_id: SessionId) -> KnowledgeSearchRequest {
        KnowledgeSearchRequest {
            session_id,
            query_text: "trusted query".to_owned(),
            backend_ids: Vec::new(),
            source_ids: Vec::new(),
            metadata_filter: KnowledgeMetadata::empty(),
            top_k: 4,
            token_budget: 256,
            deadline: OffsetDateTime::now_utc() + Duration::seconds(5),
            origin: KnowledgeRequestOrigin::Operator,
        }
    }

    fn service(
        record: Option<SessionRecord>,
        registry: Arc<RecordingRegistry>,
        allowed_backend_ids: BTreeSet<KnowledgeBackendId>,
    ) -> KnowledgeService {
        let coordinator = Arc::new(KnowledgeCoordinator::new(
            registry.clone(),
            Arc::new(AllowHits),
        ));
        KnowledgeService::new(KnowledgeServiceDeps {
            sessions: Arc::new(StaticSessionReader { record }),
            registry,
            coordinator,
            prompt_guard: Arc::new(BuiltinPromptInjectionGuard),
            allowed_backend_ids: Arc::new(allowed_backend_ids),
            operator: None,
        })
    }

    #[tokio::test]
    async fn knowledge_search_resolves_workspace_and_root_from_session() {
        let root = std::env::temp_dir().join(format!("knowledge-scope-{}", Uuid::new_v4()));
        let record = session_record(root.clone());
        let registry = Arc::new(RecordingRegistry::default());
        let service = service(Some(record.clone()), registry.clone(), BTreeSet::new());

        service
            .search(request(record.session_id.clone()))
            .await
            .expect("knowledge search");

        let scopes = registry.scopes.lock().expect("scope lock");
        let scope = scopes.first().expect("recorded scope");
        assert_eq!(scope.workspace_id().0, "workspace-trusted");
        assert_eq!(scope.authorization_root(), root);
        assert_eq!(scope.session_id(), Some(&record.session_id));
        assert_eq!(scope.origin(), KnowledgeRequestOrigin::Operator);
    }

    #[tokio::test]
    async fn knowledge_search_rejects_missing_session() {
        let registry = Arc::new(RecordingRegistry::default());
        let service = service(None, registry, BTreeSet::new());

        let error = service
            .search(request(SessionId(Uuid::new_v4())))
            .await
            .expect_err("missing session must fail");

        assert_eq!(error.kind, KnowledgeServiceErrorKind::SessionNotFound);
    }

    #[tokio::test]
    async fn knowledge_search_filter_cannot_expand_runtime_allowlist() {
        let root = std::env::temp_dir().join(format!("knowledge-scope-{}", Uuid::new_v4()));
        let record = session_record(root);
        let registry = Arc::new(RecordingRegistry::default());
        let service = service(Some(record.clone()), registry, BTreeSet::new());
        let mut input = request(record.session_id);
        input.backend_ids = vec![KnowledgeBackendId::new("not-allowed").expect("backend id")];

        let error = service
            .search(input)
            .await
            .expect_err("allowlist expansion must fail");

        assert_eq!(error.kind, KnowledgeServiceErrorKind::InvalidArgument);
    }
}
