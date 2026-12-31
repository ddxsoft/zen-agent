use std::{collections::BTreeSet, fmt, sync::Arc};

mod operator;
mod replay;
mod tool;

use time::OffsetDateTime;
use zen_agent_domain::{
    KnowledgeBackendAccessPolicy, KnowledgeBackendCapabilities, KnowledgeBackendDescriptor,
    KnowledgeBackendId, KnowledgeBackendPolicy, KnowledgeBackendSourceScope, KnowledgeHit,
    KnowledgeMetadata, KnowledgePromptRetrievalPolicy, KnowledgeQuery, KnowledgeQueryText,
    KnowledgeReasonCode, KnowledgeRequestOrigin, KnowledgeRequestScope,
    KnowledgeRetrievalCompletedPayload, KnowledgeSourceId, KnowledgeStaticValidationError,
    PromptGuardSourceKind, PromptGuardVerdictOutcome, SessionId, WorkspaceId,
    MAX_KNOWLEDGE_QUERY_BYTES,
};
use zen_agent_ports::{KnowledgeCheckEvidence, PromptGuardPort, PromptGuardRequest};

use crate::{
    app::contracts::SessionRuntimeReader,
    app::core_types::PromptContextSourceRequest,
    app::runtime_builder::{
        KnowledgeOperatorSourceInput, KnowledgePromptRetrievalOverrides,
        ReloadableKnowledgeRuntime, RuntimeKnowledgeDeps,
    },
    knowledge::{
        project_guarded_knowledge_hits_with_options, KnowledgeAggregateDiagnostics,
        KnowledgeContextProjection, KnowledgeCoordinatorErrorKind, KnowledgeCoordinatorRequest,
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
fn remaining(deadline: OffsetDateTime) -> std::time::Duration {
    (deadline - OffsetDateTime::now_utc())
        .try_into()
        .unwrap_or_default()
}

// Collapse separators before budgeting. A pending space is emitted only if the
// following scalar also fits, so a truncated prefix never ends with a space.
fn prompt_query(prompt: &str, max_bytes: usize) -> (String, bool) {
    let limit = max_bytes.min(MAX_KNOWLEDGE_QUERY_BYTES);
    let mut text = String::with_capacity(prompt.len().min(limit));
    let mut space = false;
    for ch in prompt.chars() {
        if ch.is_control() || ch.is_whitespace() {
            space = !text.is_empty();
            continue;
        }
        if text.len() + usize::from(space) + ch.len_utf8() > limit {
            return (text, true);
        }
        if space {
            text.push(' ');
            space = false;
        }
        text.push(ch);
    }
    (text, false)
}

fn configured_required_source(
    runtime: &RuntimeKnowledgeDeps,
    workspace_id: &str,
    scope: Option<&KnowledgeRequestScope>,
) -> Option<KnowledgeBackendId> {
    let operator = runtime.operator.as_ref()?;
    if operator.workspace_id.0 != workspace_id
        || scope.is_some_and(|scope| scope.authorization_root() != operator.authorization_root)
    {
        return None;
    }
    operator.catalog.sources.iter().find_map(|source| {
        let id = source.backend_id.as_ref()?;
        (source.final_source
            && source.enabled == Some(true)
            && source.required == Some(true)
            && source.prompt_retrieval == Some(KnowledgePromptRetrievalPolicy::Automatic)
            && runtime.allowed_backend_ids.contains(id))
        .then(|| id.clone())
    })
}

#[derive(Clone)]
pub(crate) struct KnowledgeServiceDeps {
    pub sessions: Arc<dyn SessionRuntimeReader>,
    pub runtime: Arc<ReloadableKnowledgeRuntime>,
    pub prompt_guard: Arc<dyn PromptGuardPort>,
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
    query_truncated: bool,
    pub selected_backend_ids: Vec<KnowledgeBackendId>,
    pub projection: KnowledgeContextProjection,
    pub diagnostics: Option<KnowledgeAggregateDiagnostics>,
    pub required_blocker: Option<KnowledgeRequiredBlocker>,
    pub failure_reason_code: Option<KnowledgeReasonCode>,
}

impl KnowledgePromptOutcome {
    fn degraded(
        mut self,
        required: Option<KnowledgeBackendId>,
        reason: KnowledgeReasonCode,
    ) -> Self {
        self.required_blocker = required.map(|id| KnowledgeRequiredBlocker {
            backend_id: Some(id),
            reason_code: reason,
        });
        self.failure_reason_code = Some(reason);
        self
    }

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
                aggregate.map_or(self.selected_backend_ids.len(), |item| {
                    item.degraded_backend_count
                }),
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
            truncated: self.query_truncated
                || self.projection.truncated
                || aggregate.is_some_and(|item| item.truncated),
        })
    }
}

impl KnowledgeService {
    pub(crate) fn new(deps: KnowledgeServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) fn service_name(&self) -> &'static str {
        "knowledge"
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
        let runtime = self.deps.runtime.snapshot();
        runtime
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

    pub(crate) async fn search_prompt_automatic(
        &self,
        session_id: &SessionId,
        input: &PromptContextSourceRequest,
    ) -> Result<KnowledgePromptOutcome, KnowledgeServiceError> {
        tokio::select! {
            biased;
            _ = input.knowledge_cancellation.cancelled() => Err(service_error(KnowledgeServiceErrorKind::Cancelled)),
            result = self.search_prompt_sources(session_id, input) => result,
        }
    }

    async fn search_prompt_sources(
        &self,
        session_id: &SessionId,
        input: &PromptContextSourceRequest,
    ) -> Result<KnowledgePromptOutcome, KnowledgeServiceError> {
        let mut outcome = KnowledgePromptOutcome::default();
        if input.prompt_text.trim().is_empty() {
            return Ok(outcome);
        }
        // The allowlist, registry, coordinator and overrides must refer to the same
        // generation even when the workbench reloads while awaiting the session.
        let runtime = self.deps.runtime.snapshot();
        let started = OffsetDateTime::now_utc();
        let overrides = runtime.prompt_retrieval_overrides.as_ref();
        let override_timeout_ms = overrides
            .and_then(|o| o.timeout_ms)
            .map(|ms| ms.clamp(100, 60_000));
        let default_ms = override_timeout_ms
            .unwrap_or(PROMPT_KNOWLEDGE_TIMEOUT_MILLIS)
            .min(PROMPT_KNOWLEDGE_TIMEOUT_MILLIS);
        let initial_deadline = input
            .knowledge_deadline
            .min(started + time::Duration::milliseconds(default_ms));
        let unavailable = |scope, reason| {
            KnowledgePromptOutcome::default().degraded(
                configured_required_source(&runtime, &input.workspace_id, scope),
                reason,
            )
        };
        if remaining(initial_deadline).is_zero() {
            return Ok(unavailable(None, KnowledgeReasonCode::BackendTimeout));
        }
        let scope = match tokio::time::timeout(
            remaining(initial_deadline),
            self.resolve_scope_in(session_id, KnowledgeRequestOrigin::Prompt, &runtime),
        )
        .await
        {
            Ok(Ok(scope)) => scope,
            Ok(Err(error)) => return Ok(unavailable(None, error.reason_code)),
            Err(_) => return Ok(unavailable(None, KnowledgeReasonCode::BackendTimeout)),
        };
        let owner_id = scope
            .retrieval_owner()
            .map_or_else(zen_agent_domain::UserId::local_single_user, |owner| {
                owner.user_id
            });
        if scope.workspace_id().0 != input.workspace_id
            || scope.session_id() != Some(session_id)
            || owner_id != input.owner_id
        {
            return Err(service_error(KnowledgeServiceErrorKind::InvalidArgument));
        }
        let descriptors = match tokio::time::timeout(
            remaining(initial_deadline),
            runtime
                .registry
                .prompt_descriptors(&scope, initial_deadline, None),
        )
        .await
        {
            Ok(Ok(descriptors)) => descriptors,
            Ok(Err(error))
                if scope.retrieval_owner().is_some()
                    && error
                        .downcast_ref::<zen_agent_domain::KnowledgeBackendFailure>()
                        .is_some_and(|failure| {
                            failure.kind
                                == zen_agent_domain::KnowledgeBackendFailureKind::BindingUnavailable
                        }) =>
            {
                // A required automatic backend exists, but the Team registry
                // could not verify its binding. No authorized id or attempt yet.
                outcome.required_blocker = Some(KnowledgeRequiredBlocker {
                    backend_id: None,
                    reason_code: KnowledgeReasonCode::BackendFailed,
                });
                outcome.failure_reason_code = Some(KnowledgeReasonCode::BackendFailed);
                return Ok(outcome);
            }
            Ok(Err(_)) => {
                return Ok(unavailable(
                    Some(&scope),
                    KnowledgeReasonCode::BackendFailed,
                ))
            }
            Err(_) => {
                return Ok(unavailable(
                    Some(&scope),
                    KnowledgeReasonCode::BackendTimeout,
                ))
            }
        };
        let mut selected = descriptors
            .into_iter()
            .filter(|d| {
                d.policy.enabled
                    && d.policy.prompt_retrieval == KnowledgePromptRetrievalPolicy::Automatic
                    && scope.allowed_backend_ids().contains(&d.backend_id)
            })
            .collect::<Vec<_>>();
        selected.sort_by(|left, right| left.backend_id.cmp(&right.backend_id));
        if selected.is_empty() {
            return Ok(outcome);
        }
        let required = selected
            .iter()
            .find(|d| d.policy.required)
            .map(|d| d.backend_id.clone());
        outcome.attempted = true;
        outcome.selected_backend_ids = selected.iter().map(|d| d.backend_id.clone()).collect();
        let zenkb_only = selected
            .iter()
            .all(|d| d.adapter_kind.as_str() == "zenkb_http");
        let deadline = match override_timeout_ms.filter(|_| zenkb_only) {
            Some(ms) => input
                .knowledge_deadline
                .min(started + time::Duration::milliseconds(ms)),
            None => search_deadline(
                input.knowledge_deadline,
                started,
                default_ms,
                zenkb_only,
                qwen_budget_enabled(),
            ),
        };
        let limit = selected
            .iter()
            .map(|d| d.capabilities.max_query_bytes)
            .min()
            .unwrap_or_default();
        let (text, truncated) = prompt_query(&input.prompt_text, limit);
        outcome.query_truncated = truncated;
        let top_k = overrides
            .and_then(|o| o.top_k)
            .map(|k| k.clamp(1, 20))
            .unwrap_or(PROMPT_KNOWLEDGE_TOP_K);
        let query = KnowledgeQueryText::new(text).and_then(|text| {
            KnowledgeQuery::new(
                scope.clone(),
                text,
                outcome.selected_backend_ids.clone(),
                Vec::new(),
                KnowledgeMetadata::empty(),
                top_k,
                PROMPT_KNOWLEDGE_TOKEN_BUDGET,
                deadline,
            )
        });
        let Ok(query) = query else {
            return Ok(outcome.degraded(required, KnowledgeReasonCode::SearchDegraded));
        };
        if remaining(deadline).is_zero() {
            return Ok(outcome.degraded(required, KnowledgeReasonCode::BackendTimeout));
        }
        let response = match tokio::time::timeout(
            remaining(deadline),
            runtime.coordinator.search_prompt(
                query,
                &selected,
                overrides.and_then(|o| o.score_threshold),
            ),
        )
        .await
        {
            Ok(Ok(response)) => response,
            Ok(Err(error)) => {
                outcome.diagnostics = error.diagnostics;
                let blocker = if error.kind == KnowledgeCoordinatorErrorKind::RequiredBackendFailed
                {
                    error.backend_id.or(required)
                } else {
                    required
                };
                return Ok(outcome.degraded(blocker, error.reason_code));
            }
            Err(_) => return Ok(outcome.degraded(required, KnowledgeReasonCode::BackendTimeout)),
        };
        outcome.diagnostics = Some(response.diagnostics);
        Ok(self
            .project_prompt_hits(
                outcome,
                &scope,
                &selected,
                response.hits,
                deadline,
                overrides,
            )
            .await)
    }

    async fn project_prompt_hits(
        &self,
        mut outcome: KnowledgePromptOutcome,
        scope: &KnowledgeRequestScope,
        selected: &[KnowledgeBackendDescriptor],
        mut hits: Vec<KnowledgeHit>,
        deadline: OffsetDateTime,
        overrides: Option<&KnowledgePromptRetrievalOverrides>,
    ) -> KnowledgePromptOutcome {
        let score_threshold = overrides
            .and_then(|o| o.score_threshold)
            .filter(|t| t.is_finite());
        let include_citations = overrides.and_then(|o| o.include_citations).unwrap_or(true);
        let is_required = |hit: &KnowledgeHit| {
            selected
                .iter()
                .any(|d| d.policy.required && d.backend_id == hit.citation.reference.backend_id)
        };
        // Spend the shared guard deadline on required evidence first, preserving
        // rank within each group. A slow optional guard cannot erase it.
        hits.sort_by_key(|hit| !is_required(hit));
        let mut guarded_hits = Vec::new();
        let mut blocked_backend_ids = BTreeSet::new();
        let mut timed_out = BTreeSet::new();
        for hit in hits {
            if let (Some(threshold), Some(score)) = (score_threshold, hit.relevance.score_millis) {
                if f64::from(score) / 1000.0 < threshold {
                    continue;
                }
            }
            let budget = remaining(deadline);
            if budget.is_zero() {
                timed_out.insert(hit.citation.reference.backend_id.clone());
                blocked_backend_ids.insert(hit.citation.reference.backend_id);
                continue;
            }
            let source_text = format!("{}\n{}", hit.citation.title.as_str(), hit.excerpt.as_str());
            let verdict = tokio::time::timeout(
                budget,
                self.deps.prompt_guard.evaluate_prompt(PromptGuardRequest {
                    workspace_id: scope.workspace_id().0.clone(),
                    session_id: scope.session_id().map(|id| id.0.to_string()),
                    task_id: None,
                    source_kind: PromptGuardSourceKind::ToolResultReentry,
                    source_text,
                }),
            )
            .await;
            if verdict.is_err() || remaining(deadline).is_zero() {
                timed_out.insert(hit.citation.reference.backend_id.clone());
            } else if matches!(verdict, Ok(Ok(ref v)) if v.outcome == PromptGuardVerdictOutcome::Allow)
            {
                guarded_hits.push(hit);
                continue;
            }
            blocked_backend_ids.insert(hit.citation.reference.backend_id);
        }
        for descriptor in selected {
            let id = &descriptor.backend_id;
            if descriptor.policy.required
                && blocked_backend_ids.contains(id)
                && (timed_out.contains(id)
                    || !guarded_hits
                        .iter()
                        .any(|hit| &hit.citation.reference.backend_id == id))
            {
                outcome.projection.guard_blocked_count = blocked_backend_ids.len();
                let reason = if timed_out.contains(id) {
                    KnowledgeReasonCode::BackendTimeout
                } else {
                    KnowledgeReasonCode::BackendTrustBlocked
                };
                return outcome.degraded(Some(id.clone()), reason);
            }
        }
        let projection = project_guarded_knowledge_hits_with_options(
            &guarded_hits,
            PROMPT_KNOWLEDGE_RENDERED_BYTES,
            include_citations,
            is_required,
            |hit| {
                let reference = &hit.citation.reference;
                let backend = selected
                    .iter()
                    .find(|backend| backend.backend_id == reference.backend_id)?;
                replay::source_receipt(scope, backend, &reference.source_id).ok()
            },
        );
        match projection {
            Ok(projection) => outcome.projection = projection,
            Err(backend_id) => {
                outcome.projection.truncated = true;
                outcome.required_blocker = Some(KnowledgeRequiredBlocker {
                    backend_id: Some(backend_id),
                    reason_code: KnowledgeReasonCode::BackendResponseLimitExceeded,
                });
            }
        }
        outcome.projection.guard_blocked_count = blocked_backend_ids.len();
        outcome.failure_reason_code = if !timed_out.is_empty() {
            Some(KnowledgeReasonCode::BackendTimeout)
        } else {
            (!blocked_backend_ids.is_empty()).then_some(KnowledgeReasonCode::BackendTrustBlocked)
        };
        outcome
    }

    async fn resolve_scope(
        &self,
        session_id: &SessionId,
        origin: KnowledgeRequestOrigin,
    ) -> Result<KnowledgeRequestScope, KnowledgeServiceError> {
        let runtime = self.deps.runtime.snapshot();
        self.resolve_scope_in(session_id, origin, &runtime).await
    }

    async fn resolve_scope_in(
        &self,
        session_id: &SessionId,
        origin: KnowledgeRequestOrigin,
        runtime: &RuntimeKnowledgeDeps,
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
                runtime.allowed_backend_ids.iter().cloned(),
            )
            .map_err(|_| service_error(KnowledgeServiceErrorKind::InvalidArgument));
        }
        KnowledgeRequestScope::from_trusted_context(
            WorkspaceId(session.workspace_id),
            session.authorization_root,
            Some(session.session_id),
            origin,
            runtime.allowed_backend_ids.iter().cloned(),
        )
        .map_err(|_| service_error(KnowledgeServiceErrorKind::InvalidArgument))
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
        ReloadableKnowledgeRuntime,
    };

    use super::{
        KnowledgeOperatorSearchRequest, KnowledgeService, KnowledgeServiceDeps,
        KnowledgeServiceErrorKind,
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
        descriptors: Vec<zen_agent_domain::KnowledgeBackendDescriptor>,
        fail_list: bool,
        reload_after_list: Mutex<Option<Arc<ReloadableKnowledgeRuntime>>>,
    }

    #[async_trait]
    impl KnowledgeBackendRegistryPort for RecordingRegistry {
        async fn list_descriptors(
            &self,
            scope: &KnowledgeRequestScope,
        ) -> anyhow::Result<Vec<zen_agent_domain::KnowledgeBackendDescriptor>> {
            self.scopes.lock().expect("scope lock").push(scope.clone());
            anyhow::ensure!(!self.fail_list, "fixture list unavailable");
            if let Some(runtime) = self.reload_after_list.lock().unwrap().take() {
                runtime.replace(crate::RuntimeKnowledgeDeps::empty());
            }
            Ok(self.descriptors.clone())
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
            Ok(self.descriptors.clone())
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

    fn request() -> KnowledgeOperatorSearchRequest {
        KnowledgeOperatorSearchRequest {
            query_text: "trusted query".to_owned(),
            backend_ids: Vec::new(),
            source_ids: Vec::new(),
            metadata_filter: KnowledgeMetadata::empty(),
            top_k: 4,
            token_budget: 256,
            deadline: OffsetDateTime::now_utc() + Duration::seconds(5),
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
        let runtime = crate::RuntimeKnowledgeDeps::new(
            registry,
            coordinator,
            allowed_backend_ids,
        )
        .expect("runtime knowledge deps");
        KnowledgeService::new(KnowledgeServiceDeps {
            sessions: Arc::new(StaticSessionReader { record }),
            runtime: Arc::new(ReloadableKnowledgeRuntime::new(runtime)),
            prompt_guard: Arc::new(BuiltinPromptInjectionGuard),
        })
    }

    fn automatic_descriptor() -> zen_agent_domain::KnowledgeBackendDescriptor {
        use zen_agent_domain::*;
        KnowledgeBackendDescriptor::new(
            KnowledgeBackendId::new("active").unwrap(),
            KnowledgeTitle::new("Active").unwrap(),
            KnowledgeAdapterKind::new("test").unwrap(),
            KnowledgeBackendPolicy {
                enabled: true,
                required: true,
                prompt_retrieval: KnowledgePromptRetrievalPolicy::Automatic,
            },
            KnowledgeBackendLocation::Endpoint(KnowledgeUri::new("https://example.test").unwrap()),
            KnowledgeBackendSourceScope::Workspace,
            vec![],
            None,
            KnowledgeBackendAccessPolicy {
                allow_network: false,
                allow_local_process: false,
            },
            KnowledgeBackendCapabilities::new(
                true, false, false, false, true, true, true, 512, 4, 4, 4096,
            )
            .unwrap(),
        )
        .unwrap()
    }

    async fn automatic_search(
        service: &KnowledgeService,
        session: &SessionRecord,
    ) -> super::KnowledgePromptOutcome {
        service
            .search_prompt_automatic(
                &session.session_id,
                &crate::app::core_types::PromptContextSourceRequest {
                    owner_id: session.owner_id,
                    session_id: session.session_id.0.to_string(),
                    workspace_id: session.workspace_id.clone(),
                    active_goal_id: None,
                    prompt_text: "setup".to_owned(),
                    knowledge_deadline: OffsetDateTime::now_utc() + Duration::seconds(1),
                    knowledge_cancellation: Default::default(),
                },
            )
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn automatic_selection_and_retrieval_use_the_same_snapshot() {
        let session = session_record(std::env::temp_dir());
        let backend = automatic_descriptor();
        let registry = Arc::new(RecordingRegistry {
            descriptors: vec![backend.clone()],
            ..Default::default()
        });
        let service = service(
            Some(session.clone()),
            registry.clone(),
            BTreeSet::from([backend.backend_id.clone()]),
        );
        *registry.reload_after_list.lock().unwrap() = Some(service.deps.runtime.clone());

        let result = automatic_search(&service, &session).await;
        let blocker = result
            .required_blocker
            .expect("selected required source without a retriever");
        assert_eq!(blocker.backend_id, Some(backend.backend_id));
        assert_eq!(blocker.reason_code, KnowledgeReasonCode::BackendNotFound);
        assert!(!automatic_search(&service, &session).await.attempted);
    }

    #[tokio::test]
    async fn automatic_registry_failure_uses_only_current_workspace_grants() -> anyhow::Result<()> {
        use zen_agent_domain::{
            KnowledgeBackendSourceScope, KnowledgePromptRetrievalPolicy, WorkspaceId,
        };
        let session = session_record(std::env::temp_dir());
        let backend = automatic_descriptor();
        let registry = Arc::new(RecordingRegistry {
            fail_list: true,
            ..Default::default()
        });
        let service = service(
            Some(session.clone()),
            registry,
            BTreeSet::from([backend.backend_id.clone()]),
        );
        let source = crate::KnowledgeOperatorSourceInput {
            backend_id: Some(backend.backend_id.clone()),
            source_scope: KnowledgeBackendSourceScope::Workspace,
            source_label: "synthetic".to_owned(),
            state: "valid".to_owned(),
            final_source: true,
            shadowed_sources: Vec::new(),
            enabled: Some(true),
            required: Some(true),
            prompt_retrieval: Some(KnowledgePromptRetrievalPolicy::Automatic),
            reason_code: KnowledgeReasonCode::BackendCheckReady,
        };
        let store = Arc::new(
            zen_agent_adapters::SqliteRuntimeStateStore::connect("sqlite::memory:").await?,
        );
        for case in [
            "selected",
            "shadowed",
            "disabled",
            "manual",
            "optional",
            "ungranted",
            "foreign",
        ] {
            let mut source = source.clone();
            let mut workspace_id = WorkspaceId(session.workspace_id.clone());
            match case {
                "shadowed" => source.final_source = false,
                "disabled" => source.enabled = Some(false),
                "manual" => {
                    source.prompt_retrieval = Some(KnowledgePromptRetrievalPolicy::Disabled)
                }
                "optional" => source.required = Some(false),
                "ungranted" => source.backend_id = Some(KnowledgeBackendId::new("other")?),
                "foreign" => workspace_id = WorkspaceId("foreign".into()),
                _ => {}
            }
            let deps = service.deps.runtime.snapshot().with_operator_deps(
                crate::RuntimeKnowledgeOperatorDeps {
                    checker: Arc::new(zen_agent_adapters::StaticKnowledgeBackendChecker::empty()),
                    check_store: store.clone(),
                    catalog: Arc::new(crate::KnowledgeOperatorCatalogInput {
                        sources: vec![source],
                        validation_errors: Vec::new(),
                    }),
                    workspace_id,
                    authorization_root: session.authorization_root.clone(),
                },
            )?;
            service.deps.runtime.replace(deps);
            let result = automatic_search(&service, &session).await;
            assert_eq!(
                result.required_blocker.is_some(),
                case == "selected",
                "{case}"
            );
            assert!(result.failure_reason_code.is_some());
            assert!(result.selected_backend_ids.is_empty());
            assert!(!result.attempted);
            assert!(result.to_runtime_payload().is_none());
        }
        Ok(())
    }

    #[tokio::test]
    async fn automatic_normalization_does_not_relax_manual_search() {
        let session = session_record(std::env::temp_dir());
        let registry = Arc::new(RecordingRegistry::default());
        let service = service(Some(session.clone()), registry.clone(), BTreeSet::new());
        for text in [
            "line\nbreak".into(),
            "a\tb".into(),
            "a\0b".into(),
            "x".repeat(4097),
        ] {
            let scope = service
                .resolve_scope(&session.session_id, KnowledgeRequestOrigin::Operator)
                .await
                .unwrap();
            let mut query = request();
            query.query_text = text;
            assert_eq!(
                service
                    .search_in_scope(scope, query)
                    .await
                    .unwrap_err()
                    .kind,
                KnowledgeServiceErrorKind::InvalidArgument
            );
        }
        assert!(registry.scopes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn knowledge_search_resolves_workspace_and_root_from_session() {
        let root = std::env::temp_dir().join(format!("knowledge-scope-{}", Uuid::new_v4()));
        let record = session_record(root.clone());
        let registry = Arc::new(RecordingRegistry::default());
        let service = service(Some(record.clone()), registry.clone(), BTreeSet::new());

        let scope = service
            .resolve_scope(&record.session_id, KnowledgeRequestOrigin::Operator)
            .await
            .unwrap();
        service
            .search_in_scope(scope, request())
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
            .resolve_scope(&SessionId(Uuid::new_v4()), KnowledgeRequestOrigin::Operator)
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
        let scope = service
            .resolve_scope(&record.session_id, KnowledgeRequestOrigin::Operator)
            .await
            .unwrap();
        let mut input = request();
        input.backend_ids = vec![KnowledgeBackendId::new("not-allowed").expect("backend id")];

        let error = service
            .search_in_scope(scope, input)
            .await
            .expect_err("allowlist expansion must fail");

        assert_eq!(error.kind, KnowledgeServiceErrorKind::InvalidArgument);
    }

    #[tokio::test]
    async fn knowledge_operator_search_without_operator_denies_without_registry_call() {
        let registry = Arc::new(RecordingRegistry::default());
        let service = service(None, registry.clone(), BTreeSet::new());

        let error = service
            .search_for_operator(super::KnowledgeOperatorSearchRequest {
                query_text: "policy".to_owned(),
                backend_ids: Vec::new(),
                source_ids: Vec::new(),
                metadata_filter: KnowledgeMetadata::empty(),
                top_k: 5,
                token_budget: 256,
                deadline: OffsetDateTime::now_utc() + time::Duration::seconds(5),
            })
            .await
            .expect_err("missing operator must deny");

        assert_eq!(error.kind, KnowledgeServiceErrorKind::RegistryUnavailable);
        assert_eq!(
            error.reason_code,
            KnowledgeReasonCode::BackendNoneConfigured
        );
        assert!(
            registry.scopes.lock().expect("scope lock").is_empty(),
            "denied operator search must not touch registry"
        );
    }

    #[test]
    fn knowledge_domain_has_no_runtime_architecture_operator_pass_throughs() {
        let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let accessors = std::fs::read_to_string(
            manifest_dir.join("src/app/composition/accessors_and_sessions.rs"),
        )
        .expect("read accessors_and_sessions.rs");
        for forbidden in [
            "async fn list_knowledge_backends_for_operator(",
            "async fn inspect_knowledge_backend_for_operator(",
            "async fn check_knowledge_backend_for_operator(",
            "async fn search_knowledge_for_operator(",
            "async fn knowledge_readiness_for_operator(",
        ] {
            assert!(
                !accessors.contains(forbidden),
                "RuntimeArchitecture must not retain knowledge operator pass-through: {forbidden}"
            );
        }

        let runtime_src =
            std::fs::read_to_string(manifest_dir.join("src/app/runtime.rs")).expect("read runtime");
        // Ignore rustfmt's line wrapping, but check every operator adapter's own body.
        let runtime_src: String = runtime_src
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect();
        for (method, service_call) in [
            (
                "list_knowledge_backends_for_operator",
                "list_for_operator()",
            ),
            (
                "inspect_knowledge_backend_for_operator",
                "inspect_for_operator(backend_id.into())",
            ),
            (
                "check_knowledge_backend_for_operator",
                "check_for_operator(backend_id.into())",
            ),
            (
                "search_knowledge_for_operator",
                "search_for_operator(request)",
            ),
            (
                "knowledge_readiness_for_operator",
                "readiness_for_operator(now)",
            ),
        ] {
            let marker = format!("pubasyncfn{method}(");
            let (_, method_src) = runtime_src
                .split_once(&marker)
                .unwrap_or_else(|| panic!("missing ZenAgentApp::{method}"));
            let (_, body_src) = method_src.split_once('{').expect("adapter body start");
            let (body, _) = body_src.split_once('}').expect("adapter body end");
            assert_eq!(
                body,
                format!("self.architecture().knowledge_service().{service_call}.await"),
                "ZenAgentApp::{method} must connect directly to knowledge_service()"
            );
        }

        for submodule in [
            "src/app/services/knowledge/tool.rs",
            "src/app/services/knowledge/operator.rs",
        ] {
            let path = manifest_dir.join(submodule);
            let src = std::fs::read_to_string(&path)
                .unwrap_or_else(|err| panic!("expected split submodule {}: {err}", path.display()));
            assert!(
                !src.contains("SqliteRuntimeStateStore"),
                "{submodule} must not depend on concrete SQLite store"
            );
        }
    }

    #[tokio::test]
    async fn reloadable_knowledge_runtime_switches_backends_without_recreating_service() {
        let root = std::env::temp_dir().join(format!("knowledge-reload-{}", Uuid::new_v4()));
        let record = session_record(root.clone());
        let initial_registry = Arc::new(RecordingRegistry::default());
        let initial_coordinator = Arc::new(KnowledgeCoordinator::new(
            initial_registry.clone(),
            Arc::new(AllowHits),
        ));
        let runtime = Arc::new(ReloadableKnowledgeRuntime::new(
            crate::RuntimeKnowledgeDeps::new(initial_registry.clone(), initial_coordinator, [])
                .unwrap(),
        ));
        let svc = KnowledgeService::new(KnowledgeServiceDeps {
            sessions: Arc::new(StaticSessionReader {
                record: Some(record.clone()),
            }),
            runtime: runtime.clone(),
            prompt_guard: Arc::new(BuiltinPromptInjectionGuard),
        });

        let scope1 = svc
            .resolve_scope(&record.session_id, KnowledgeRequestOrigin::Prompt)
            .await
            .unwrap();
        assert!(scope1.allowed_backend_ids().is_empty());

        let hot_id = KnowledgeBackendId::new("zenkb-workbench").unwrap();
        let next_registry = Arc::new(RecordingRegistry::default());
        let next_coordinator = Arc::new(KnowledgeCoordinator::new(
            next_registry.clone(),
            Arc::new(AllowHits),
        ));
        runtime.replace(
            crate::RuntimeKnowledgeDeps::new(
                next_registry,
                next_coordinator,
                vec![hot_id.clone()],
            )
            .unwrap(),
        );

        let scope2 = svc
            .resolve_scope(&record.session_id, KnowledgeRequestOrigin::Prompt)
            .await
            .unwrap();
        assert!(scope2.allowed_backend_ids().contains(&hot_id));
    }
}
