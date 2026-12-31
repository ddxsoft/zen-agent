use std::{collections::BTreeSet, fmt, sync::Arc};

mod operator;
mod replay;
mod tool;

use time::OffsetDateTime;
use zen_agent_domain::{
    KnowledgeBackendAccessPolicy, KnowledgeBackendCapabilities, KnowledgeBackendId,
    KnowledgeBackendPolicy, KnowledgeBackendSourceScope, KnowledgeHit, KnowledgeMetadata,
    KnowledgePromptRetrievalPolicy, KnowledgeQuery, KnowledgeQueryText, KnowledgeReasonCode,
    KnowledgeRequestOrigin, KnowledgeRequestScope, KnowledgeRetrievalCompletedPayload,
    KnowledgeSourceId, KnowledgeStaticValidationError, PromptGuardSourceKind,
    PromptGuardVerdictOutcome, SessionId, WorkspaceId,
};
use zen_agent_ports::{KnowledgeCheckEvidence, PromptGuardPort, PromptGuardRequest};

use crate::{
    app::contracts::SessionRuntimeReader,
    app::runtime_builder::{KnowledgeOperatorSourceInput, ReloadableKnowledgeRuntime},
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
    pub(crate) fn new(deps: KnowledgeServiceDeps) -> Self {
        Self { deps }
    }

    pub(crate) fn service_name(&self) -> &'static str {
        "knowledge"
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
        session_id: SessionId,
        prompt_text: String,
        deadline: OffsetDateTime,
        cancellation: tokio_util::sync::CancellationToken,
    ) -> Result<KnowledgePromptOutcome, KnowledgeServiceError> {
        let started = OffsetDateTime::now_utc();
        let upstream_deadline = deadline;
        let runtime = self.deps.runtime.snapshot();
        let overrides = runtime.prompt_retrieval_overrides.clone();
        let enabled = qwen_budget_enabled();
        let override_timeout_ms = overrides
            .as_ref()
            .and_then(|o| o.timeout_ms)
            .map(|ms| ms.clamp(100, 60_000));
        let top_k = overrides
            .as_ref()
            .and_then(|o| o.top_k)
            .map(|k| k.clamp(1, 20))
            .unwrap_or(PROMPT_KNOWLEDGE_TOP_K);
        let score_threshold = overrides
            .as_ref()
            .and_then(|o| o.score_threshold)
            .filter(|t| t.is_finite());
        let include_citations = overrides
            .as_ref()
            .and_then(|o| o.include_citations)
            .unwrap_or(true);
        let initial_deadline = search_deadline(
            deadline,
            started,
            PROMPT_KNOWLEDGE_TIMEOUT_MILLIS,
            false,
            enabled,
        );
        let deadline = if let Some(ms) = override_timeout_ms {
            upstream_deadline.min(started + time::Duration::milliseconds(ms))
        } else {
            search_deadline(
                deadline,
                started,
                PROMPT_KNOWLEDGE_TIMEOUT_MILLIS,
                true,
                enabled,
            )
        };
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
                        let descriptors = runtime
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
                let zenkb_only = selected
                    .iter()
                    .all(|d| d.adapter_kind.as_str() == "zenkb_http");
                let deadline = if let Some(ms) = override_timeout_ms.filter(|_| zenkb_only) {
                    upstream_deadline.min(started + time::Duration::milliseconds(ms))
                } else {
                    search_deadline(
                        upstream_deadline,
                        started,
                        PROMPT_KNOWLEDGE_TIMEOUT_MILLIS,
                        zenkb_only,
                        enabled,
                    )
                };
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
                            top_k,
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
                        if let Some(threshold) = score_threshold {
                            if let Some(score_millis) = hit.relevance.score_millis {
                                if f64::from(score_millis) / 1000.0 < threshold {
                                    continue;
                                }
                            }
                        }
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
                    let projection = project_guarded_knowledge_hits_with_options(
                        &guarded_hits,
                        PROMPT_KNOWLEDGE_RENDERED_BYTES,
                        include_citations,
                        |hit| {
                            selected.iter().any(|descriptor| {
                                descriptor.policy.required
                                    && descriptor.backend_id == hit.citation.reference.backend_id
                            })
                        },
                        |hit| {
                            let reference = &hit.citation.reference;
                            let backend = selected
                                .iter()
                                .find(|backend| backend.backend_id == reference.backend_id)?;
                            replay::source_receipt(&scope, backend, &reference.source_id).ok()
                        },
                    );
                    let (mut projection, required_blocker) = match projection {
                        Ok(projection) => (projection, None),
                        Err(backend_id) => (
                            KnowledgeContextProjection {
                                truncated: true,
                                ..KnowledgeContextProjection::default()
                            },
                            Some(KnowledgeRequiredBlocker {
                                backend_id: Some(backend_id),
                                reason_code: KnowledgeReasonCode::BackendResponseLimitExceeded,
                            }),
                        ),
                    };
                    projection.guard_blocked_count = blocked_backend_ids.len();
                    ensure_active()?;
                    Ok(KnowledgePromptOutcome {
                        attempted: true,
                        selected_backend_ids: selected_ids,
                        projection,
                        diagnostics: Some(response.diagnostics),
                        required_blocker,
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
        let runtime = self.deps.runtime.snapshot();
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
