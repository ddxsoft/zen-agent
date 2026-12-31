use std::{collections::BTreeSet, fmt, sync::Arc, time::Duration};

use serde::Serialize;
use tokio::time::Instant;
use zen_agent_domain::{
    KnowledgeBackendDescriptor, KnowledgeBackendId, KnowledgeHit, KnowledgeQuery,
    KnowledgeReasonCode, KnowledgeSearchResult, KnowledgeSearchState,
};
use zen_agent_ports::{
    KnowledgeBackendRegistryPort, KnowledgeDescriptorLookup, KnowledgeRetrieverLookup,
    KnowledgeRetrieverPort,
};

use super::{
    diagnostics::{
        KnowledgeAggregateDiagnostics, KnowledgeBackendDiagnostic, KnowledgeLatencyBucket,
    },
    ranking::{select_knowledge_candidates, KnowledgeCandidate, KnowledgeHitPolicy},
};

#[derive(Debug, Clone)]
pub struct KnowledgeCoordinatorRequest {
    pub query: KnowledgeQuery,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct KnowledgeCoordinatorResult {
    pub hits: Vec<KnowledgeHit>,
    pub diagnostics: KnowledgeAggregateDiagnostics,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnowledgeCoordinatorErrorKind {
    RegistryUnavailable,
    SelectionRejected,
    RequiredBackendFailed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnowledgeCoordinatorError {
    pub diagnostics: Option<KnowledgeAggregateDiagnostics>,
    pub kind: KnowledgeCoordinatorErrorKind,
    pub backend_id: Option<KnowledgeBackendId>,
    pub reason_code: KnowledgeReasonCode,
}

impl fmt::Display for KnowledgeCoordinatorError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "knowledge coordinator {:?} backend={} reason={}",
            self.kind,
            self.backend_id
                .as_ref()
                .map_or("-", KnowledgeBackendId::as_str),
            self.reason_code.as_str()
        )
    }
}

impl std::error::Error for KnowledgeCoordinatorError {}

pub struct KnowledgeCoordinator {
    registry: Arc<dyn KnowledgeBackendRegistryPort>,
    hit_policy: Arc<dyn KnowledgeHitPolicy>,
}

struct ResolvedBackend {
    descriptor: KnowledgeBackendDescriptor,
    retriever: Arc<dyn KnowledgeRetrieverPort>,
    query: KnowledgeQuery,
}

struct BackendOutcome {
    backend_request_id: Option<String>,
    descriptor: KnowledgeBackendDescriptor,
    state: KnowledgeSearchState,
    reason_code: KnowledgeReasonCode,
    hits: Vec<KnowledgeHit>,
    candidate_count: usize,
    elapsed: Duration,
}

impl KnowledgeCoordinator {
    pub(crate) fn authorizes_tool_hit(
        &self,
        descriptor: &KnowledgeBackendDescriptor,
        hit: &KnowledgeHit,
    ) -> bool {
        matches!(
            self.hit_policy.evaluate(descriptor, hit),
            super::KnowledgeHitPolicyDecision::Allow { .. }
        )
    }

    pub(crate) fn authorizes_tool_reference(
        &self,
        descriptor: &KnowledgeBackendDescriptor,
        reference: &zen_agent_domain::KnowledgeReference,
    ) -> bool {
        matches!(
            self.hit_policy.authorize_reference(descriptor, reference),
            super::KnowledgeHitPolicyDecision::Allow { .. }
        )
    }

    pub fn new(
        registry: Arc<dyn KnowledgeBackendRegistryPort>,
        hit_policy: Arc<dyn KnowledgeHitPolicy>,
    ) -> Self {
        Self {
            registry,
            hit_policy,
        }
    }

    pub(crate) fn with_registry(&self, registry: Arc<dyn KnowledgeBackendRegistryPort>) -> Self {
        Self {
            registry,
            hit_policy: self.hit_policy.clone(),
        }
    }
    pub async fn search(
        &self,
        request: KnowledgeCoordinatorRequest,
    ) -> Result<KnowledgeCoordinatorResult, KnowledgeCoordinatorError> {
        let started = Instant::now();
        let configured = self
            .registry
            .list_descriptors(&request.query.scope)
            .await
            .map_err(|_| registry_error())?;
        let enabled = self
            .registry
            .resolve_workspace_descriptors(&request.query.scope)
            .await
            .map_err(|_| registry_error())?;
        let selected = self.select_descriptors(&request.query, enabled).await?;
        if selected.is_empty() {
            return Ok(KnowledgeCoordinatorResult {
                hits: Vec::new(),
                diagnostics: KnowledgeAggregateDiagnostics::empty(
                    configured.len(),
                    started.elapsed(),
                ),
            });
        }

        let resolved = self.resolve_backends(&request.query, selected).await?;
        let mut pending = resolved
            .iter()
            .map(|backend| backend.descriptor.backend_id.clone())
            .collect::<BTreeSet<_>>();
        let mut tasks = tokio::task::JoinSet::new();
        for backend in resolved {
            tasks.spawn(run_backend(backend));
        }

        let remaining = (request.query.deadline - time::OffsetDateTime::now_utc())
            .try_into()
            .unwrap_or(Duration::ZERO);
        let deadline = tokio::time::Instant::now() + remaining;
        let mut outcomes = Vec::new();
        let mut required_failure = None;
        while !tasks.is_empty() {
            tokio::select! {
                _ = tokio::time::sleep_until(deadline), if !pending.is_empty() => {
                    for backend_id in &pending {
                        if let Some(descriptor) = configured
                            .iter()
                            .find(|descriptor| &descriptor.backend_id == backend_id)
                        {
                            if descriptor.policy.required && required_failure.is_none() {
                                required_failure = Some(required_error(
                                    descriptor,
                                    KnowledgeReasonCode::BackendTimeout,
                                ));
                            }
                            outcomes.push(BackendOutcome {
                                backend_request_id: None,
                                descriptor: descriptor.clone(),
                                state: KnowledgeSearchState::Timeout,
                                reason_code: KnowledgeReasonCode::BackendTimeout,
                                hits: Vec::new(),
                                candidate_count: 0,
                                elapsed: remaining,
                            });
                        }
                    }
                    tasks.abort_all();
                    while tasks.join_next().await.is_some() {}
                    pending.clear();
                }
                joined = tasks.join_next() => {
                    let Some(joined) = joined else {
                        break;
                    };
                    if let Ok(outcome) = joined {
                        pending.remove(&outcome.descriptor.backend_id);
                        if outcome.descriptor.policy.required
                            && is_backend_failure(outcome.state)
                            && required_failure.is_none()
                        {
                            required_failure =
                                Some(required_error(&outcome.descriptor, outcome.reason_code));
                            tasks.abort_all();
                            while tasks.join_next().await.is_some() {}
                            pending.clear();
                        }
                        outcomes.push(outcome);
                    }
                }
            }
            if required_failure.is_some() {
                break;
            }
        }
        let result = fold_outcomes(
            configured.len(),
            outcomes,
            self.hit_policy.as_ref(),
            &request.query,
            started.elapsed(),
        );
        if let Some(mut error) = required_failure {
            error.diagnostics = Some(result.diagnostics);
            return Err(error);
        }
        Ok(result)
    }

    async fn select_descriptors(
        &self,
        query: &KnowledgeQuery,
        enabled: Vec<KnowledgeBackendDescriptor>,
    ) -> Result<Vec<KnowledgeBackendDescriptor>, KnowledgeCoordinatorError> {
        if query.backend_ids.is_empty() {
            return Ok(enabled);
        }
        let mut selected = Vec::with_capacity(query.backend_ids.len());
        for backend_id in &query.backend_ids {
            if let Some(descriptor) = enabled
                .iter()
                .find(|descriptor| &descriptor.backend_id == backend_id)
            {
                selected.push(descriptor.clone());
                continue;
            }
            let reason_code = match self
                .registry
                .inspect_descriptor(&query.scope, backend_id)
                .await
            {
                Ok(KnowledgeDescriptorLookup::Found(descriptor)) if !descriptor.policy.enabled => {
                    KnowledgeReasonCode::BackendDisabled
                }
                _ => KnowledgeReasonCode::BackendNotFound,
            };
            return Err(KnowledgeCoordinatorError {
                diagnostics: None,
                kind: KnowledgeCoordinatorErrorKind::SelectionRejected,
                backend_id: Some(backend_id.clone()),
                reason_code,
            });
        }
        selected.sort_by(|left, right| left.backend_id.cmp(&right.backend_id));
        Ok(selected)
    }

    async fn resolve_backends(
        &self,
        query: &KnowledgeQuery,
        selected: Vec<KnowledgeBackendDescriptor>,
    ) -> Result<Vec<ResolvedBackend>, KnowledgeCoordinatorError> {
        let backend_count = selected.len();
        let allocated_top_k = query.top_k.div_ceil(backend_count).max(1);
        let allocated_tokens = query.token_budget.div_ceil(backend_count).max(1);
        let mut resolved = Vec::with_capacity(backend_count);
        for descriptor in selected {
            let retriever = match self
                .registry
                .resolve_retriever(&query.scope, &descriptor.backend_id)
                .await
                .map_err(|_| registry_error())?
            {
                KnowledgeRetrieverLookup::Found(retriever) => retriever,
                KnowledgeRetrieverLookup::NotFound { reason_code, .. } => {
                    if descriptor.policy.required {
                        return Err(required_error(&descriptor, reason_code));
                    }
                    continue;
                }
            };
            let top_k = allocated_top_k
                .min(descriptor.capabilities.max_top_k)
                .min(descriptor.capabilities.max_result_count);
            let sub_query = KnowledgeQuery::new(
                query.scope.clone(),
                query.text.clone(),
                vec![descriptor.backend_id.clone()],
                query.source_ids.clone(),
                query.metadata_filter.clone(),
                top_k,
                allocated_tokens,
                query.deadline,
            )
            .map_err(|_| KnowledgeCoordinatorError {
                diagnostics: None,
                kind: KnowledgeCoordinatorErrorKind::SelectionRejected,
                backend_id: Some(descriptor.backend_id.clone()),
                reason_code: KnowledgeReasonCode::BackendInvalidConfig,
            })?;
            resolved.push(ResolvedBackend {
                descriptor,
                retriever,
                query: sub_query,
            });
        }
        Ok(resolved)
    }
}

async fn run_backend(backend: ResolvedBackend) -> BackendOutcome {
    let started = Instant::now();
    let descriptor = backend.descriptor;
    let top_k = backend.query.top_k;
    match backend.retriever.search(backend.query).await {
        Ok(result) => {
            if let Err(reason_code) = validate_response(&descriptor, top_k, &result) {
                return failed_outcome(descriptor, reason_code, started.elapsed());
            }
            let state = result.diagnostics.state;
            let reason_code = result.diagnostics.reason_code;
            let retain_hits = matches!(
                state,
                KnowledgeSearchState::Ready
                    | KnowledgeSearchState::ZeroMatch
                    | KnowledgeSearchState::Degraded
            );
            let candidate_count = if retain_hits { result.hits.len() } else { 0 };
            BackendOutcome {
                backend_request_id: result.diagnostics.backend_request_id,
                descriptor,
                state,
                reason_code,
                hits: if retain_hits { result.hits } else { Vec::new() },
                candidate_count,
                elapsed: started.elapsed(),
            }
        }
        Err(error) => {
            let mut outcome = failed_outcome(descriptor, classify_error(&error), started.elapsed());
            outcome.backend_request_id = error
                .downcast_ref::<zen_agent_domain::KnowledgeBackendFailure>()
                .and_then(|f| f.request_id.as_ref())
                .filter(|s| zen_agent_domain::KnowledgeBackendFailure::allowed_request_id(s))
                .cloned();
            outcome
        }
    }
}

fn fold_outcomes(
    configured_backend_count: usize,
    outcomes: Vec<BackendOutcome>,
    policy: &dyn KnowledgeHitPolicy,
    query: &KnowledgeQuery,
    elapsed: Duration,
) -> KnowledgeCoordinatorResult {
    let had_failure = outcomes
        .iter()
        .any(|outcome| is_backend_failure(outcome.state));
    let mut backend_diagnostics = outcomes
        .iter()
        .map(|outcome| KnowledgeBackendDiagnostic {
            adapter_kind: outcome.descriptor.adapter_kind.clone(),
            backend_request_id: outcome.backend_request_id.clone(),
            backend_id: outcome.descriptor.backend_id.clone(),
            state: outcome.state,
            reason_code: outcome.reason_code,
            candidate_count: outcome.candidate_count,
            selected_count: 0,
            latency_bucket: KnowledgeLatencyBucket::from_duration(outcome.elapsed),
        })
        .collect::<Vec<_>>();
    let candidates = outcomes
        .into_iter()
        .flat_map(|outcome| {
            let descriptor = outcome.descriptor;
            outcome.hits.into_iter().map(move |hit| KnowledgeCandidate {
                descriptor: descriptor.clone(),
                hit,
            })
        })
        .collect();
    let selection = select_knowledge_candidates(
        candidates,
        policy,
        query.deadline,
        query.top_k,
        query.token_budget,
    );
    for diagnostic in &mut backend_diagnostics {
        diagnostic.selected_count = selection
            .selected_counts
            .get(&diagnostic.backend_id)
            .copied()
            .unwrap_or(0);
    }
    backend_diagnostics.sort_by(|left, right| left.backend_id.cmp(&right.backend_id));
    let ready_backend_count = count_state(&backend_diagnostics, KnowledgeSearchState::Ready);
    let zero_match_backend_count =
        count_state(&backend_diagnostics, KnowledgeSearchState::ZeroMatch);
    let degraded_backend_count = backend_diagnostics
        .iter()
        .filter(|item| {
            matches!(
                item.state,
                KnowledgeSearchState::Degraded | KnowledgeSearchState::Blocked
            )
        })
        .count();
    let timeout_backend_count = count_state(&backend_diagnostics, KnowledgeSearchState::Timeout);
    let (state, reason_code) = if had_failure || !selection.blocked.is_empty() {
        (
            KnowledgeSearchState::Degraded,
            KnowledgeReasonCode::SearchDegraded,
        )
    } else if selection.hits.is_empty() {
        (
            KnowledgeSearchState::ZeroMatch,
            KnowledgeReasonCode::SearchZeroMatch,
        )
    } else {
        (
            KnowledgeSearchState::Ready,
            KnowledgeReasonCode::SearchReady,
        )
    };
    let selected_hit_count = selection.hits.len();
    KnowledgeCoordinatorResult {
        hits: selection.hits,
        diagnostics: KnowledgeAggregateDiagnostics {
            state,
            reason_code,
            configured_backend_count,
            selected_backend_count: backend_diagnostics.len(),
            ready_backend_count,
            zero_match_backend_count,
            degraded_backend_count,
            timeout_backend_count,
            candidate_count: selection.candidate_count,
            deduplicated_count: selection.deduplicated_count,
            selected_hit_count,
            citation_count: selected_hit_count,
            latency_bucket: KnowledgeLatencyBucket::from_duration(elapsed),
            backend_diagnostics,
            truncated: selection.truncated,
        },
    }
}

fn validate_response(
    descriptor: &KnowledgeBackendDescriptor,
    top_k: usize,
    result: &KnowledgeSearchResult,
) -> Result<(), KnowledgeReasonCode> {
    KnowledgeSearchResult::new(result.hits.clone(), result.diagnostics.clone())
        .map_err(|_| KnowledgeReasonCode::BackendResponseLimitExceeded)?;
    let exceeds_serialized_bytes = serde_json::to_vec(&result.hits)
        .map(|bytes| bytes.len() > descriptor.capabilities.max_result_bytes)
        .unwrap_or(true);
    if result.hits.len() > top_k
        || result.hits.len() > descriptor.capabilities.max_result_count
        || exceeds_serialized_bytes
        || result
            .hits
            .iter()
            .any(|hit| hit.citation.reference.backend_id != descriptor.backend_id)
    {
        return Err(KnowledgeReasonCode::BackendResponseLimitExceeded);
    }
    Ok(())
}

fn classify_error(error: &anyhow::Error) -> KnowledgeReasonCode {
    if let Some(failure) = error.downcast_ref::<zen_agent_domain::KnowledgeBackendFailure>() {
        return failure.reason_code();
    }
    let text = format!("{error:#}").to_ascii_lowercase();
    if text.contains("timeout") || text.contains("timed out") {
        KnowledgeReasonCode::BackendTimeout
    } else if text.contains("limit") || text.contains("too large") {
        KnowledgeReasonCode::BackendResponseLimitExceeded
    } else {
        KnowledgeReasonCode::BackendFailed
    }
}

fn failed_outcome(
    descriptor: KnowledgeBackendDescriptor,
    reason_code: KnowledgeReasonCode,
    elapsed: Duration,
) -> BackendOutcome {
    BackendOutcome {
        backend_request_id: None,
        descriptor,
        state: if reason_code == KnowledgeReasonCode::BackendTimeout {
            KnowledgeSearchState::Timeout
        } else {
            KnowledgeSearchState::Degraded
        },
        reason_code,
        hits: Vec::new(),
        candidate_count: 0,
        elapsed,
    }
}

fn is_backend_failure(state: KnowledgeSearchState) -> bool {
    matches!(
        state,
        KnowledgeSearchState::Degraded
            | KnowledgeSearchState::Blocked
            | KnowledgeSearchState::Timeout
    )
}

fn count_state(diagnostics: &[KnowledgeBackendDiagnostic], state: KnowledgeSearchState) -> usize {
    diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.state == state)
        .count()
}

fn registry_error() -> KnowledgeCoordinatorError {
    KnowledgeCoordinatorError {
        diagnostics: None,
        kind: KnowledgeCoordinatorErrorKind::RegistryUnavailable,
        backend_id: None,
        reason_code: KnowledgeReasonCode::BackendFailed,
    }
}

fn required_error(
    descriptor: &KnowledgeBackendDescriptor,
    reason_code: KnowledgeReasonCode,
) -> KnowledgeCoordinatorError {
    KnowledgeCoordinatorError {
        diagnostics: None,
        kind: KnowledgeCoordinatorErrorKind::RequiredBackendFailed,
        backend_id: Some(descriptor.backend_id.clone()),
        reason_code,
    }
}
