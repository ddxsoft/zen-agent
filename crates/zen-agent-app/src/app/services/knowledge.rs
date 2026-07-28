use std::{collections::BTreeSet, fmt, sync::Arc};

use time::OffsetDateTime;
use zen_agent_domain::{
    KnowledgeBackendId, KnowledgeHit, KnowledgeMetadata, KnowledgePromptRetrievalPolicy,
    KnowledgeQuery, KnowledgeQueryText, KnowledgeReasonCode, KnowledgeRequestOrigin,
    KnowledgeRequestScope, KnowledgeRetrievalCompletedPayload, KnowledgeSourceId,
    PromptGuardSourceKind, PromptGuardVerdictOutcome, SessionId, WorkspaceId,
};
use zen_agent_ports::{KnowledgeBackendRegistryPort, PromptGuardPort, PromptGuardRequest};

use crate::{
    app::contracts::SessionRuntimeReader,
    knowledge::{
        project_guarded_knowledge_hits, KnowledgeAggregateDiagnostics, KnowledgeContextProjection,
        KnowledgeCoordinator, KnowledgeCoordinatorErrorKind, KnowledgeCoordinatorRequest,
    },
};

pub(crate) const PROMPT_KNOWLEDGE_TOP_K: usize = 8;
pub(crate) const PROMPT_KNOWLEDGE_TOKEN_BUDGET: usize = 1_024;
pub(crate) const PROMPT_KNOWLEDGE_RENDERED_BYTES: usize = 4_096;
pub(crate) const PROMPT_KNOWLEDGE_TIMEOUT_MILLIS: i64 = 500;

#[derive(Clone)]
pub(crate) struct KnowledgeServiceDeps {
    pub sessions: Arc<dyn SessionRuntimeReader>,
    pub registry: Arc<dyn KnowledgeBackendRegistryPort>,
    pub coordinator: Arc<KnowledgeCoordinator>,
    pub prompt_guard: Arc<dyn PromptGuardPort>,
    pub allowed_backend_ids: Arc<BTreeSet<KnowledgeBackendId>>,
}

#[derive(Clone)]
pub(crate) struct KnowledgeService {
    deps: KnowledgeServiceDeps,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KnowledgeServiceErrorKind {
    InvalidArgument,
    SessionNotFound,
    RegistryUnavailable,
    RequiredBackendUnavailable,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KnowledgeServiceError {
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
pub(crate) struct KnowledgeSearchResponse {
    pub hits: Vec<KnowledgeHit>,
    pub diagnostics: KnowledgeAggregateDiagnostics,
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
            selected_backend_ids,
            state: aggregate
                .map(|item| search_state_name(item.state).to_owned())
                .unwrap_or_else(|| "degraded".to_owned()),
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

    pub(crate) fn dependency_count(&self) -> usize {
        let _ = (
            &self.deps.sessions,
            &self.deps.registry,
            &self.deps.coordinator,
            &self.deps.prompt_guard,
            &self.deps.allowed_backend_ids,
        );
        5
    }

    pub(crate) async fn search(
        &self,
        request: KnowledgeSearchRequest,
    ) -> Result<KnowledgeSearchResponse, KnowledgeServiceError> {
        let scope = self
            .resolve_scope(&request.session_id, request.origin)
            .await?;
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
                service_error_with_reason(kind, error.backend_id, error.reason_code)
            })
    }

    pub(crate) async fn search_prompt_automatic(
        &self,
        session_id: SessionId,
        prompt_text: String,
    ) -> Result<KnowledgePromptOutcome, KnowledgeServiceError> {
        if prompt_text.trim().is_empty() {
            return Ok(KnowledgePromptOutcome::default());
        }
        let scope = self
            .resolve_scope(&session_id, KnowledgeRequestOrigin::Prompt)
            .await?;
        let descriptors = self
            .deps
            .registry
            .list_descriptors(&scope)
            .await
            .map_err(|_| service_error(KnowledgeServiceErrorKind::RegistryUnavailable))?;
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
        let selected_ids = selected
            .iter()
            .map(|descriptor| descriptor.backend_id.clone())
            .collect::<Vec<_>>();
        let response = match self
            .search(KnowledgeSearchRequest {
                session_id: session_id.clone(),
                query_text: prompt_text,
                backend_ids: selected_ids.clone(),
                source_ids: Vec::new(),
                metadata_filter: KnowledgeMetadata::empty(),
                top_k: PROMPT_KNOWLEDGE_TOP_K,
                token_budget: PROMPT_KNOWLEDGE_TOKEN_BUDGET,
                deadline: OffsetDateTime::now_utc()
                    + time::Duration::milliseconds(PROMPT_KNOWLEDGE_TIMEOUT_MILLIS),
                origin: KnowledgeRequestOrigin::Prompt,
            })
            .await
        {
            Ok(response) => response,
            Err(error) if error.kind == KnowledgeServiceErrorKind::RequiredBackendUnavailable => {
                return Ok(KnowledgePromptOutcome {
                    attempted: true,
                    selected_backend_ids: selected_ids,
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
                    failure_reason_code: Some(error.reason_code),
                    ..KnowledgePromptOutcome::default()
                });
            }
        };

        let mut guarded_hits = Vec::new();
        let mut blocked_backend_ids = BTreeSet::new();
        for hit in response.hits {
            let source_text = format!("{}\n{}", hit.citation.title.as_str(), hit.excerpt.as_str());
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
            if verdict
                .as_ref()
                .is_ok_and(|verdict| verdict.outcome == PromptGuardVerdictOutcome::Allow)
            {
                guarded_hits.push(hit);
            } else {
                blocked_backend_ids.insert(hit.citation.reference.backend_id);
            }
        }
        for descriptor in &selected {
            if descriptor.policy.required
                && blocked_backend_ids.contains(&descriptor.backend_id)
                && !guarded_hits
                    .iter()
                    .any(|hit| hit.citation.reference.backend_id == descriptor.backend_id)
            {
                return Ok(KnowledgePromptOutcome {
                    attempted: true,
                    selected_backend_ids: selected_ids,
                    diagnostics: Some(response.diagnostics),
                    required_blocker: Some(KnowledgeRequiredBlocker {
                        backend_id: Some(descriptor.backend_id.clone()),
                        reason_code: KnowledgeReasonCode::BackendTrustBlocked,
                    }),
                    ..KnowledgePromptOutcome::default()
                });
            }
        }
        let mut projection =
            project_guarded_knowledge_hits(&guarded_hits, PROMPT_KNOWLEDGE_RENDERED_BYTES);
        projection.guard_blocked_count = blocked_backend_ids.len();
        Ok(KnowledgePromptOutcome {
            attempted: true,
            selected_backend_ids: selected_ids,
            projection,
            diagnostics: Some(response.diagnostics),
            required_blocker: None,
            failure_reason_code: (!blocked_backend_ids.is_empty())
                .then_some(KnowledgeReasonCode::BackendTrustBlocked),
        })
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
