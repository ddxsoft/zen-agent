#[allow(unused_imports)]
use super::*;

#[tonic::async_trait]
impl MemoryEvidenceControl for ControlPlaneGrpc {
    async fn list_memory_evidence(
        &self,
        request: tonic::Request<ListMemoryEvidenceRequest>,
    ) -> Result<tonic::Response<ListMemoryEvidenceReply>, tonic::Status> {
        let request = request.into_inner();
        if request.workspace_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("workspace_id is required"));
        }

        let limit = limit_or_default(request.limit, 20);
        let chunks = match request.scope.as_str() {
            "GOAL" => {
                if request.goal_id.trim().is_empty() {
                    return Err(tonic::Status::invalid_argument(
                        "goal_id is required for GOAL scope",
                    ));
                }
                let Some(goal) = self
                    .app
                    .stewardship()
                    .get_stewardship_goal(&request.goal_id)
                    .await
                    .map_err(map_stewardship_error)?
                else {
                    return Ok(tonic::Response::new(ListMemoryEvidenceReply {
                        chunks: Vec::new(),
                    }));
                };
                if goal.workspace_id != request.workspace_id {
                    return Err(tonic::Status::invalid_argument(
                        "goal does not belong to workspace_id",
                    ));
                }
                self.app
                    .memory()
                    .list_memory_evidence_for_goal(request.goal_id, limit)
                    .await
                    .map_err(map_app_service_error)?
            }
            "SESSION" => {
                if request.session_id.trim().is_empty() {
                    return Err(tonic::Status::invalid_argument(
                        "session_id is required for SESSION scope",
                    ));
                }
                let Some(session) = self
                    .app
                    .session()
                    .get_session(request.session_id.clone())
                    .await
                    .map_err(map_app_service_error)?
                else {
                    return Ok(tonic::Response::new(ListMemoryEvidenceReply {
                        chunks: Vec::new(),
                    }));
                };
                if session.workspace_id != request.workspace_id {
                    return Err(tonic::Status::invalid_argument(
                        "session does not belong to workspace_id",
                    ));
                }
                self.app
                    .memory()
                    .list_memory_evidence_for_session(request.session_id, limit)
                    .await
                    .map_err(map_app_service_error)?
            }
            "WORKSPACE" => self
                .app
                .memory()
                .list_memory_evidence_for_workspace(request.workspace_id, limit)
                .await
                .map_err(map_app_service_error)?,
            other => {
                return Err(tonic::Status::invalid_argument(format!(
                    "unsupported memory evidence scope: {other}"
                )));
            }
        };

        Ok(tonic::Response::new(ListMemoryEvidenceReply {
            chunks: chunks
                .into_iter()
                .map(map_memory_evidence_snapshot)
                .collect(),
        }))
    }

    async fn recall_memory_on_demand(
        &self,
        request: tonic::Request<RecallMemoryOnDemandRequest>,
    ) -> Result<tonic::Response<RecallMemoryOnDemandReply>, tonic::Status> {
        let request = request.into_inner();
        let projection = self
            .app
            .memory()
            .recall_memory_on_demand(zen_agent_app::MemoryOnDemandRecallInput {
                workspace_id: request.workspace_id,
                session_id: request.session_id,
                query_text: request.query_text,
                scopes: request.scopes,
                limit: request.limit as usize,
                min_score: request.min_score,
                external_scope: None,
                char_budget: request.char_budget.unwrap_or(4096) as usize,
            })
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(RecallMemoryOnDemandReply {
            state: projection.state,
            reason: projection.reason,
            summary: projection.summary,
            citations: projection
                .citations
                .into_iter()
                .map(map_memory_recall_citation_snapshot)
                .collect(),
            rendered_chars: projection.rendered_chars as u64,
            adapter_path: projection.adapter_path,
            candidate_count: projection.candidate_count,
            scored_count: projection.scored_count,
            post_min_score_count: projection.post_min_score_count,
            selected_count: projection.selected_count,
            zero_match_bucket: projection.zero_match_bucket,
            degraded_reason: projection.degraded_reason,
            top_result_breakdown: projection.top_result_breakdown,
        }))
    }

    async fn get_memory_quality(
        &self,
        request: tonic::Request<GetMemoryQualityRequest>,
    ) -> Result<tonic::Response<GetMemoryQualityReply>, tonic::Status> {
        let request = request.into_inner();
        if request.workspace_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("workspace_id is required"));
        }

        let snapshot = self
            .app
            .memory()
            .inspect_memory_quality(&request.workspace_id)
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(GetMemoryQualityReply {
            snapshot: Some(map_memory_quality_snapshot(snapshot)),
        }))
    }

    async fn list_memory_importance(
        &self,
        request: tonic::Request<ListMemoryImportanceRequest>,
    ) -> Result<tonic::Response<ListMemoryImportanceReply>, tonic::Status> {
        let request = request.into_inner();
        if request.workspace_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("workspace_id is required"));
        }

        let review_state = request.review_state.trim().to_ascii_lowercase();
        let limit = if request.limit == 0 {
            20
        } else {
            request.limit
        };
        let records = self
            .app
            .memory()
            .list_latest_memory_importance(&request.workspace_id, limit)
            .await
            .map_err(map_app_service_error)?;
        let records = records
            .into_iter()
            .filter(|record| {
                review_state.is_empty() || record.review_state.as_str() == review_state.as_str()
            })
            .map(map_memory_importance_snapshot)
            .collect();

        Ok(tonic::Response::new(ListMemoryImportanceReply { records }))
    }

    async fn commit_memory_importance(
        &self,
        request: tonic::Request<CommitMemoryImportanceRequest>,
    ) -> Result<tonic::Response<CommitMemoryImportanceReply>, tonic::Status> {
        let request = request.into_inner();
        if request.workspace_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("workspace_id is required"));
        }
        if request.memory_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("memory_id is required"));
        }

        let record = self
            .app
            .memory()
            .commit_memory_importance(
                request.workspace_id,
                request.memory_id,
                request.operator_note,
            )
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(CommitMemoryImportanceReply {
            record: Some(map_memory_importance_snapshot(record)),
        }))
    }

    async fn override_memory_importance(
        &self,
        request: tonic::Request<OverrideMemoryImportanceRequest>,
    ) -> Result<tonic::Response<OverrideMemoryImportanceReply>, tonic::Status> {
        let request = request.into_inner();
        if request.workspace_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("workspace_id is required"));
        }
        if request.memory_id.trim().is_empty() {
            return Err(tonic::Status::invalid_argument("memory_id is required"));
        }
        let tag = parse_memory_importance_tag(&request.tag)?;
        let signal = memory_importance_signal_for_tag(tag);
        let record = self
            .app
            .memory()
            .override_memory_importance(
                request.workspace_id,
                request.memory_id,
                tag,
                signal,
                request.operator_note,
            )
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(OverrideMemoryImportanceReply {
            record: Some(map_memory_importance_snapshot(record)),
        }))
    }
}
