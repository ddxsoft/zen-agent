use std::{collections::HashMap, fmt, sync::Arc, time::Duration};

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
    ranking::{select_knowledge_candidates, KnowledgeCandidate, KnowledgeHitPolicy, SelectionMode},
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
        let mut jobs = BackendJobs::default();
        for backend in resolved {
            jobs.spawn(backend.descriptor.clone(), run_backend(backend));
        }
        self.finish_search(
            &request.query,
            configured.len(),
            jobs,
            started,
            SelectionMode::Manual,
        )
        .await
    }

    /// Prompt selection already ran against the pinned runtime. Recheck access
    /// without replacing any descriptor or expanding the selected backend set.
    pub(crate) async fn search_prompt(
        &self,
        query: KnowledgeQuery,
        selected: &[KnowledgeBackendDescriptor],
        score_threshold: Option<f64>,
    ) -> Result<KnowledgeCoordinatorResult, KnowledgeCoordinatorError> {
        let started = Instant::now();
        let enabled = self
            .registry
            .prompt_descriptors(&query.scope, query.deadline, Some(selected))
            .await
            .map_err(|_| registry_error())?;
        let has_required = selected.iter().any(|d| d.policy.required);
        let mut jobs = BackendJobs::default();
        for descriptor in selected {
            let active = enabled.contains(descriptor);
            let sub_query = backend_query(&query, descriptor, selected.len());
            let registry = self.registry.clone();
            let descriptor = descriptor.clone();
            jobs.spawn(descriptor.clone(), async move {
                let failed = |reason| failed_outcome(descriptor.clone(), reason, started.elapsed());
                if !active {
                    return failed(KnowledgeReasonCode::BackendNotFound);
                }
                let mut sub_query = match sub_query {
                    Ok(query) => query,
                    Err(error) => return failed(error.reason_code),
                };
                if has_required && !descriptor.policy.required {
                    // Leave the final tenth (at most 50 ms) for guarding and
                    // projecting required hits within the same upstream budget.
                    let remaining = (sub_query.deadline - time::OffsetDateTime::now_utc())
                        .max(time::Duration::ZERO);
                    sub_query.deadline -= (remaining / 10i32).min(time::Duration::milliseconds(50));
                }
                let deadline = sub_query.deadline;
                let remaining = (deadline - time::OffsetDateTime::now_utc())
                    .try_into()
                    .unwrap_or(Duration::ZERO);
                if remaining.is_zero() {
                    return failed(KnowledgeReasonCode::BackendTimeout);
                }
                let run = async {
                    // A non-yielding future can finish in the same poll that
                    // expires its timeout. Check this source before dispatch
                    // and at completion, independent of other backends.
                    let lookup = registry
                        .resolve_retriever(&sub_query.scope, &descriptor.backend_id)
                        .await;
                    if time::OffsetDateTime::now_utc() >= deadline {
                        return failed(KnowledgeReasonCode::BackendTimeout);
                    }
                    let retriever = match lookup {
                        Ok(KnowledgeRetrieverLookup::Found(retriever)) => retriever,
                        Ok(KnowledgeRetrieverLookup::NotFound { reason_code, .. }) => {
                            return failed(reason_code)
                        }
                        Err(_) => return failed(KnowledgeReasonCode::BackendFailed),
                    };
                    let outcome = run_backend(ResolvedBackend {
                        descriptor: descriptor.clone(),
                        retriever,
                        query: sub_query,
                    })
                    .await;
                    if time::OffsetDateTime::now_utc() >= deadline {
                        let mut timeout = failed(KnowledgeReasonCode::BackendTimeout);
                        timeout.backend_request_id = outcome.backend_request_id;
                        return timeout;
                    }
                    outcome
                };
                tokio::time::timeout(remaining, run)
                    .await
                    .unwrap_or_else(|_| failed(KnowledgeReasonCode::BackendTimeout))
            });
        }
        let result = self
            .finish_search(
                &query,
                enabled.len(),
                jobs,
                started,
                SelectionMode::Prompt { score_threshold },
            )
            .await?;
        // A zero match is an explicit backend response. Missing or wholly
        // denied evidence cannot satisfy a required source.
        for descriptor in selected.iter().filter(|d| d.policy.required) {
            let diagnostic = result
                .diagnostics
                .backend_diagnostics
                .iter()
                .find(|d| d.backend_id == descriptor.backend_id);
            if !diagnostic.is_some_and(|d| !is_backend_failure(d.state)) {
                let reason =
                    diagnostic.map_or(KnowledgeReasonCode::BackendFailed, |d| d.reason_code);
                let mut error = required_error(descriptor, reason);
                error.diagnostics = Some(result.diagnostics);
                return Err(error);
            }
        }
        Ok(result)
    }

    async fn finish_search(
        &self,
        query: &KnowledgeQuery,
        configured_count: usize,
        mut jobs: BackendJobs,
        started: Instant,
        mode: SelectionMode,
    ) -> Result<KnowledgeCoordinatorResult, KnowledgeCoordinatorError> {
        let remaining = (query.deadline - time::OffsetDateTime::now_utc())
            .try_into()
            .unwrap_or(Duration::ZERO);
        let deadline = Instant::now() + remaining;
        let mut outcomes = Vec::new();
        while !jobs.tasks.is_empty() {
            tokio::select! {
                biased;
                joined = jobs.tasks.join_next_with_id() => {
                    let Some(joined) = joined else { break };
                    let outcome = match joined {
                        Ok((id, outcome)) => {
                            jobs.pending.remove(&id);
                            outcome
                        }
                        Err(error) => {
                            let descriptor = jobs.pending.remove(&error.id()).ok_or_else(registry_error)?;
                            failed_outcome(descriptor, KnowledgeReasonCode::BackendFailed, started.elapsed())
                        }
                    };
                    let stop = outcome.descriptor.policy.required && is_backend_failure(outcome.state);
                    outcomes.push(outcome);
                    if stop {
                        break;
                    }
                }
                _ = tokio::time::sleep_until(deadline) => {
                    for descriptor in jobs.pending.into_values() {
                        outcomes.push(failed_outcome(descriptor, KnowledgeReasonCode::BackendTimeout, remaining));
                    }
                    break;
                }
            }
        }
        jobs.tasks.shutdown().await;
        let required_failure = outcomes
            .iter()
            .find(|outcome| outcome.descriptor.policy.required && is_backend_failure(outcome.state))
            .map(|outcome| required_error(&outcome.descriptor, outcome.reason_code));
        let result = fold_outcomes(
            configured_count,
            outcomes,
            self.hit_policy.as_ref(),
            query,
            started.elapsed(),
            mode,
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
            let sub_query = backend_query(query, &descriptor, backend_count)?;
            resolved.push(ResolvedBackend {
                descriptor,
                retriever,
                query: sub_query,
            });
        }
        Ok(resolved)
    }
}

#[derive(Default)]
struct BackendJobs {
    tasks: tokio::task::JoinSet<BackendOutcome>,
    pending: HashMap<tokio::task::Id, KnowledgeBackendDescriptor>,
}

impl BackendJobs {
    fn spawn(
        &mut self,
        descriptor: KnowledgeBackendDescriptor,
        work: impl std::future::Future<Output = BackendOutcome> + Send + 'static,
    ) {
        let id = self.tasks.spawn(work).id();
        self.pending.insert(id, descriptor);
    }
}

fn backend_query(
    query: &KnowledgeQuery,
    descriptor: &KnowledgeBackendDescriptor,
    backend_count: usize,
) -> Result<KnowledgeQuery, KnowledgeCoordinatorError> {
    let top_k = query
        .top_k
        .div_ceil(backend_count)
        .max(1)
        .min(descriptor.capabilities.max_top_k)
        .min(descriptor.capabilities.max_result_count);
    KnowledgeQuery::new(
        query.scope.clone(),
        query.text.clone(),
        vec![descriptor.backend_id.clone()],
        query.source_ids.clone(),
        query.metadata_filter.clone(),
        top_k,
        query.token_budget.div_ceil(backend_count).max(1),
        query.deadline,
    )
    .map_err(|_| KnowledgeCoordinatorError {
        diagnostics: None,
        kind: KnowledgeCoordinatorErrorKind::SelectionRejected,
        backend_id: Some(descriptor.backend_id.clone()),
        reason_code: KnowledgeReasonCode::BackendInvalidConfig,
    })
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
    mode: SelectionMode,
) -> KnowledgeCoordinatorResult {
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
    let selection =
        select_knowledge_candidates(candidates, policy, mode, query.top_k, query.token_budget);
    for diagnostic in &mut backend_diagnostics {
        diagnostic.selected_count = selection
            .selected_counts
            .get(&diagnostic.backend_id)
            .copied()
            .unwrap_or(0);
        if let Some(reason) = selection
            .unmet_required
            .get(&diagnostic.backend_id)
            .filter(|_| diagnostic.state == KnowledgeSearchState::Ready)
        {
            diagnostic.state = KnowledgeSearchState::Degraded;
            diagnostic.reason_code = *reason;
        } else if diagnostic.candidate_count > 0 && diagnostic.selected_count == 0 {
            let mut denied = selection
                .blocked
                .iter()
                .filter(|(id, _)| id == &diagnostic.backend_id);
            if let Some((_, reason)) = denied.next() {
                if denied.count() + 1 == diagnostic.candidate_count {
                    diagnostic.state = KnowledgeSearchState::Blocked;
                    diagnostic.reason_code = *reason;
                }
            }
        }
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
    let had_failure = degraded_backend_count > 0 || timeout_backend_count > 0;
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
