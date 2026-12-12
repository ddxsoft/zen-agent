#[allow(unused_imports)]
use super::*;
use zen_agent_proto::control::{
    CancelSubagentReply, CancelSubagentRequest, ListSubagentsReply, ListSubagentsRequest,
    SubagentSnapshot,
};

fn require_personal_subagent_operator<T>(
    grpc: &ControlPlaneGrpc, request: &tonic::Request<T>,
) -> Result<zen_agent_app::TrustedIngressContext, tonic::Status> {
    if grpc.team_ingress.team_enforced() {
        return Err(tonic::Status::not_found("subagent.not_found_or_forbidden"));
    }
    zen_agent_app::TrustedIngressContext::local_loopback_control_plane(
        grpc.control_plane_listener, request.remote_addr(),
    ).map_err(|_| tonic::Status::permission_denied("subagent.not_found_or_forbidden"))
}

fn subagent_resource_id(value: &str) -> Result<uuid::Uuid, tonic::Status> {
    uuid::Uuid::parse_str(value)
        .map_err(|_| tonic::Status::not_found("subagent.not_found_or_forbidden"))
}

fn subagent_state(state: zen_agent_domain::SubagentState) -> Result<String, tonic::Status> {
    serde_json::to_value(state).map_err(|err| internal_error(err.into()))?
        .as_str().map(str::to_owned)
        .ok_or_else(|| tonic::Status::internal("subagent.invalid_state"))
}

#[tonic::async_trait]
impl KnowledgeControl for ControlPlaneGrpc {
    async fn record_knowledge_feedback(
        &self,
        request: tonic::Request<zen_agent_proto::control::RecordKnowledgeFeedbackRequest>,
    ) -> Result<
        tonic::Response<zen_agent_proto::control::RecordKnowledgeFeedbackReply>,
        tonic::Status,
    > {
        crate::knowledge_feedback_rpc::record(&self.app, self.control_plane_listener, request).await
    }
    async fn get_knowledge_usage(
        &self,
        request: tonic::Request<zen_agent_proto::control::GetKnowledgeUsageRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::GetKnowledgeUsageReply>, tonic::Status>
    {
        crate::knowledge_feedback_rpc::usage(&self.app, self.control_plane_listener, request).await
    }
    async fn list_knowledge_backends(
        &self,
        _request: tonic::Request<ListKnowledgeBackendsRequest>,
    ) -> Result<tonic::Response<ListKnowledgeBackendsReply>, tonic::Status> {
        let snapshot = self
            .app
            .list_knowledge_backends_for_operator()
            .await
            .map_err(map_knowledge_service_error)?;
        Ok(tonic::Response::new(ListKnowledgeBackendsReply {
            backends: snapshot
                .backends
                .into_iter()
                .map(map_knowledge_backend_snapshot)
                .collect(),
            sources: snapshot
                .sources
                .into_iter()
                .map(map_knowledge_source_snapshot)
                .collect(),
            invalid_sources: snapshot
                .invalid_sources
                .into_iter()
                .map(map_knowledge_source_snapshot)
                .collect(),
            validation_errors: snapshot
                .validation_errors
                .into_iter()
                .map(|error| KnowledgeValidationSnapshot {
                    backend_id: error.backend_id.map(|id| id.as_str().to_owned()),
                    reason_code: error.reason_code.as_str().to_owned(),
                    message: error.message.as_str().to_owned(),
                })
                .collect(),
        }))
    }

    async fn inspect_knowledge_backend(
        &self,
        request: tonic::Request<InspectKnowledgeBackendRequest>,
    ) -> Result<tonic::Response<InspectKnowledgeBackendReply>, tonic::Status> {
        let snapshot = self
            .app
            .inspect_knowledge_backend_for_operator(request.into_inner().backend_id)
            .await
            .map_err(map_knowledge_service_error)?;
        Ok(tonic::Response::new(InspectKnowledgeBackendReply {
            backend: Some(map_knowledge_backend_snapshot(snapshot)),
        }))
    }

    async fn check_knowledge_backend(
        &self,
        request: tonic::Request<CheckKnowledgeBackendRequest>,
    ) -> Result<tonic::Response<CheckKnowledgeBackendReply>, tonic::Status> {
        let snapshot = self
            .app
            .check_knowledge_backend_for_operator(request.into_inner().backend_id)
            .await
            .map_err(map_knowledge_service_error)?;
        Ok(tonic::Response::new(CheckKnowledgeBackendReply {
            evidence: Some(map_knowledge_check_evidence(snapshot.evidence)),
        }))
    }

    async fn search_knowledge(
        &self,
        request: tonic::Request<SearchKnowledgeRequest>,
    ) -> Result<tonic::Response<SearchKnowledgeReply>, tonic::Status> {
        let request = request.into_inner();
        let backend_ids = request
            .backend_ids
            .into_iter()
            .map(zen_agent_domain::KnowledgeBackendId::new)
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_| tonic::Status::invalid_argument("knowledge.backend.invalid_config"))?;
        let source_ids = request
            .source_ids
            .into_iter()
            .map(zen_agent_domain::KnowledgeSourceId::new)
            .collect::<std::result::Result<Vec<_>, _>>()
            .map_err(|_| tonic::Status::invalid_argument("knowledge.backend.invalid_config"))?;
        let metadata_filter =
            zen_agent_domain::KnowledgeMetadata::try_from_iter(request.metadata_filter)
                .map_err(|_| tonic::Status::invalid_argument("knowledge.backend.invalid_config"))?;
        let timeout_ms = if request.timeout_ms == 0 {
            500
        } else {
            request.timeout_ms
        };
        if timeout_ms > 30_000 {
            return Err(tonic::Status::invalid_argument(
                "knowledge.backend.invalid_config",
            ));
        }
        let snapshot = self
            .app
            .search_knowledge_for_operator(zen_agent_app::KnowledgeOperatorSearchRequest {
                query_text: request.query_text,
                backend_ids,
                source_ids,
                metadata_filter,
                top_k: if request.top_k == 0 {
                    8
                } else {
                    request.top_k as usize
                },
                token_budget: if request.token_budget == 0 {
                    1_024
                } else {
                    request.token_budget as usize
                },
                deadline: OffsetDateTime::now_utc()
                    + time::Duration::milliseconds(timeout_ms as i64),
            })
            .await
            .map_err(map_knowledge_service_error)?;
        Ok(tonic::Response::new(SearchKnowledgeReply {
            hits: snapshot
                .hits
                .into_iter()
                .map(map_knowledge_hit_snapshot)
                .collect(),
            diagnostics: Some(map_knowledge_search_diagnostics(snapshot.diagnostics)),
        }))
    }
}

pub(super) fn map_knowledge_service_error(
    error: zen_agent_app::KnowledgeServiceError,
) -> tonic::Status {
    let message = error.reason_code.as_str();
    match error.kind {
        zen_agent_app::KnowledgeServiceErrorKind::InvalidArgument => {
            tonic::Status::invalid_argument(message)
        }
        zen_agent_app::KnowledgeServiceErrorKind::NotFound
        | zen_agent_app::KnowledgeServiceErrorKind::SessionNotFound => {
            tonic::Status::not_found(message)
        }
        zen_agent_app::KnowledgeServiceErrorKind::RequiredBackendUnavailable
        | zen_agent_app::KnowledgeServiceErrorKind::CheckUnavailable => {
            tonic::Status::unavailable(message)
        }
        zen_agent_app::KnowledgeServiceErrorKind::Cancelled => tonic::Status::cancelled(message),
        zen_agent_app::KnowledgeServiceErrorKind::RegistryUnavailable
        | zen_agent_app::KnowledgeServiceErrorKind::PersistenceUnavailable => {
            tonic::Status::internal("knowledge.backend.failed")
        }
    }
}

pub(super) fn map_knowledge_backend_snapshot(
    snapshot: zen_agent_app::KnowledgeBackendOperatorSnapshot,
) -> KnowledgeBackendSnapshot {
    let capabilities = snapshot.descriptor.capabilities;
    KnowledgeBackendSnapshot {
        backend_id: snapshot.backend_id.as_str().to_owned(),
        display_name: snapshot.descriptor.display_name,
        adapter_kind: snapshot.descriptor.adapter_kind,
        policy: Some(KnowledgeBackendPolicySnapshot {
            enabled: snapshot.descriptor.policy.enabled,
            required: snapshot.descriptor.policy.required,
            prompt_retrieval: match snapshot.descriptor.policy.prompt_retrieval {
                zen_agent_domain::KnowledgePromptRetrievalPolicy::Disabled => "disabled",
                zen_agent_domain::KnowledgePromptRetrievalPolicy::Automatic => "automatic",
            }
            .to_owned(),
        }),
        source_scope: match snapshot.descriptor.source_scope {
            zen_agent_domain::KnowledgeBackendSourceScope::Profile => "profile",
            zen_agent_domain::KnowledgeBackendSourceScope::Workspace => "workspace",
        }
        .to_owned(),
        location_label: snapshot.descriptor.location_label,
        allow_network: snapshot.descriptor.access_policy.allow_network,
        allow_local_process: snapshot.descriptor.access_policy.allow_local_process,
        capabilities: Some(KnowledgeBackendCapabilitiesSnapshot {
            keyword: capabilities.keyword,
            vector: capabilities.vector,
            hybrid: capabilities.hybrid,
            metadata_filter: capabilities.metadata_filter,
            fetch: capabilities.fetch,
            freshness: capabilities.freshness,
            citations: capabilities.citations,
            max_query_bytes: knowledge_u32(capabilities.max_query_bytes),
            max_top_k: knowledge_u32(capabilities.max_top_k),
            max_result_count: knowledge_u32(capabilities.max_result_count),
            max_result_bytes: knowledge_u32(capabilities.max_result_bytes),
        }),
        source: snapshot.source.map(map_knowledge_source_snapshot),
        latest_check: snapshot.latest_check.map(map_knowledge_check_evidence),
    }
}

pub(super) fn map_knowledge_source_snapshot(
    source: zen_agent_app::KnowledgeOperatorSourceInput,
) -> KnowledgeConfigSourceSnapshot {
    KnowledgeConfigSourceSnapshot {
        backend_id: source.backend_id.map(|id| id.as_str().to_owned()),
        source_scope: match source.source_scope {
            zen_agent_domain::KnowledgeBackendSourceScope::Profile => "profile",
            zen_agent_domain::KnowledgeBackendSourceScope::Workspace => "workspace",
        }
        .to_owned(),
        source_label: source.source_label,
        state: source.state,
        final_source: source.final_source,
        shadowed_sources: source.shadowed_sources,
        enabled: source.enabled,
        required: source.required,
        prompt_retrieval: source.prompt_retrieval.map(|policy| {
            match policy {
                zen_agent_domain::KnowledgePromptRetrievalPolicy::Disabled => "disabled",
                zen_agent_domain::KnowledgePromptRetrievalPolicy::Automatic => "automatic",
            }
            .to_owned()
        }),
        reason_code: source.reason_code.as_str().to_owned(),
    }
}

pub(super) fn map_knowledge_check_evidence(
    evidence: zen_agent_ports::KnowledgeCheckEvidence,
) -> KnowledgeCheckEvidenceSnapshot {
    KnowledgeCheckEvidenceSnapshot {
        backend_id: evidence.backend_id.as_str().to_owned(),
        state: match evidence.state {
            zen_agent_ports::KnowledgeCheckState::Ready => {
                KnowledgeCheckStateValue::KnowledgeCheckStateReady
            }
            zen_agent_ports::KnowledgeCheckState::Degraded => {
                KnowledgeCheckStateValue::KnowledgeCheckStateDegraded
            }
            zen_agent_ports::KnowledgeCheckState::Blocked => {
                KnowledgeCheckStateValue::KnowledgeCheckStateBlocked
            }
        } as i32,
        reason_code: evidence.reason_code.as_str().to_owned(),
        inspected_count: evidence.inspected_count,
        readable_count: evidence.readable_count,
        failure_count: evidence.failure_count,
        latency_bucket: match evidence.latency_bucket {
            zen_agent_ports::KnowledgeCheckLatencyBucket::Under10Ms => "under_10_ms",
            zen_agent_ports::KnowledgeCheckLatencyBucket::Under50Ms => "under_50_ms",
            zen_agent_ports::KnowledgeCheckLatencyBucket::Under200Ms => "under_200_ms",
            zen_agent_ports::KnowledgeCheckLatencyBucket::UnderOneSecond => "under_one_second",
            zen_agent_ports::KnowledgeCheckLatencyBucket::AtLeastOneSecond => "at_least_one_second",
        }
        .to_owned(),
        checked_at: evidence
            .checked_at
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_else(|_| "unknown".to_owned()),
    }
}

pub(super) fn map_knowledge_hit_snapshot(
    hit: zen_agent_domain::KnowledgeHit,
) -> KnowledgeHitSnapshot {
    KnowledgeHitSnapshot {
        citation: Some(KnowledgeCitationSnapshot {
            reference: Some(KnowledgeReferenceSnapshot {
                backend_id: hit.citation.reference.backend_id.as_str().to_owned(),
                source_id: hit.citation.reference.source_id.as_str().to_owned(),
                document_id: hit.citation.reference.document_id.as_str().to_owned(),
                chunk_id: hit
                    .citation
                    .reference
                    .chunk_id
                    .map(|value| value.as_str().to_owned()),
                uri: hit
                    .citation
                    .reference
                    .uri
                    .map(|value| value.as_str().to_owned()),
                content_digest: hit
                    .citation
                    .reference
                    .content_digest
                    .map(|value| value.as_str().to_owned()),
            }),
            title: hit.citation.title.as_str().to_owned(),
        }),
        excerpt: hit.excerpt.as_str().to_owned(),
        backend_rank: hit.relevance.backend_rank,
        score_millis: hit.relevance.score_millis.map(u32::from),
        updated_at: hit.freshness.updated_at.and_then(|value| {
            value
                .format(&time::format_description::well_known::Rfc3339)
                .ok()
        }),
        metadata: hit.metadata.as_map().clone().into_iter().collect(),
    }
}

pub(super) fn map_knowledge_search_diagnostics(
    diagnostics: zen_agent_app::KnowledgeAggregateDiagnostics,
) -> KnowledgeSearchDiagnosticsSnapshot {
    KnowledgeSearchDiagnosticsSnapshot {
        state: knowledge_search_state(diagnostics.state).to_owned(),
        reason_code: diagnostics.reason_code.as_str().to_owned(),
        configured_backend_count: knowledge_u32(diagnostics.configured_backend_count),
        selected_backend_count: knowledge_u32(diagnostics.selected_backend_count),
        ready_backend_count: knowledge_u32(diagnostics.ready_backend_count),
        zero_match_backend_count: knowledge_u32(diagnostics.zero_match_backend_count),
        degraded_backend_count: knowledge_u32(diagnostics.degraded_backend_count),
        timeout_backend_count: knowledge_u32(diagnostics.timeout_backend_count),
        candidate_count: knowledge_u32(diagnostics.candidate_count),
        deduplicated_count: knowledge_u32(diagnostics.deduplicated_count),
        selected_hit_count: knowledge_u32(diagnostics.selected_hit_count),
        citation_count: knowledge_u32(diagnostics.citation_count),
        latency_bucket: knowledge_latency_bucket(diagnostics.latency_bucket).to_owned(),
        backend_diagnostics: diagnostics
            .backend_diagnostics
            .into_iter()
            .map(|item| KnowledgeBackendDiagnosticSnapshot {
                backend_id: item.backend_id.as_str().to_owned(),
                state: knowledge_search_state(item.state).to_owned(),
                reason_code: item.reason_code.as_str().to_owned(),
                candidate_count: knowledge_u32(item.candidate_count),
                selected_count: knowledge_u32(item.selected_count),
                latency_bucket: knowledge_latency_bucket(item.latency_bucket).to_owned(),
            })
            .collect(),
        truncated: diagnostics.truncated,
    }
}

pub(super) fn knowledge_search_state(
    state: zen_agent_domain::KnowledgeSearchState,
) -> &'static str {
    match state {
        zen_agent_domain::KnowledgeSearchState::Ready => "ready",
        zen_agent_domain::KnowledgeSearchState::ZeroMatch => "zero_match",
        zen_agent_domain::KnowledgeSearchState::Degraded => "degraded",
        zen_agent_domain::KnowledgeSearchState::Blocked => "blocked",
        zen_agent_domain::KnowledgeSearchState::Timeout => "timeout",
    }
}

pub(super) fn knowledge_latency_bucket(
    bucket: zen_agent_app::KnowledgeLatencyBucket,
) -> &'static str {
    match bucket {
        zen_agent_app::KnowledgeLatencyBucket::Under10Ms => "under_10_ms",
        zen_agent_app::KnowledgeLatencyBucket::Under50Ms => "under_50_ms",
        zen_agent_app::KnowledgeLatencyBucket::Under200Ms => "under_200_ms",
        zen_agent_app::KnowledgeLatencyBucket::UnderOneSecond => "under_one_second",
        zen_agent_app::KnowledgeLatencyBucket::AtLeastOneSecond => "at_least_one_second",
    }
}

pub(super) fn knowledge_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

#[tonic::async_trait]
impl TaskControl for ControlPlaneGrpc {
    async fn list_subagents(
        &self, request: tonic::Request<ListSubagentsRequest>,
    ) -> Result<tonic::Response<ListSubagentsReply>, tonic::Status> {
        require_personal_subagent_operator(self, &request)?;
        let request = request.into_inner();
        let found = self.app.list_subagents(
            zen_agent_domain::UserId::local_single_user(),
            zen_agent_domain::SessionId(subagent_resource_id(&request.session_id)?),
            zen_agent_domain::TaskId(subagent_resource_id(&request.task_id)?),
        ).await.map_err(map_task_control_error)?;
        let children = found.children.into_iter().map(|child| {
            Ok(SubagentSnapshot {
                child_id: child.child_id.0.to_string(), state: subagent_state(child.state)?,
                reason_code: child.reason_code, result_available: child.result_available,
            })
        }).collect::<Result<Vec<_>, tonic::Status>>()?;
        Ok(tonic::Response::new(ListSubagentsReply {
            children, used_slots: found.used_slots, max_children: self.subagents.max_children,
            next_cursor: found.next_cursor,
        }))
    }

    async fn cancel_subagent(
        &self, request: tonic::Request<CancelSubagentRequest>,
    ) -> Result<tonic::Response<CancelSubagentReply>, tonic::Status> {
        require_personal_subagent_operator(self, &request)?;
        let request = request.into_inner();
        let state = self.app.cancel_subagent(
            zen_agent_domain::UserId::local_single_user(),
            zen_agent_domain::SessionId(subagent_resource_id(&request.session_id)?),
            zen_agent_domain::TaskId(subagent_resource_id(&request.task_id)?),
            zen_agent_domain::TaskId(subagent_resource_id(&request.child_id)?),
        ).await.map_err(map_task_control_error)?;
        Ok(tonic::Response::new(CancelSubagentReply { state: subagent_state(state)? }))
    }
    type WatchTaskEventsStream =
        Pin<Box<dyn Stream<Item = Result<WatchTaskEventsReply, tonic::Status>> + Send>>;

    async fn list_tasks(
        &self,
        request: tonic::Request<ListTasksRequest>,
    ) -> Result<tonic::Response<ListTasksReply>, tonic::Status> {
        let tasks = if let Some(actor) = self.resource_actor(&request)? {
            let records = self
                .team_resources()
                .list_tasks(&actor, 100)
                .await
                .map_err(team_resource_error)?;
            let mut snapshots = Vec::with_capacity(records.len());
            for record in records {
                if let Some(snapshot) = self
                    .app
                    .task()
                    .get_task(record.task_id.0.to_string())
                    .await
                    .map_err(team_resource_error)?
                {
                    snapshots.push(snapshot);
                }
            }
            snapshots
        } else {
            self.app
                .task()
                .list_tasks()
                .await
                .map_err(map_app_service_error)?
        };

        Ok(tonic::Response::new(ListTasksReply {
            tasks: tasks.into_iter().map(map_task_snapshot).collect(),
        }))
    }

    async fn get_task(
        &self,
        request: tonic::Request<GetTaskRequest>,
    ) -> Result<tonic::Response<GetTaskReply>, tonic::Status> {
        if let Some(actor) = self.resource_actor(&request)? {
            let id = zen_agent_domain::TaskId(
                uuid::Uuid::parse_str(&request.get_ref().task_id)
                    .map_err(|_| tonic::Status::not_found("resource not found"))?,
            );
            self.team_resources()
                .get_task(&actor, &id)
                .await
                .map_err(team_resource_error)?
                .ok_or_else(|| tonic::Status::not_found("resource not found"))?;
        }
        let task = self
            .app
            .task()
            .get_task(request.into_inner().task_id)
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(GetTaskReply {
            task: task.map(map_task_snapshot),
        }))
    }

    async fn cancel_task(
        &self,
        request: tonic::Request<CancelTaskRequest>,
    ) -> Result<tonic::Response<CancelTaskReply>, tonic::Status> {
        let actor = self.resource_actor(&request)?;
        let request = request.into_inner();
        let task = if let Some(actor) = actor {
            let id = zen_agent_domain::TaskId(
                uuid::Uuid::parse_str(&request.task_id)
                    .map_err(|_| tonic::Status::not_found("resource not found"))?,
            );
            self.team_resources()
                .cancel_task(&actor, &self.app, &id, &request.note)
                .await
                .map_err(team_resource_error)?
        } else {
            self.app
                .task()
                .cancel_task(request.task_id, request.note)
                .await
                .map_err(map_task_control_error)?
        };

        Ok(tonic::Response::new(CancelTaskReply {
            task: Some(map_task_snapshot(task)),
        }))
    }

    async fn list_task_graphs(
        &self,
        request: tonic::Request<ListTaskGraphsRequest>,
    ) -> Result<tonic::Response<ListTaskGraphsReply>, tonic::Status> {
        let limit = request.into_inner().limit as usize;
        let graphs = self
            .app
            .task()
            .list_task_graph_diagnostics(limit)
            .await
            .map_err(map_task_control_error)?;

        Ok(tonic::Response::new(ListTaskGraphsReply {
            graphs: graphs
                .into_iter()
                .map(map_task_graph_diagnostics_snapshot)
                .collect(),
        }))
    }

    async fn get_task_graph(
        &self,
        request: tonic::Request<GetTaskGraphRequest>,
    ) -> Result<tonic::Response<GetTaskGraphReply>, tonic::Status> {
        let graph = self
            .app
            .task()
            .inspect_task_graph_diagnostics(request.into_inner().task_id)
            .await
            .map_err(map_task_control_error)?;

        Ok(tonic::Response::new(GetTaskGraphReply {
            graph: Some(map_task_graph_diagnostics_snapshot(graph)),
        }))
    }

    async fn create_delegated_task_plan(
        &self,
        request: tonic::Request<CreateDelegatedTaskPlanRequest>,
    ) -> Result<tonic::Response<CreateDelegatedTaskPlanReply>, tonic::Status> {
        let request = request.into_inner();
        let plan = self
            .app
            .task()
            .create_delegated_task_plan(
                request.parent_task_id,
                request.goal,
                request.requested_toolsets,
                request.requested_sandbox_capabilities,
                request.requested_budget_cap_units,
                request.requested_approval_posture,
                request.operator_reason,
            )
            .await
            .map_err(map_task_control_error)?;

        Ok(tonic::Response::new(CreateDelegatedTaskPlanReply {
            plan: Some(map_delegated_task_plan_snapshot(plan)),
        }))
    }

    async fn review_delegated_task_plan(
        &self,
        request: tonic::Request<ReviewDelegatedTaskPlanRequest>,
    ) -> Result<tonic::Response<ReviewDelegatedTaskPlanReply>, tonic::Status> {
        use zen_agent_domain::{DelegatedTaskPlanDecision, DelegatedTaskPlanId, SubagentPreset, UserId};
        use zen_agent_ports::{ReviewDelegatedPlan, TaskDelegationPlanStorePort};

        let peer = request.remote_addr();
        let request = request.into_inner();
        let decision = request.decision.to_ascii_uppercase();
        let parsed = uuid::Uuid::parse_str(&request.plan_id)
            .map(DelegatedTaskPlanId)
            .map_err(|_| tonic::Status::invalid_argument("invalid delegated plan ID"))?;
        let record = self.provider_profiles.get_delegated_task_plan(&parsed).await
            .map_err(map_task_control_error)?;
        if let Some(plan) = record.filter(|plan| matches!(plan.scope.preset, SubagentPreset::Readonly | SubagentPreset::WebResearch)) {
            if self.team_ingress.team_enforced() || !self.subagents.enabled
                || (plan.scope.preset == SubagentPreset::WebResearch && !self.subagents.research_enabled) {
                return Err(tonic::Status::not_found("subagent.not_found_or_forbidden"));
            }
            zen_agent_app::TrustedIngressContext::local_loopback_control_plane(self.control_plane_listener, peer)
                .map_err(|_| tonic::Status::permission_denied("subagent.not_found_or_forbidden"))?;
            let decision = match decision.as_str() {
                "APPROVED" | "APPROVE" => DelegatedTaskPlanDecision::Approve,
                "REJECTED" | "REJECT" => DelegatedTaskPlanDecision::Reject,
                _ => return Err(tonic::Status::invalid_argument("unsupported plan review decision")),
            };
            let reviewed = self.app.review_subagent_plan(ReviewDelegatedPlan {
                plan_id: parsed,
                session_id: plan.scope.session_id,
                owner_id: UserId::local_single_user().0,
                decision,
                review_reason: request.operator_reason,
                now: time::OffsetDateTime::now_utc(),
            }).await.map_err(map_task_control_error)?;
            return Ok(tonic::Response::new(ReviewDelegatedTaskPlanReply {
                plan: Some(map_delegated_task_plan_snapshot(reviewed)),
            }));
        }
        let plan = match decision.as_str() {
            "APPROVED" | "APPROVE" => {
                self.app
                    .task()
                    .approve_delegated_task_plan(request.plan_id, request.operator_reason)
                    .await
            }
            "REJECTED" | "REJECT" => {
                self.app
                    .task()
                    .reject_delegated_task_plan(request.plan_id, request.operator_reason)
                    .await
            }
            _ => {
                return Err(tonic::Status::invalid_argument(
                    "unsupported plan review decision",
                ));
            }
        }
        .map_err(map_task_control_error)?;

        Ok(tonic::Response::new(ReviewDelegatedTaskPlanReply {
            plan: Some(map_delegated_task_plan_snapshot(plan)),
        }))
    }

    async fn cancel_child_task(
        &self,
        request: tonic::Request<CancelChildTaskRequest>,
    ) -> Result<tonic::Response<CancelChildTaskReply>, tonic::Status> {
        let ingress = require_personal_subagent_operator(self, &request).ok();
        let request = request.into_inner();
        let graph = self.app.task().cancel_child_task_with_local_operator(
            request.child_task_id, request.note, ingress.as_ref(),
        )
            .await
            .map_err(map_task_control_error)?;

        Ok(tonic::Response::new(CancelChildTaskReply {
            graph: Some(map_task_graph_diagnostics_snapshot(graph)),
        }))
    }

    async fn cancel_task_graph(
        &self,
        request: tonic::Request<CancelTaskGraphRequest>,
    ) -> Result<tonic::Response<CancelTaskGraphReply>, tonic::Status> {
        let ingress = require_personal_subagent_operator(self, &request).ok();
        let request = request.into_inner();
        let graph = self.app.task().cancel_task_graph_with_local_operator(
            request.root_task_id, request.note, ingress.as_ref(),
        )
            .await
            .map_err(map_task_control_error)?;

        Ok(tonic::Response::new(CancelTaskGraphReply {
            graph: Some(map_task_graph_diagnostics_snapshot(graph)),
        }))
    }

    async fn resume_parent_from_task_graph(
        &self,
        request: tonic::Request<ResumeParentFromTaskGraphRequest>,
    ) -> Result<tonic::Response<ResumeParentFromTaskGraphReply>, tonic::Status> {
        let request = request.into_inner();
        let projection = self
            .app
            .task()
            .resume_parent_from_task_graph(request.parent_task_id, request.operator_reason)
            .await
            .map_err(map_task_control_error)?;

        Ok(tonic::Response::new(ResumeParentFromTaskGraphReply {
            projection: Some(map_task_graph_resume_projection_snapshot(projection)),
        }))
    }

    async fn watch_task_events(
        &self,
        request: tonic::Request<WatchTaskEventsRequest>,
    ) -> Result<tonic::Response<Self::WatchTaskEventsStream>, tonic::Status> {
        let request = request.into_inner();
        let task_id = request.task_id;
        let after_sequence_no = request.after_sequence_no as i64;

        self.app
            .task()
            .get_task(task_id.clone())
            .await
            .map_err(map_app_service_error)?
            .ok_or_else(|| tonic::Status::not_found("task not found"))?;

        let runner = self.app.task_event_watch_runner();
        let mut event_rx = self.provider_profiles.subscribe_runtime_events();
        let watched_task_id = uuid::Uuid::parse_str(&task_id)
            .ok()
            .map(zen_agent_domain::TaskId);
        let (tx, rx) = mpsc::channel(16);

        tokio::spawn(async move {
            let mut last_seen = after_sequence_no;

            loop {
                match runner
                    .list_task_events_after(task_id.clone(), last_seen)
                    .await
                {
                    Ok(events) => {
                        for event in events {
                            last_seen = event.sequence_no;
                            if tx
                                .send(Ok(WatchTaskEventsReply {
                                    task_id: task_id.clone(),
                                    sequence_no: event.sequence_no as u64,
                                    event_type: event.event_kind,
                                    payload_json: event.payload_json,
                                    recorded_at: event.recorded_at,
                                }))
                                .await
                                .is_err()
                            {
                                return;
                            }
                        }
                    }
                    Err(error) => {
                        let _ = tx.send(Err(map_task_control_error(error))).await;
                        return;
                    }
                }

                let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
                loop {
                    tokio::select! {
                        _ = tx.closed() => return,
                        _ = tokio::time::sleep_until(deadline) => break,
                        notice = event_rx.recv() => {
                            match notice {
                                Ok(zen_agent_adapters::RuntimeEventNotice::Task(tid))
                                    if watched_task_id.as_ref() == Some(&tid) => break,
                                Ok(_) => continue,
                                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break,
                                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                            }
                        }
                    }
                }
            }
        });

        Ok(tonic::Response::new(
            Box::pin(ReceiverStream::new(rx)) as Self::WatchTaskEventsStream
        ))
    }
}

#[tonic::async_trait]
impl DiagnosticsControl for ControlPlaneGrpc {
    async fn list_external_source_trust_policies(
        &self,
        _request: tonic::Request<ListExternalSourceTrustPoliciesRequest>,
    ) -> Result<tonic::Response<ListExternalSourceTrustPoliciesReply>, tonic::Status> {
        let policies = self
            .provider_profiles
            .list_trust_policies(ExternalSourceTrustPolicyQuery::default())
            .await
            .map_err(internal_error)?;

        Ok(tonic::Response::new(ListExternalSourceTrustPoliciesReply {
            policies: policies
                .iter()
                .map(map_external_source_trust_policy_snapshot)
                .collect(),
        }))
    }

    async fn upsert_external_source_trust_policy(
        &self,
        request: tonic::Request<UpsertExternalSourceTrustPolicyRequest>,
    ) -> Result<tonic::Response<UpsertExternalSourceTrustPolicyReply>, tonic::Status> {
        let request = request.into_inner();
        let policy = if request.source_kind == "knowledge" {
            crate::knowledge_policy::build_zenkb_trust_policy(request, &self.zenkb_authorizations)?
        } else {
            self.build_mcp_trust_policy(request).await?
        };
        let policy = self
            .provider_profiles
            .upsert_trust_policy(policy)
            .await
            .map_err(|_| tonic::Status::invalid_argument("external_source.trust.policy_invalid"))?;
        Ok(tonic::Response::new(UpsertExternalSourceTrustPolicyReply {
            policy: Some(map_external_source_trust_policy_snapshot(&policy)),
        }))
    }

    async fn get_readiness(
        &self,
        request: tonic::Request<GetReadinessRequest>,
    ) -> Result<tonic::Response<GetReadinessReply>, tonic::Status> {
        let request = request.into_inner();
        let mut snapshot = self
            .app
            .get_readiness(zen_agent_app::ReadinessRequest {
                session_id: request.session_id,
                prompt_text: optional_non_empty(request.prompt_text),
                skill_names: request.skill_names,
                shell_command: optional_non_empty(request.shell_command),
                path: optional_non_empty(request.path),
            })
            .await
            .map_err(map_app_service_error)?;
        if let Some(profile) = self
            .provider_profiles
            .get_active_provider_profile()
            .await
            .map_err(internal_error)?
        {
            snapshot.checks.push(
                zen_agent_app::build_provider_profile_readiness_check_for_test(
                    provider_profile_readiness_input(&profile),
                ),
            );
            snapshot = zen_agent_app::build_readiness_snapshot_for_test(
                zen_agent_app::ReadinessBuildInput {
                    workspace_id: snapshot.workspace_id,
                    session_id: snapshot.session_id,
                    checks: snapshot.checks,
                },
            )
            .map_err(internal_error)?;
        }

        Ok(tonic::Response::new(GetReadinessReply {
            snapshot: Some(map_readiness_snapshot(snapshot)),
        }))
    }

    async fn bootstrap_managed_runtime(
        &self,
        request: tonic::Request<BootstrapManagedRuntimeRequest>,
    ) -> Result<tonic::Response<BootstrapManagedRuntimeReply>, tonic::Status> {
        Ok(tonic::Response::new(
            self.bootstrap_managed_runtime_reply(request.into_inner())
                .await?,
        ))
    }

    async fn get_session_diagnostics(
        &self,
        request: tonic::Request<GetSessionDiagnosticsRequest>,
    ) -> Result<tonic::Response<GetSessionDiagnosticsReply>, tonic::Status> {
        let request = request.into_inner();
        let snapshot = self
            .app
            .session()
            .inspect_session(
                request.session_id.clone(),
                request.after_sequence_no as i64,
                request.limit as usize,
            )
            .await
            .map_err(map_app_service_error)?;
        const RELIABILITY_EVENT_TAIL_LIMIT: usize = 4_096;
        let reliability_after = snapshot
            .latest_runtime_sequence_no
            .saturating_sub(RELIABILITY_EVENT_TAIL_LIMIT as i64);
        let reliability_events = self
            .app
            .session()
            .list_runtime_events_after_bounded(
                request.session_id,
                reliability_after,
                RELIABILITY_EVENT_TAIL_LIMIT,
            )
            .await
            .map_err(map_app_service_error)?;
        let (model_reliability, assistant_terminal) = project_model_reliability_snapshots(
            &self.provider_state.reliability.policy,
            reliability_events.as_slice(),
        );
        let context_control_evidence_v2 = snapshot
            .context_control_evidence_v2
            .as_ref()
            .map(map_context_control_evidence_v2);
        let context_evidence_authority_source = snapshot
            .context_evidence_authority_source
            .map(|source| source.canonical_name().to_owned())
            .unwrap_or_default();
        let context_evidence_conflict_count =
            u32::try_from(snapshot.context_evidence_conflicts.len()).unwrap_or(u32::MAX);
        let context_evidence_degraded_reason = snapshot
            .context_evidence_degraded_reason
            .map(|reason| reason.canonical_name().to_owned())
            .unwrap_or_default();

        Ok(tonic::Response::new(GetSessionDiagnosticsReply {
            session: Some(map_session_snapshot(snapshot.session)),
            latest_task: snapshot.latest_task.map(map_task_snapshot),
            latest_approval: snapshot.latest_approval.map(map_approval_snapshot),
            latest_background_job: snapshot
                .latest_background_job
                .map(map_background_job_snapshot),
            budget_usage: Some(map_budget_usage_snapshot(snapshot.budget_usage)),
            runtime_events: snapshot
                .runtime_events
                .into_iter()
                .map(map_runtime_event_snapshot)
                .collect(),
            latest_runtime_sequence_no: snapshot.latest_runtime_sequence_no as u64,
            latest_streaming_event_type: snapshot.latest_streaming_event_type.unwrap_or_default(),
            latest_context_pressure_state: snapshot
                .latest_context_pressure_state
                .unwrap_or_default(),
            latest_context_used_units: snapshot.latest_context_used_units.unwrap_or_default(),
            latest_context_max_units: snapshot.latest_context_max_units.unwrap_or_default(),
            memory_recall_state: snapshot.memory_recall_state.unwrap_or_default(),
            memory_recall_count: snapshot.memory_recall_count.unwrap_or_default(),
            latest_memory_recall_summary: snapshot.latest_memory_recall_summary.unwrap_or_default(),
            memory_recall_citations: snapshot
                .memory_recall_citations
                .into_iter()
                .map(map_memory_recall_citation_snapshot)
                .collect(),
            memory_recall_adapter_path: snapshot.memory_recall_adapter_path.unwrap_or_default(),
            memory_recall_candidate_count: snapshot
                .memory_recall_candidate_count
                .unwrap_or_default(),
            memory_recall_scored_count: snapshot.memory_recall_scored_count.unwrap_or_default(),
            memory_recall_post_min_score_count: snapshot
                .memory_recall_post_min_score_count
                .unwrap_or_default(),
            memory_recall_selected_count: snapshot.memory_recall_selected_count.unwrap_or_default(),
            memory_recall_zero_match_bucket: snapshot
                .memory_recall_zero_match_bucket
                .unwrap_or_default(),
            memory_recall_degraded_reason: snapshot
                .memory_recall_degraded_reason
                .unwrap_or_default(),
            memory_recall_top_result_breakdown: snapshot
                .memory_recall_top_result_breakdown
                .unwrap_or_default(),
            tool_rule_projection_state: snapshot.tool_rule_projection_state.unwrap_or_default(),
            tool_rule_projection_count: snapshot.tool_rule_projection_count.unwrap_or_default(),
            tool_rule_projection_rendered_chars: snapshot
                .tool_rule_projection_rendered_chars
                .unwrap_or_default(),
            tool_rule_projection_truncated: snapshot
                .tool_rule_projection_truncated
                .unwrap_or_default(),
            tool_rule_projection_note: snapshot.tool_rule_projection_note.unwrap_or_default(),
            memory_write_state: snapshot.memory_write_state.unwrap_or_default(),
            recovery_projection_state: snapshot.recovery_projection_state.unwrap_or_default(),
            latest_compression_summary: snapshot.latest_compression_summary.unwrap_or_default(),
            latest_provider_error_category: snapshot
                .latest_provider_error_category
                .unwrap_or_default(),
            latest_provider_error_message: snapshot
                .latest_provider_error_message
                .unwrap_or_default(),
            latest_provider_error_provider: snapshot
                .latest_provider_error_provider
                .unwrap_or_default(),
            latest_provider_error_model: snapshot.latest_provider_error_model.unwrap_or_default(),
            latest_provider_error_note: snapshot.latest_provider_error_note.unwrap_or_default(),
            active_provider: snapshot.active_provider.unwrap_or_default(),
            active_model: snapshot.active_model.unwrap_or_default(),
            active_streaming_state: snapshot.active_streaming_state.unwrap_or_default(),
            active_streaming_unsupported_reason: snapshot.active_streaming_unsupported_reason,
            active_tool_calls_state: snapshot.active_tool_calls_state.unwrap_or_default(),
            active_tool_calls_unsupported_reason: snapshot.active_tool_calls_unsupported_reason,
            active_max_context_units: snapshot.active_max_context_units,
            latest_tool_name: snapshot.latest_tool_name.unwrap_or_default(),
            latest_tool_outcome: snapshot.latest_tool_outcome.unwrap_or_default(),
            latest_tool_contract_kind: snapshot.latest_tool_contract_kind.unwrap_or_default(),
            latest_tool_not_executed: snapshot.latest_tool_not_executed.unwrap_or_default(),
            latest_tool_message: snapshot.latest_tool_message.unwrap_or_default(),
            latest_failure_chain: snapshot.latest_failure_chain.unwrap_or_default(),
            latest_stuck_reason: snapshot.latest_stuck_reason.unwrap_or_default(),
            latest_recovery_path: snapshot.latest_recovery_path.unwrap_or_default(),
            latest_replay_rebuild_source: snapshot.latest_replay_rebuild_source.unwrap_or_default(),
            latest_experience_id: snapshot.latest_experience_id.unwrap_or_default(),
            latest_experience_outcome: snapshot.latest_experience_outcome.unwrap_or_default(),
            latest_experience_extraction_status: snapshot
                .latest_experience_extraction_status
                .unwrap_or_default(),
            latest_experience_summary: snapshot.latest_experience_summary.unwrap_or_default(),
            profile_context_state: snapshot.profile_context_state.unwrap_or_default(),
            profile_context_count: snapshot.profile_context_count.unwrap_or_default(),
            active_skill_version_count: snapshot.active_skill_version_count.unwrap_or_default(),
            latest_active_skill_version_ids: snapshot.latest_active_skill_version_ids,
            skill_context_state: snapshot.skill_context_state.unwrap_or_default(),
            latest_channel_message_id: snapshot.latest_channel_message_id.unwrap_or_default(),
            latest_channel_user_id: snapshot.latest_channel_user_id.unwrap_or_default(),
            latest_channel_identity_binding_id: snapshot
                .latest_channel_identity_binding_id
                .unwrap_or_default(),
            latest_channel_thread_binding_id: snapshot
                .latest_channel_thread_binding_id
                .unwrap_or_default(),
            latest_channel_attachment_skipped_reason: snapshot
                .latest_channel_attachment_skipped_reason
                .unwrap_or_default(),
            latest_channel_ingress_diagnostic_id: snapshot
                .latest_channel_ingress_diagnostic_id
                .unwrap_or_default(),
            latest_channel_source_event_id: snapshot
                .latest_channel_source_event_id
                .unwrap_or_default(),
            learning_intent_count: snapshot.learning_intent_count.unwrap_or_default(),
            pending_learning_intent_count: snapshot
                .pending_learning_intent_count
                .unwrap_or_default(),
            latest_learning_intent_kind: snapshot.latest_learning_intent_kind.unwrap_or_default(),
            latest_learning_intent_state: snapshot.latest_learning_intent_state.unwrap_or_default(),
            latest_learning_route_target: snapshot.latest_learning_route_target.unwrap_or_default(),
            learning_degraded_reason: snapshot.learning_degraded_reason.unwrap_or_default(),
            memory_evidence_chunk_count: snapshot.memory_evidence_chunk_count.unwrap_or_default(),
            memory_evidence_pending_review_count: snapshot
                .memory_evidence_pending_review_count
                .unwrap_or_default(),
            latest_memory_evidence_chunk_id: snapshot
                .latest_memory_evidence_chunk_id
                .unwrap_or_default(),
            latest_memory_evidence_source_kind: snapshot
                .latest_memory_evidence_source_kind
                .unwrap_or_default(),
            latest_memory_evidence_lifecycle_state: snapshot
                .latest_memory_evidence_lifecycle_state
                .unwrap_or_default(),
            memory_evidence_prompt_summary_count: snapshot
                .memory_evidence_prompt_summary_count
                .unwrap_or_default(),
            memory_evidence_source_ordering: snapshot
                .memory_evidence_source_ordering
                .unwrap_or_default(),
            memory_evidence_degraded_reason: snapshot
                .memory_evidence_degraded_reason
                .unwrap_or_default(),
            tool_diagnostics: snapshot.tool_diagnostics.map(map_tool_diagnostics_snapshot),
            latest_policy_tool_category: snapshot.latest_policy_tool_category.unwrap_or_default(),
            latest_policy_tool_scope: snapshot.latest_policy_tool_scope.unwrap_or_default(),
            latest_policy_tool_permission_level: snapshot
                .latest_policy_tool_permission_level
                .unwrap_or_default(),
            latest_policy_tool_toolset: snapshot.latest_policy_tool_toolset.unwrap_or_default(),
            latest_policy_tool_source: snapshot.latest_policy_tool_source.unwrap_or_default(),
            latest_policy_tool_availability: snapshot
                .latest_policy_tool_availability
                .unwrap_or_default(),
            latest_policy_requires_approval_hint: snapshot
                .latest_policy_requires_approval_hint
                .unwrap_or_default(),
            latest_sandbox_required_capabilities: snapshot.latest_sandbox_required_capabilities,
            latest_sandbox_tool_permission_level: snapshot
                .latest_sandbox_tool_permission_level
                .unwrap_or_default(),
            latest_sandbox_tool_toolset: snapshot.latest_sandbox_tool_toolset.unwrap_or_default(),
            latest_budget_tool_toolset: snapshot.latest_budget_tool_toolset.unwrap_or_default(),
            latest_budget_tool_source: snapshot.latest_budget_tool_source.unwrap_or_default(),
            latest_budget_default_compaction_rule: snapshot
                .latest_budget_default_compaction_rule
                .unwrap_or_default(),
            latest_checkpoint_id: snapshot.latest_checkpoint_id.unwrap_or_default(),
            latest_checkpoint_layer: snapshot.latest_checkpoint_layer.unwrap_or_default(),
            latest_checkpoint_trigger_reason: snapshot
                .latest_checkpoint_trigger_reason
                .unwrap_or_default(),
            latest_checkpoint_source_sequence_start: snapshot
                .latest_checkpoint_source_sequence_start
                .unwrap_or_default(),
            latest_checkpoint_source_sequence_end: snapshot
                .latest_checkpoint_source_sequence_end
                .unwrap_or_default(),
            latest_checkpoint_gap: snapshot.latest_checkpoint_gap.unwrap_or_default(),
            microcompact_available: snapshot.microcompact_available.unwrap_or_default(),
            reactive_retry_available: snapshot.reactive_retry_available.unwrap_or_default(),
            latest_retry_attempt_id: snapshot.latest_retry_attempt_id.unwrap_or_default(),
            latest_retry_state: snapshot.latest_retry_state.unwrap_or_default(),
            latest_retry_trigger_error: snapshot.latest_retry_trigger_error.unwrap_or_default(),
            latest_retry_input_units_before: snapshot
                .latest_retry_input_units_before
                .unwrap_or_default(),
            latest_retry_input_units_after: snapshot
                .latest_retry_input_units_after
                .unwrap_or_default(),
            local_ecosystem: snapshot.local_ecosystem.map(map_local_ecosystem_snapshot),
            latest_thinking_delta_count: snapshot.latest_thinking_delta_count.unwrap_or_default(),
            latest_thinking_event_summary: snapshot
                .latest_thinking_event_summary
                .unwrap_or_default(),
            latest_provider_usage_summary: snapshot
                .latest_provider_usage_summary
                .unwrap_or_default(),
            latest_provider_cost_summary: snapshot.latest_provider_cost_summary.unwrap_or_default(),
            llm_compaction_policy_enabled: snapshot
                .llm_compaction_policy_enabled
                .unwrap_or_default(),
            llm_compaction_configured_mode: snapshot
                .llm_compaction_configured_mode
                .unwrap_or_default(),
            llm_compaction_active_mode: snapshot.llm_compaction_active_mode.unwrap_or_default(),
            llm_compaction_breaker_state: snapshot.llm_compaction_breaker_state.unwrap_or_default(),
            llm_compaction_breaker_reason: snapshot
                .llm_compaction_breaker_reason
                .unwrap_or_default(),
            llm_compaction_consecutive_failures: snapshot
                .llm_compaction_consecutive_failures
                .unwrap_or_default(),
            latest_llm_compaction_attempt_id: snapshot
                .latest_llm_compaction_attempt_id
                .unwrap_or_default(),
            latest_llm_compaction_attempt_layer: snapshot
                .latest_llm_compaction_attempt_layer
                .unwrap_or_default(),
            latest_llm_compaction_attempt_state: snapshot
                .latest_llm_compaction_attempt_state
                .unwrap_or_default(),
            latest_llm_compaction_provider: snapshot
                .latest_llm_compaction_provider
                .unwrap_or_default(),
            latest_llm_compaction_model: snapshot.latest_llm_compaction_model.unwrap_or_default(),
            latest_llm_compaction_input_units: snapshot
                .latest_llm_compaction_input_units
                .unwrap_or_default(),
            latest_llm_compaction_output_units: snapshot
                .latest_llm_compaction_output_units
                .unwrap_or_default(),
            latest_llm_compaction_fallback_reason: snapshot
                .latest_llm_compaction_fallback_reason
                .unwrap_or_default(),
            latest_llm_compaction_validation_failure: snapshot
                .latest_llm_compaction_validation_failure
                .unwrap_or_default(),
            latest_llm_compaction_cost_micros: snapshot
                .latest_llm_compaction_cost_micros
                .unwrap_or_default(),
            llm_compaction_deterministic_fallback_available: snapshot
                .llm_compaction_deterministic_fallback_available
                .unwrap_or_default(),
            context_effective_units_before: snapshot
                .context_stats
                .as_ref()
                .and_then(|stats| stats.effective_units_before)
                .unwrap_or_default(),
            context_effective_units_after: snapshot
                .context_stats
                .as_ref()
                .and_then(|stats| stats.effective_units_after)
                .unwrap_or_default(),
            reduction_apply_mode: snapshot
                .context_stats
                .as_ref()
                .map(|stats| stats.reduction_apply_mode.clone())
                .unwrap_or_default(),
            reduction_apply_degraded_reason: snapshot
                .context_stats
                .as_ref()
                .and_then(|stats| stats.reduction_apply_degraded_reason.clone())
                .unwrap_or_default(),
            memory_deposition: snapshot
                .memory_deposition
                .map(map_memory_deposition_diagnostics_snapshot),
            memory_recall_tool: snapshot
                .memory_recall_tool
                .map(map_memory_recall_tool_diagnostics_snapshot),
            model_reliability: Some(model_reliability),
            assistant_terminal,
            context_control_evidence_v2,
            context_evidence_authority_source,
            context_evidence_conflict_count,
            context_evidence_degraded_reason,
        }))
    }

    async fn get_task_diagnostics(
        &self,
        request: tonic::Request<GetTaskDiagnosticsRequest>,
    ) -> Result<tonic::Response<GetTaskDiagnosticsReply>, tonic::Status> {
        let request = request.into_inner();
        let snapshot = self
            .app
            .task()
            .inspect_task(
                request.task_id,
                request.after_sequence_no as i64,
                request.limit as usize,
            )
            .await
            .map_err(map_task_control_error)?;

        Ok(tonic::Response::new(GetTaskDiagnosticsReply {
            task: Some(map_task_snapshot(snapshot.task)),
            latest_approval: snapshot.latest_approval.map(map_approval_snapshot),
            background_jobs: snapshot
                .background_jobs
                .into_iter()
                .map(map_background_job_snapshot)
                .collect(),
            tool_calls: snapshot
                .tool_calls
                .into_iter()
                .map(map_tool_call_snapshot)
                .collect(),
            task_events: snapshot
                .task_events
                .into_iter()
                .map(map_task_event_snapshot)
                .collect(),
            latest_failure_chain: snapshot.latest_failure_chain.unwrap_or_default(),
            latest_stuck_reason: snapshot.latest_stuck_reason.unwrap_or_default(),
            latest_recovery_path: snapshot.latest_recovery_path.unwrap_or_default(),
            latest_replay_rebuild_source: snapshot.latest_replay_rebuild_source.unwrap_or_default(),
            channel_prompt_evidence: snapshot
                .channel_prompt_evidence
                .map(map_channel_prompt_evidence_snapshot),
            draft_follow_up_resume: snapshot
                .draft_follow_up_resume
                .map(map_draft_follow_up_resume_snapshot),
        }))
    }

    async fn get_aggregated_diagnostics(
        &self,
        request: tonic::Request<GetAggregatedDiagnosticsRequest>,
    ) -> Result<tonic::Response<GetAggregatedDiagnosticsReply>, tonic::Status> {
        let request = request.into_inner();
        let snapshot = self
            .app
            .diagnostics()
            .inspect_aggregated_diagnostics(zen_agent_app::AggregatedDiagnosticsRequest {
                session_id: optional_non_empty(request.session_id),
                goal_id: optional_non_empty(request.goal_id),
                channel_adapter_id: optional_non_empty(request.channel_adapter_id),
                limit: limit_or_default(request.limit, 20),
            })
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(GetAggregatedDiagnosticsReply {
            snapshot: Some(map_aggregated_diagnostics_snapshot(snapshot)),
        }))
    }

    async fn get_workspace_reduction_metrics(
        &self,
        request: tonic::Request<GetWorkspaceReductionMetricsRequest>,
    ) -> Result<tonic::Response<GetWorkspaceReductionMetricsReply>, tonic::Status> {
        let request = request.into_inner();
        if request.workspace_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("workspace_id is required"));
        }
        if request.window_end_unix_secs <= request.window_start_unix_secs {
            return Err(tonic::Status::invalid_argument(
                "window end must be after start",
            ));
        }

        let rollups = self
            .app
            .diagnostics()
            .inspect_workspace_reduction_metrics(
                request.workspace_id,
                request.window_start_unix_secs,
                request.window_end_unix_secs,
            )
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(GetWorkspaceReductionMetricsReply {
            rollups: rollups
                .into_iter()
                .map(map_reduction_metrics_rollup)
                .collect(),
        }))
    }

    async fn record_canary_promotion_assessment(
        &self,
        request: tonic::Request<RecordCanaryPromotionAssessmentRequest>,
    ) -> Result<tonic::Response<RecordCanaryPromotionAssessmentReply>, tonic::Status> {
        let request = request.into_inner();
        if request.workspace_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("workspace_id is required"));
        }
        if request.rollback_owner.trim().is_empty() {
            return Err(tonic::Status::invalid_argument(
                "rollback_owner is required",
            ));
        }
        let baseline_key = request
            .baseline_key
            .ok_or_else(|| tonic::Status::invalid_argument("baseline_key is required"))
            .and_then(proto_reduction_metrics_rollup_key_to_domain)?;
        let canary_key = request
            .canary_key
            .ok_or_else(|| tonic::Status::invalid_argument("canary_key is required"))
            .and_then(proto_reduction_metrics_rollup_key_to_domain)?;
        let intent = parse_canary_promotion_intent(&request.intent)?;
        let record = self
            .app
            .diagnostics()
            .record_canary_promotion_assessment(zen_agent_domain::CanaryPromotionAssessmentInput {
                workspace_id: request.workspace_id,
                baseline_key,
                canary_key,
                baseline_window: zen_agent_domain::ReductionMetricsWindow {
                    start_unix_secs: request.baseline_window_start_unix_secs,
                    end_unix_secs: request.baseline_window_end_unix_secs,
                },
                canary_window: zen_agent_domain::ReductionMetricsWindow {
                    start_unix_secs: request.canary_window_start_unix_secs,
                    end_unix_secs: request.canary_window_end_unix_secs,
                },
                rollback_owner: request.rollback_owner,
                operator_note: request.operator_note,
                intent,
            })
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(RecordCanaryPromotionAssessmentReply {
            record: Some(map_canary_promotion_record(record)),
        }))
    }

    async fn get_canary_promotion_assessment(
        &self,
        request: tonic::Request<GetCanaryPromotionAssessmentRequest>,
    ) -> Result<tonic::Response<GetCanaryPromotionAssessmentReply>, tonic::Status> {
        let request = request.into_inner();
        if request.record_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("record_id is required"));
        }
        let record = self
            .app
            .diagnostics()
            .get_canary_promotion_assessment(request.record_id)
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(GetCanaryPromotionAssessmentReply {
            record: record.map(map_canary_promotion_record),
        }))
    }

    async fn list_canary_promotion_assessments(
        &self,
        request: tonic::Request<ListCanaryPromotionAssessmentsRequest>,
    ) -> Result<tonic::Response<ListCanaryPromotionAssessmentsReply>, tonic::Status> {
        let request = request.into_inner();
        if request.workspace_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("workspace_id is required"));
        }
        let records = self
            .app
            .diagnostics()
            .list_canary_promotion_assessments(
                request.workspace_id,
                limit_or_default(request.limit, 20),
            )
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(ListCanaryPromotionAssessmentsReply {
            records: records
                .into_iter()
                .map(map_canary_promotion_record)
                .collect(),
        }))
    }
}

#[tonic::async_trait]
impl SchedulerControl for ControlPlaneGrpc {
    async fn get_scheduler_status(
        &self,
        _request: tonic::Request<GetSchedulerStatusRequest>,
    ) -> Result<tonic::Response<GetSchedulerStatusReply>, tonic::Status> {
        let status = self
            .scheduler_operations()?
            .status(OffsetDateTime::now_utc())
            .await
            .map_err(map_scheduler_app_error)?;
        Ok(tonic::Response::new(GetSchedulerStatusReply {
            status: Some(map_scheduler_status(status)?),
        }))
    }

    async fn list_scheduler_queue(
        &self,
        request: tonic::Request<ListSchedulerQueueRequest>,
    ) -> Result<tonic::Response<ListSchedulerQueueReply>, tonic::Status> {
        let request = request.into_inner();
        let filter = SchedulerQueueFilter {
            kind: request
                .kind_code
                .map(|value| parse_scheduler_kind(&value))
                .transpose()?,
            execution_state: request
                .execution_state
                .map(|value| parse_scheduler_execution_state(&value))
                .transpose()?,
            limit: request.limit as usize,
        };
        zen_agent_ports::validate_scheduler_queue_limit(filter.limit)
            .map_err(map_scheduler_input_error)?;
        let items = self
            .scheduler_operations()?
            .list_queue(filter, OffsetDateTime::now_utc())
            .await
            .map_err(map_scheduler_app_error)?
            .into_iter()
            .map(map_scheduler_queue_item)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(tonic::Response::new(ListSchedulerQueueReply { items }))
    }

    async fn inspect_scheduler_work(
        &self,
        request: tonic::Request<InspectSchedulerWorkRequest>,
    ) -> Result<tonic::Response<InspectSchedulerWorkReply>, tonic::Status> {
        let work = parse_scheduler_work_ref(request.into_inner().work)?;
        let work = self
            .scheduler_operations()?
            .inspect(&work, OffsetDateTime::now_utc())
            .await
            .map_err(map_scheduler_app_error)?
            .ok_or_else(|| tonic::Status::not_found("scheduler work not found"))?;
        Ok(tonic::Response::new(InspectSchedulerWorkReply {
            work: Some(map_scheduler_work_detail(work)?),
        }))
    }

    async fn retry_scheduler_work(
        &self,
        request: tonic::Request<RetrySchedulerWorkRequest>,
    ) -> Result<tonic::Response<RetrySchedulerWorkReply>, tonic::Status> {
        let request = request.into_inner();
        zen_agent_ports::validate_scheduler_operator_reason(&request.operator_reason)
            .map_err(map_scheduler_input_error)?;
        let operation = self
            .scheduler_operations()?
            .retry(
                SchedulerRetryRequest {
                    work: parse_scheduler_work_ref(request.work)?,
                    expected_state: parse_required_scheduler_execution_state(
                        request.expected_state,
                    )?,
                    expected_updated_at: parse_scheduler_time(&request.expected_updated_at)?,
                    operator_reason: request.operator_reason,
                },
                OffsetDateTime::now_utc(),
            )
            .await
            .map_err(map_scheduler_app_error)?;
        Ok(tonic::Response::new(RetrySchedulerWorkReply {
            operation: Some(map_applied_scheduler_operation(operation)?),
        }))
    }

    async fn cancel_scheduler_work(
        &self,
        request: tonic::Request<CancelSchedulerWorkRequest>,
    ) -> Result<tonic::Response<CancelSchedulerWorkReply>, tonic::Status> {
        let request = request.into_inner();
        zen_agent_ports::validate_scheduler_operator_reason(&request.operator_reason)
            .map_err(map_scheduler_input_error)?;
        let operation = self
            .scheduler_operations()?
            .cancel(
                SchedulerRetryRequest {
                    work: parse_scheduler_work_ref(request.work)?,
                    expected_state: parse_required_scheduler_execution_state(
                        request.expected_state,
                    )?,
                    expected_updated_at: parse_scheduler_time(&request.expected_updated_at)?,
                    operator_reason: request.operator_reason,
                },
                OffsetDateTime::now_utc(),
            )
            .await
            .map_err(map_scheduler_app_error)?;
        Ok(tonic::Response::new(CancelSchedulerWorkReply {
            operation: Some(map_applied_scheduler_operation(operation)?),
        }))
    }

    async fn preview_recover_stale_scheduler_work(
        &self,
        request: tonic::Request<PreviewRecoverStaleSchedulerWorkRequest>,
    ) -> Result<tonic::Response<PreviewRecoverStaleSchedulerWorkReply>, tonic::Status> {
        let request = request.into_inner();
        let limit = request.limit as usize;
        zen_agent_ports::validate_scheduler_queue_limit(limit)
            .map_err(map_scheduler_input_error)?;
        let kind = request
            .kind_code
            .map(|value| parse_scheduler_kind(&value))
            .transpose()?;
        let candidates = self
            .scheduler_operations()?
            .preview_recover_stale(kind, limit, OffsetDateTime::now_utc())
            .await
            .map_err(map_scheduler_app_error)?
            .into_iter()
            .map(map_scheduler_recovery_preview)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(tonic::Response::new(
            PreviewRecoverStaleSchedulerWorkReply { candidates },
        ))
    }

    async fn apply_recover_stale_scheduler_work(
        &self,
        request: tonic::Request<ApplyRecoverStaleSchedulerWorkRequest>,
    ) -> Result<tonic::Response<ApplyRecoverStaleSchedulerWorkReply>, tonic::Status> {
        let request = request.into_inner();
        if request.preview_token.trim().is_empty() {
            return Err(tonic::Status::invalid_argument(
                "scheduler preview token is required",
            ));
        }
        zen_agent_ports::validate_scheduler_operator_reason(&request.operator_reason)
            .map_err(map_scheduler_input_error)?;
        let operation = self
            .scheduler_operations()?
            .apply_recover_stale(
                &request.preview_token,
                &request.operator_reason,
                OffsetDateTime::now_utc(),
            )
            .await
            .map_err(map_scheduler_app_error)?;
        Ok(tonic::Response::new(ApplyRecoverStaleSchedulerWorkReply {
            operation: Some(map_applied_scheduler_operation(operation)?),
        }))
    }
}

pub(super) fn map_scheduler_status(
    value: AppSchedulerStatusSnapshot,
) -> Result<ProtoSchedulerStatusSnapshot, tonic::Status> {
    let (health_value, health_code) = map_scheduler_health(value.health);
    Ok(ProtoSchedulerStatusSnapshot {
        observed_at: format_scheduler_time(value.observed_at)?,
        health: Some(ProtoSchedulerHealthStateValue {
            value: health_value as i32,
            code: health_code.to_owned(),
        }),
        health_reasons: value
            .health_reasons
            .into_iter()
            .map(|reason| ProtoSchedulerHealthReasonSnapshot {
                code: reason.code,
                worker_kind_code: reason.worker_kind.map(|kind| kind.as_str().to_owned()),
            })
            .collect(),
        enabled: value.enabled,
        started_at: value.started_at.map(format_scheduler_time).transpose()?,
        workers: value
            .workers
            .into_iter()
            .map(|worker| {
                let (state_value, state_code) = map_scheduler_worker_state(worker.state);
                Ok(ProtoSchedulerWorkerSnapshot {
                    kind_code: worker.kind.as_str().to_owned(),
                    state: Some(ProtoSchedulerWorkerStateValue {
                        value: state_value as i32,
                        code: state_code.to_owned(),
                    }),
                    last_tick_at: worker.last_tick_at.map(format_scheduler_time).transpose()?,
                    last_success_at: worker
                        .last_success_at
                        .map(format_scheduler_time)
                        .transpose()?,
                    last_heartbeat_at: worker
                        .last_heartbeat_at
                        .map(format_scheduler_time)
                        .transpose()?,
                    last_error_code: worker.last_error_code,
                    last_duration_ms: worker.last_duration_ms,
                    completed_tick_count: worker.completed_tick_count,
                    failed_tick_count: worker.failed_tick_count,
                    skipped_overlap_count: worker.skipped_overlap_count,
                    throttle_multiplier: u32::from(worker.throttle_multiplier),
                })
            })
            .collect::<Result<Vec<_>, tonic::Status>>()?,
        queue: Some(ProtoSchedulerQueueMetricsSnapshot {
            due_count: value.queue.due_count,
            running_count: value.queue.running_count,
            retry_scheduled_count: value.queue.retry_scheduled_count,
            recovery_required_count: value.queue.recovery_required_count,
            dead_lettered_count: value.queue.dead_lettered_count,
            oldest_due_age_ms: value.queue.oldest_due_age_ms,
            active_lease_count: value.queue.active_lease_count,
            expired_lease_count: value.queue.expired_lease_count,
        }),
        process: Some(ProtoSchedulerProcessMetricsSnapshot {
            continued_count: value.process.continued_count,
            claimed_count: value.process.claimed_count,
            executed_count: value.process.executed_count,
            failed_count: value.process.failed_count,
            retry_scheduled_count: value.process.retry_scheduled_count,
            dead_lettered_count: value.process.dead_lettered_count,
            recovery_required_count: value.process.recovery_required_count,
            stale_fence_count: value.process.stale_fence_count,
            claim_conflict_count: value.process.claim_conflict_count,
            deduplicated_count: value.process.deduplicated_count,
            skipped_overlap_count: value.process.skipped_overlap_count,
        }),
    })
}

pub(super) fn map_scheduler_queue_item(
    value: AppSchedulerQueueItemSnapshot,
) -> Result<ProtoSchedulerQueueItemSnapshot, tonic::Status> {
    Ok(ProtoSchedulerQueueItemSnapshot {
        work: Some(map_scheduler_work_ref(&value.work)),
        execution_state: Some(map_scheduler_execution_state(value.execution_state)),
        business_state_code: value.business_state_code,
        action_state_code: value.action_state_code,
        effective_due_at: value
            .effective_due_at
            .map(format_scheduler_time)
            .transpose()?,
        attempt_count: value.attempt_count,
        max_attempts: value.max_attempts,
        lease_state: Some(map_scheduler_lease_state(value.lease_state)),
        lease_expires_at: value
            .lease_expires_at
            .map(format_scheduler_time)
            .transpose()?,
        last_heartbeat_at: value
            .last_heartbeat_at
            .map(format_scheduler_time)
            .transpose()?,
        last_error_code: value.last_error_code,
        failure_class_code: value
            .failure_class
            .map(|failure| failure.as_str().to_owned()),
        recovery_note_code: value.recovery_note_code,
        updated_at: format_scheduler_time(value.updated_at)?,
    })
}

pub(super) fn map_scheduler_work_detail(
    value: zen_agent_app::SchedulerWorkDetailSnapshot,
) -> Result<ProtoSchedulerWorkDetailSnapshot, tonic::Status> {
    Ok(ProtoSchedulerWorkDetailSnapshot {
        item: Some(map_scheduler_queue_item(value.item)?),
        safe_summary: value.safe_summary,
    })
}

pub(super) fn map_scheduler_recovery_preview(
    value: AppSchedulerRecoveryPreviewSnapshot,
) -> Result<ProtoSchedulerRecoveryPreviewSnapshot, tonic::Status> {
    Ok(ProtoSchedulerRecoveryPreviewSnapshot {
        preview_token: value.preview_token,
        work: Some(map_scheduler_work_ref(&value.work)),
        expected_state: Some(map_scheduler_execution_state(value.expected_state)),
        expected_updated_at: format_scheduler_time(value.expected_updated_at)?,
        recovery_reason_code: value.recovery_reason.as_str().to_owned(),
        proposed_disposition: Some(map_scheduler_retry_disposition(value.proposed_disposition)),
        expires_at: format_scheduler_time(value.expires_at)?,
    })
}

pub(super) fn map_applied_scheduler_operation(
    value: AppSchedulerOperationSnapshot,
) -> Result<ProtoSchedulerOperationSnapshot, tonic::Status> {
    match value.code {
        DomainSchedulerOperationResultCode::Applied => Ok(ProtoSchedulerOperationSnapshot {
            result: Some(ProtoSchedulerOperationResultValue {
                value: ProtoSchedulerOperationResult::Applied as i32,
                code: value.code.as_str().to_owned(),
            }),
            work: value.work.map(map_scheduler_work_detail).transpose()?,
        }),
        DomainSchedulerOperationResultCode::NotFound => {
            Err(tonic::Status::not_found("scheduler work not found"))
        }
        DomainSchedulerOperationResultCode::StaleExpectation => Err(tonic::Status::aborted(
            "scheduler work expectation is stale",
        )),
        DomainSchedulerOperationResultCode::InvalidState
        | DomainSchedulerOperationResultCode::PreviewExpired
        | DomainSchedulerOperationResultCode::UnsupportedKind => {
            Err(tonic::Status::failed_precondition(value.code.as_str()))
        }
    }
}

pub(super) fn parse_scheduler_work_ref(
    value: Option<ProtoSchedulerWorkRef>,
) -> Result<DomainSchedulerWorkRef, tonic::Status> {
    let value =
        value.ok_or_else(|| tonic::Status::invalid_argument("scheduler work is required"))?;
    DomainSchedulerWorkRef::new(parse_scheduler_kind(&value.kind_code)?, value.work_id)
        .map_err(map_scheduler_input_error)
}

pub(super) fn parse_scheduler_kind(value: &str) -> Result<DomainSchedulerWorkKind, tonic::Status> {
    DomainSchedulerWorkKind::parse(value.trim()).map_err(map_scheduler_input_error)
}

pub(super) fn parse_required_scheduler_execution_state(
    value: Option<ProtoSchedulerExecutionStateValue>,
) -> Result<DomainSchedulerExecutionState, tonic::Status> {
    value
        .as_ref()
        .ok_or_else(|| tonic::Status::invalid_argument("scheduler execution state is required"))
        .and_then(parse_scheduler_execution_state)
}

pub(super) fn parse_scheduler_execution_state(
    value: &ProtoSchedulerExecutionStateValue,
) -> Result<DomainSchedulerExecutionState, tonic::Status> {
    const PREFIX: &str = "SCHEDULER_EXECUTION_STATE_";
    let invalid = || tonic::Status::invalid_argument("invalid scheduler operation input");
    let code = value.code.trim();
    let code = if value.value == 0 {
        code.strip_prefix(PREFIX).unwrap_or(code)
    } else {
        let tag = ProtoSchedulerExecutionState::try_from(value.value).map_err(|_| invalid())?;
        let label = tag.as_str_name();
        let short_code = label.strip_prefix(PREFIX).ok_or_else(invalid)?;
        if !code.is_empty() && code != short_code && code != label {
            return Err(invalid());
        }
        short_code
    };
    DomainSchedulerExecutionState::parse(code).map_err(map_scheduler_input_error)
}

pub(super) fn parse_scheduler_time(value: &str) -> Result<OffsetDateTime, tonic::Status> {
    OffsetDateTime::parse(value.trim(), &time::format_description::well_known::Rfc3339)
        .map_err(|_| tonic::Status::invalid_argument("invalid scheduler timestamp"))
}

pub(super) fn format_scheduler_time(value: OffsetDateTime) -> Result<String, tonic::Status> {
    value
        .format(&time::format_description::well_known::Rfc3339)
        .map_err(|_| tonic::Status::internal("scheduler timestamp formatting failed"))
}

pub(super) fn map_scheduler_work_ref(value: &DomainSchedulerWorkRef) -> ProtoSchedulerWorkRef {
    ProtoSchedulerWorkRef {
        kind_code: value.kind.as_str().to_owned(),
        work_id: value.work_id.clone(),
    }
}

pub(super) fn map_scheduler_execution_state(
    value: DomainSchedulerExecutionState,
) -> ProtoSchedulerExecutionStateValue {
    let proto = match value {
        DomainSchedulerExecutionState::Ready => ProtoSchedulerExecutionState::Ready,
        DomainSchedulerExecutionState::Claimed => ProtoSchedulerExecutionState::Claimed,
        DomainSchedulerExecutionState::Executing => ProtoSchedulerExecutionState::Executing,
        DomainSchedulerExecutionState::Succeeded => ProtoSchedulerExecutionState::Succeeded,
        DomainSchedulerExecutionState::RetryScheduled => {
            ProtoSchedulerExecutionState::RetryScheduled
        }
        DomainSchedulerExecutionState::DeadLettered => ProtoSchedulerExecutionState::DeadLettered,
        DomainSchedulerExecutionState::RecoveryRequired => {
            ProtoSchedulerExecutionState::RecoveryRequired
        }
        DomainSchedulerExecutionState::Canceled => ProtoSchedulerExecutionState::Canceled,
    };
    ProtoSchedulerExecutionStateValue {
        value: proto as i32,
        code: value.as_str().to_owned(),
    }
}

pub(super) fn map_scheduler_lease_state(
    value: AppSchedulerLeaseState,
) -> ProtoSchedulerLeaseStateValue {
    let (proto, code) = match value {
        AppSchedulerLeaseState::None => (ProtoSchedulerLeaseState::None, "NONE"),
        AppSchedulerLeaseState::Active => (ProtoSchedulerLeaseState::Active, "ACTIVE"),
        AppSchedulerLeaseState::Expired => (ProtoSchedulerLeaseState::Expired, "EXPIRED"),
    };
    ProtoSchedulerLeaseStateValue {
        value: proto as i32,
        code: code.to_owned(),
    }
}

pub(super) fn map_scheduler_retry_disposition(
    value: DomainSchedulerRetryDisposition,
) -> ProtoSchedulerRetryDispositionValue {
    let proto = match value {
        DomainSchedulerRetryDisposition::NoRetry => ProtoSchedulerRetryDisposition::NoRetry,
        DomainSchedulerRetryDisposition::RetryScheduled => {
            ProtoSchedulerRetryDisposition::RetryScheduled
        }
        DomainSchedulerRetryDisposition::DeadLettered => {
            ProtoSchedulerRetryDisposition::DeadLettered
        }
        DomainSchedulerRetryDisposition::RecoveryRequired => {
            ProtoSchedulerRetryDisposition::RecoveryRequired
        }
    };
    ProtoSchedulerRetryDispositionValue {
        value: proto as i32,
        code: value.as_str().to_owned(),
    }
}

pub(super) fn map_scheduler_health(
    value: AppSchedulerHealthState,
) -> (ProtoSchedulerHealthState, &'static str) {
    match value {
        AppSchedulerHealthState::Disabled => (ProtoSchedulerHealthState::Disabled, "DISABLED"),
        AppSchedulerHealthState::Healthy => (ProtoSchedulerHealthState::Healthy, "HEALTHY"),
        AppSchedulerHealthState::Degraded => (ProtoSchedulerHealthState::Degraded, "DEGRADED"),
        AppSchedulerHealthState::Stalled => (ProtoSchedulerHealthState::Stalled, "STALLED"),
        AppSchedulerHealthState::RecoveryRequired => (
            ProtoSchedulerHealthState::RecoveryRequired,
            "RECOVERY_REQUIRED",
        ),
    }
}

pub(super) fn map_scheduler_worker_state(
    value: AppSchedulerWorkerState,
) -> (ProtoSchedulerWorkerState, &'static str) {
    match value {
        AppSchedulerWorkerState::Disabled => (ProtoSchedulerWorkerState::Disabled, "DISABLED"),
        AppSchedulerWorkerState::Unavailable => {
            (ProtoSchedulerWorkerState::Unavailable, "UNAVAILABLE")
        }
        AppSchedulerWorkerState::Starting => (ProtoSchedulerWorkerState::Starting, "STARTING"),
        AppSchedulerWorkerState::Idle => (ProtoSchedulerWorkerState::Idle, "IDLE"),
        AppSchedulerWorkerState::Running => (ProtoSchedulerWorkerState::Running, "RUNNING"),
        AppSchedulerWorkerState::Throttled => (ProtoSchedulerWorkerState::Throttled, "THROTTLED"),
        AppSchedulerWorkerState::Stopping => (ProtoSchedulerWorkerState::Stopping, "STOPPING"),
        AppSchedulerWorkerState::Stopped => (ProtoSchedulerWorkerState::Stopped, "STOPPED"),
    }
}

pub(super) fn map_scheduler_input_error(_error: anyhow::Error) -> tonic::Status {
    tonic::Status::invalid_argument("invalid scheduler operation input")
}

pub(super) fn map_scheduler_app_error(error: anyhow::Error) -> tonic::Status {
    let message = error.to_string();
    if message.starts_with("scheduler queue limit")
        || message.starts_with("scheduler operator reason")
    {
        return tonic::Status::invalid_argument("invalid scheduler operation input");
    }
    tracing::warn!(
        reason_code = "scheduler.operations.failed",
        "scheduler operation failed"
    );
    tonic::Status::internal("scheduler operation failed")
}
