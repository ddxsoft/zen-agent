use std::{fmt, sync::Arc, time::Instant};

use serde::Serialize;
use zen_agent_domain::{
    KnowledgeBackendDescriptor, KnowledgeBackendId, KnowledgeQuery, KnowledgeReasonCode,
    KnowledgeSearchResult, KnowledgeSearchState,
};
use zen_agent_ports::{
    KnowledgeBackendRegistryPort, KnowledgeDescriptorLookup, KnowledgeRetrieverLookup,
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
    pub hits: Vec<zen_agent_domain::KnowledgeHit>,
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

impl KnowledgeCoordinator {
    pub fn new(
        registry: Arc<dyn KnowledgeBackendRegistryPort>,
        hit_policy: Arc<dyn KnowledgeHitPolicy>,
    ) -> Self {
        Self {
            registry,
            hit_policy,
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
            .map_err(|_| KnowledgeCoordinatorError {
                kind: KnowledgeCoordinatorErrorKind::RegistryUnavailable,
                backend_id: None,
                reason_code: KnowledgeReasonCode::BackendFailed,
            })?;
        let enabled = self
            .registry
            .resolve_workspace_descriptors(&request.query.scope)
            .await
            .map_err(|_| KnowledgeCoordinatorError {
                kind: KnowledgeCoordinatorErrorKind::RegistryUnavailable,
                backend_id: None,
                reason_code: KnowledgeReasonCode::BackendFailed,
            })?;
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

        let backend_count = selected.len();
        let per_backend_top_k = request.query.top_k.div_ceil(backend_count).max(1);
        let per_backend_token_budget = request.query.token_budget.div_ceil(backend_count).max(1);
        let mut candidates = Vec::new();
        let mut backend_diagnostics = Vec::new();
        let mut had_failure = false;

        for descriptor in selected {
            let backend_started = Instant::now();
            let top_k = per_backend_top_k
                .min(descriptor.capabilities.max_top_k)
                .min(descriptor.capabilities.max_result_count);
            let sub_query = KnowledgeQuery::new(
                request.query.scope.clone(),
                request.query.text.clone(),
                vec![descriptor.backend_id.clone()],
                request.query.source_ids.clone(),
                request.query.metadata_filter.clone(),
                top_k,
                per_backend_token_budget,
                request.query.deadline,
            )
            .map_err(|_| KnowledgeCoordinatorError {
                kind: KnowledgeCoordinatorErrorKind::SelectionRejected,
                backend_id: Some(descriptor.backend_id.clone()),
                reason_code: KnowledgeReasonCode::BackendInvalidConfig,
            })?;
            let retriever = match self
                .registry
                .resolve_retriever(&request.query.scope, &descriptor.backend_id)
                .await
            {
                Ok(KnowledgeRetrieverLookup::Found(retriever)) => retriever,
                _ => {
                    if descriptor.policy.required {
                        return Err(required_error(
                            &descriptor,
                            KnowledgeReasonCode::BackendNotFound,
                        ));
                    }
                    had_failure = true;
                    backend_diagnostics.push(failed_diagnostic(
                        &descriptor,
                        KnowledgeReasonCode::BackendNotFound,
                        backend_started.elapsed(),
                    ));
                    continue;
                }
            };
            let outcome = retriever.search(sub_query).await;
            match outcome {
                Ok(result) => {
                    let classification = validate_response(&descriptor, top_k, &result);
                    if let Err(reason_code) = classification {
                        if descriptor.policy.required {
                            return Err(required_error(&descriptor, reason_code));
                        }
                        had_failure = true;
                        backend_diagnostics.push(failed_diagnostic(
                            &descriptor,
                            reason_code,
                            backend_started.elapsed(),
                        ));
                        continue;
                    }
                    match result.diagnostics.state {
                        KnowledgeSearchState::Ready | KnowledgeSearchState::ZeroMatch => {
                            let count = result.hits.len();
                            candidates.extend(result.hits.into_iter().map(|hit| {
                                KnowledgeCandidate {
                                    descriptor: descriptor.clone(),
                                    hit,
                                }
                            }));
                            backend_diagnostics.push(KnowledgeBackendDiagnostic {
                                backend_id: descriptor.backend_id.clone(),
                                state: result.diagnostics.state,
                                reason_code: result.diagnostics.reason_code,
                                candidate_count: count,
                                selected_count: 0,
                                latency_bucket: KnowledgeLatencyBucket::from_duration(
                                    backend_started.elapsed(),
                                ),
                            });
                        }
                        state => {
                            let reason_code = result.diagnostics.reason_code;
                            if descriptor.policy.required {
                                return Err(required_error(&descriptor, reason_code));
                            }
                            had_failure = true;
                            backend_diagnostics.push(KnowledgeBackendDiagnostic {
                                backend_id: descriptor.backend_id.clone(),
                                state,
                                reason_code,
                                candidate_count: 0,
                                selected_count: 0,
                                latency_bucket: KnowledgeLatencyBucket::from_duration(
                                    backend_started.elapsed(),
                                ),
                            });
                        }
                    }
                }
                Err(error) => {
                    let reason_code = classify_error(&error);
                    if descriptor.policy.required {
                        return Err(required_error(&descriptor, reason_code));
                    }
                    had_failure = true;
                    backend_diagnostics.push(failed_diagnostic(
                        &descriptor,
                        reason_code,
                        backend_started.elapsed(),
                    ));
                }
            }
        }

        let selection = select_knowledge_candidates(
            candidates,
            self.hit_policy.as_ref(),
            request.query.deadline,
            request.query.top_k,
            request.query.token_budget,
        );
        for diagnostic in &mut backend_diagnostics {
            diagnostic.selected_count = selection
                .selected_counts
                .get(&diagnostic.backend_id)
                .copied()
                .unwrap_or(0);
        }
        backend_diagnostics.sort_by(|left, right| left.backend_id.cmp(&right.backend_id));
        let selected_backend_count = backend_diagnostics.len();
        let ready_backend_count = backend_diagnostics
            .iter()
            .filter(|item| item.state == KnowledgeSearchState::Ready)
            .count();
        let zero_match_backend_count = backend_diagnostics
            .iter()
            .filter(|item| item.state == KnowledgeSearchState::ZeroMatch)
            .count();
        let degraded_backend_count = backend_diagnostics
            .iter()
            .filter(|item| {
                matches!(
                    item.state,
                    KnowledgeSearchState::Degraded | KnowledgeSearchState::Blocked
                )
            })
            .count();
        let timeout_backend_count = backend_diagnostics
            .iter()
            .filter(|item| item.state == KnowledgeSearchState::Timeout)
            .count();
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
        Ok(KnowledgeCoordinatorResult {
            hits: selection.hits,
            diagnostics: KnowledgeAggregateDiagnostics {
                state,
                reason_code,
                configured_backend_count: configured.len(),
                selected_backend_count,
                ready_backend_count,
                zero_match_backend_count,
                degraded_backend_count,
                timeout_backend_count,
                candidate_count: selection.candidate_count,
                deduplicated_count: selection.deduplicated_count,
                selected_hit_count,
                citation_count: selected_hit_count,
                latency_bucket: KnowledgeLatencyBucket::from_duration(started.elapsed()),
                backend_diagnostics,
                truncated: selection.truncated,
            },
        })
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
                kind: KnowledgeCoordinatorErrorKind::SelectionRejected,
                backend_id: Some(backend_id.clone()),
                reason_code,
            });
        }
        selected.sort_by(|left, right| left.backend_id.cmp(&right.backend_id));
        Ok(selected)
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
    let text = format!("{error:#}").to_ascii_lowercase();
    if text.contains("timeout") || text.contains("timed out") {
        KnowledgeReasonCode::BackendTimeout
    } else if text.contains("limit") || text.contains("too large") {
        KnowledgeReasonCode::BackendResponseLimitExceeded
    } else {
        KnowledgeReasonCode::BackendFailed
    }
}

fn failed_diagnostic(
    descriptor: &KnowledgeBackendDescriptor,
    reason_code: KnowledgeReasonCode,
    elapsed: std::time::Duration,
) -> KnowledgeBackendDiagnostic {
    let state = if reason_code == KnowledgeReasonCode::BackendTimeout {
        KnowledgeSearchState::Timeout
    } else {
        KnowledgeSearchState::Degraded
    };
    KnowledgeBackendDiagnostic {
        backend_id: descriptor.backend_id.clone(),
        state,
        reason_code,
        candidate_count: 0,
        selected_count: 0,
        latency_bucket: KnowledgeLatencyBucket::from_duration(elapsed),
    }
}

fn required_error(
    descriptor: &KnowledgeBackendDescriptor,
    reason_code: KnowledgeReasonCode,
) -> KnowledgeCoordinatorError {
    KnowledgeCoordinatorError {
        kind: KnowledgeCoordinatorErrorKind::RequiredBackendFailed,
        backend_id: Some(descriptor.backend_id.clone()),
        reason_code,
    }
}
