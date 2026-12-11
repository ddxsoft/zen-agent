#[allow(unused_imports)]
use super::*;
use crate::web_retrieval::{research_scope, unavailable_research_creation, WebResearchGrantView};
use zen_agent_domain::{InteractionDecision, InteractionId, InteractionKind, SessionId, UserId, WebResearchGrantLimits, WebResearchScope};
use zen_agent_ports::{SessionStorePort, WebResearchGrantStorePort};
use zen_agent_proto::control::{
    CreateWebResearchGrantRequest, GetWebResearchGrantRequest, RevokeWebResearchGrantRequest,
    WebResearchGrantReply,
    resolve_turn_interaction_request::Decision, GetPendingTurnInteractionReply,
    GetPendingTurnInteractionRequest, InteractionCapability, PendingTurnInteraction,
    ResolveTurnInteractionReply, ResolveTurnInteractionRequest,
    SetSessionPlanModeReply, SetSessionPlanModeRequest,
};

#[tonic::async_trait]
impl SessionControl for ControlPlaneGrpc {
    type WatchSessionEventsStream =
        Pin<Box<dyn Stream<Item = Result<WatchSessionEventsReply, tonic::Status>> + Send>>;

    async fn get_session_shell(
        &self,
        _request: tonic::Request<GetSessionShellRequest>,
    ) -> Result<tonic::Response<GetSessionShellReply>, tonic::Status> {
        let shell = self.shell.session_shell();
        Ok(tonic::Response::new(GetSessionShellReply {
            service_name: shell.service_name,
            phase: shell.phase,
            session_store_ready: shell.session_store_ready,
            supported_rpcs: shell.supported_rpcs,
        }))
    }

    async fn start_session(
        &self,
        request: tonic::Request<StartSessionRequest>,
    ) -> Result<tonic::Response<StartSessionReply>, tonic::Status> {
        let actor = self.resource_actor(&request)?;
        let working_directory = request.into_inner().working_directory;
        if let Some(actor) = actor {
            let workspace = self
                .team_ingress
                .workspace_files
                .as_ref()
                .ok_or_else(|| tonic::Status::unavailable("workspace unavailable"))?;
            let record = workspace
                .create_session(
                    &actor,
                    None,
                    (!working_directory.is_empty())
                        .then(|| PathBuf::from(working_directory))
                        .as_deref(),
                )
                .await
                .map_err(team_resource_error)?;
            if workspace.session_containers_enabled() {
                workspace
                    .prepare_session(&actor, &record.session_id, &[])
                    .await
                    .map_err(team_resource_error)?;
            }
            return Ok(tonic::Response::new(StartSessionReply {
                session_id: record.session_id.0.to_string(),
                lifecycle_state: record.lifecycle_state.as_str().into(),
                workspace_id: record.workspace_id,
                runtime_event_count: 1,
                last_event_type: "SessionStarted".into(),
                authorization_root: record.authorization_root.to_string_lossy().into_owned(),
                working_directory: record.working_directory.to_string_lossy().into_owned(),
            }));
        }
        let snapshot = self
            .app
            .session()
            .start_session_with_input(zen_agent_app::StartSessionInput {
                requested_working_directory: if working_directory.is_empty() {
                    None
                } else {
                    Some(std::path::PathBuf::from(working_directory))
                },
            })
            .await
            .map_err(map_start_session_error)?;
        Ok(tonic::Response::new(StartSessionReply {
            session_id: snapshot.session_id,
            lifecycle_state: snapshot.lifecycle_state,
            workspace_id: snapshot.workspace_id,
            runtime_event_count: snapshot.runtime_event_count as u64,
            last_event_type: snapshot.last_event_type.unwrap_or_default(),
            authorization_root: snapshot.authorization_root.to_string_lossy().to_string(),
            working_directory: snapshot.working_directory.to_string_lossy().to_string(),
        }))
    }

    async fn validate_session_resource_path(
        &self,
        request: tonic::Request<ValidateSessionResourcePathRequest>,
    ) -> Result<tonic::Response<ValidateSessionResourcePathReply>, tonic::Status> {
        if let Some(actor) = self.resource_actor(&request)? {
            self.require_resource_session(&actor, &request.get_ref().session_id)
                .await?;
        }
        let request = request.into_inner();
        let session = self
            .app
            .session()
            .get_session(request.session_id)
            .await
            .map_err(|_| tonic::Status::not_found("session not found"))?
            .ok_or_else(|| tonic::Status::not_found("session not found"))?;
        let candidate = PathBuf::from(request.candidate_path);
        if !candidate.is_absolute() {
            return Err(tonic::Status::invalid_argument(
                "session.resource_path.must_be_absolute",
            ));
        }
        let authorization_root = std::fs::canonicalize(&session.authorization_root)
            .map_err(|_| tonic::Status::internal("session authorization root unavailable"))?;
        let canonical_path = std::fs::canonicalize(candidate).map_err(|_| {
            tonic::Status::invalid_argument("session.resource_path.canonicalization_failed")
        })?;
        if !canonical_path.starts_with(&authorization_root) {
            return Err(tonic::Status::invalid_argument(
                "session.resource_path.outside_authorization_root",
            ));
        }

        Ok(tonic::Response::new(ValidateSessionResourcePathReply {
            canonical_path: canonical_path.to_string_lossy().to_string(),
        }))
    }

    async fn get_session(
        &self,
        request: tonic::Request<GetSessionRequest>,
    ) -> Result<tonic::Response<GetSessionReply>, tonic::Status> {
        let actor = self.resource_actor(&request)?;
        if let Some(actor) = actor.as_ref() {
            self.require_resource_session(actor, &request.get_ref().session_id)
                .await?;
        }
        let todo_scope = if let Some(actor) = actor {
            uuid::Uuid::parse_str(&request.get_ref().session_id).ok().map(|id| (SessionId(id), actor.user_id()))
        } else {
            local_interaction_session(self, &request, &request.get_ref().session_id).ok()
                .map(|session| (session, UserId::local_single_user()))
        };
        let snapshot = self
            .app
            .session()
            .get_session(request.into_inner().session_id)
            .await
            .map_err(internal_error)?;
        let Some(snapshot) = snapshot else {
            return Err(tonic::Status::not_found("session not found"));
        };
        let execution_todo = match todo_scope {
            Some((session, owner)) => self.app.execution_todo(&session, owner).await
                .map_err(map_interaction_error)?.map(|todo| zen_agent_proto::control::ExecutionTodo {
                    revision: todo.revision,
                    items: todo.items.into_iter().map(|item| zen_agent_proto::control::ExecutionTodoItem {
                        id: item.id, text: item.text, status: item.status.as_str().to_owned(),
                    }).collect(),
                }),
            None => None,
        };
        Ok(tonic::Response::new(GetSessionReply {
            session_id: snapshot.session_id,
            lifecycle_state: snapshot.lifecycle_state,
            workspace_id: snapshot.workspace_id,
            runtime_event_count: snapshot.runtime_event_count as u64,
            last_event_type: snapshot.last_event_type.unwrap_or_default(),
            latest_task_id: snapshot.latest_task_id.unwrap_or_default(),
            latest_task_lifecycle_state: snapshot.latest_task_lifecycle_state.unwrap_or_default(),
            latest_approval_request_id: snapshot.latest_approval_request_id.unwrap_or_default(),
            latest_approval_request_state: snapshot
                .latest_approval_request_state
                .unwrap_or_default(),
            latest_background_job_id: snapshot.latest_background_job_id.unwrap_or_default(),
            latest_background_job_state: snapshot.latest_background_job_state.unwrap_or_default(),
            authorization_root: snapshot.authorization_root.to_string_lossy().to_string(),
            working_directory: snapshot.working_directory.to_string_lossy().to_string(),
            execution_todo,
        }))
    }

    async fn get_web_research_grant(
        &self,
        request: tonic::Request<GetWebResearchGrantRequest>,
    ) -> Result<tonic::Response<WebResearchGrantReply>, tonic::Status> {
        let scope = grpc_research_scope(self, &request, &request.get_ref().session_id).await?;
        let now = time::OffsetDateTime::now_utc();
        let grant = self.provider_profiles.current_web_research_grant(&scope, now).await
            .map_err(internal_error)?;
        Ok(tonic::Response::new(WebResearchGrantReply {
            grant: grant.map(|grant| WebResearchGrantView::from_grant(grant, now))
                .transpose().map_err(internal_error)?.map(Into::into),
            creation_available: false,
        }))
    }

    async fn create_web_research_grant(
        &self,
        request: tonic::Request<CreateWebResearchGrantRequest>,
    ) -> Result<tonic::Response<WebResearchGrantReply>, tonic::Status> {
        grpc_research_scope(self, &request, &request.get_ref().session_id).await?;
        let request = request.into_inner();
        let defaults = WebResearchGrantLimits::default();
        Err(research_grpc_error(unavailable_research_creation(WebResearchGrantLimits {
            credit_cap: request.credit_cap.unwrap_or(defaults.credit_cap),
            call_cap: request.call_cap.unwrap_or(defaults.call_cap),
            ttl_minutes: request.ttl_minutes.unwrap_or(defaults.ttl_minutes),
            include_domains: request.include_domains,
            exclude_domains: request.exclude_domains,
            allow_advanced: request.allow_advanced,
        })))
    }

    async fn revoke_web_research_grant(
        &self,
        request: tonic::Request<RevokeWebResearchGrantRequest>,
    ) -> Result<tonic::Response<WebResearchGrantReply>, tonic::Status> {
        let scope = grpc_research_scope(self, &request, &request.get_ref().session_id).await?;
        let request = request.into_inner();
        let grant_id = uuid::Uuid::parse_str(&request.grant_id)
            .map_err(|_| tonic::Status::invalid_argument("retrieval.invalid_argument"))?;
        let now = time::OffsetDateTime::now_utc();
        let grant = self.provider_profiles.revoke_web_research_grant(
            &scope, grant_id, request.authorization_revision, now,
        ).await.map_err(research_grpc_error)?;
        Ok(tonic::Response::new(WebResearchGrantReply {
            grant: Some(WebResearchGrantView::from_grant(grant, now).map_err(internal_error)?.into()),
            creation_available: false,
        }))
    }

    async fn list_sessions(
        &self,
        request: tonic::Request<ListSessionsRequest>,
    ) -> Result<tonic::Response<ListSessionsReply>, tonic::Status> {
        let actor = self.resource_actor(&request)?;
        let request = request.into_inner();
        let status_filter =
            (!request.status_filter.trim().is_empty()).then_some(request.status_filter);
        let snapshot = if let Some(actor) = actor {
            let query = zen_agent_ports::SessionListQuery {
                limit: request.limit as usize,
                status_filter: status_filter
                    .as_deref()
                    .map(|v| match v.trim().to_ascii_uppercase().as_str() {
                        "IDLE" => Ok(zen_agent_domain::SessionLifecycleState::Idle),
                        "INTERRUPTED" => Ok(zen_agent_domain::SessionLifecycleState::Interrupted),
                        _ => Err(tonic::Status::invalid_argument("invalid status")),
                    })
                    .transpose()?,
            };
            let records = self
                .team_resources()
                .list_sessions(&actor, query, None)
                .await
                .map_err(team_resource_error)?;
            let mut items = Vec::with_capacity(records.len());
            for record in records {
                let snapshot = self
                    .app
                    .session()
                    .get_session(record.session_id.0.to_string())
                    .await
                    .map_err(team_resource_error)?
                    .ok_or_else(|| tonic::Status::not_found("resource not found"))?;
                items.push(zen_agent_app::SessionListItemSnapshot {
                    session_id: snapshot.session_id,
                    lifecycle_state: snapshot.lifecycle_state,
                    workspace_id: snapshot.workspace_id,
                    runtime_event_count: snapshot.runtime_event_count,
                    last_event_type: snapshot.last_event_type,
                    last_activity_at: record
                        .updated_at
                        .format(&time::format_description::well_known::Rfc3339)
                        .map_err(|_| tonic::Status::internal("resource unavailable"))?,
                    title_summary: String::new(),
                    authorization_root: snapshot.authorization_root,
                    working_directory: snapshot.working_directory,
                });
            }
            zen_agent_app::SessionListSnapshot { items }
        } else {
            self.app
                .session()
                .list_sessions(request.limit as usize, status_filter)
                .await
                .map_err(map_app_service_error)?
        };
        Ok(tonic::Response::new(ListSessionsReply {
            items: snapshot
                .items
                .into_iter()
                .map(|item| ListSessionItem {
                    session_id: item.session_id,
                    lifecycle_state: item.lifecycle_state,
                    workspace_id: item.workspace_id,
                    runtime_event_count: item.runtime_event_count as u64,
                    last_event_type: item.last_event_type.unwrap_or_default(),
                    last_activity_at: item.last_activity_at,
                    title_summary: item.title_summary,
                    authorization_root: item.authorization_root.to_string_lossy().to_string(),
                    working_directory: item.working_directory.to_string_lossy().to_string(),
                })
                .collect(),
        }))
    }

    async fn submit_prompt(
        &self,
        request: tonic::Request<SubmitPromptRequest>,
    ) -> Result<tonic::Response<SubmitPromptReply>, tonic::Status> {
        let observed_peer = request
            .extensions()
            .get::<tonic::transport::server::TcpConnectInfo>()
            .and_then(|info| info.remote_addr);
        let ingress = if let Some(actor) = self.resource_actor(&request)? {
            self.require_resource_session(&actor, &request.get_ref().session_id)
                .await?;
            zen_agent_app::TrustedIngressContext::remote_http()
                .with_actor(actor)
                .map_err(internal_error)?
        } else {
            zen_agent_app::TrustedIngressContext::local_loopback_control_plane(
                self.control_plane_listener,
                observed_peer,
            )
            .unwrap_or_else(|_| zen_agent_app::TrustedIngressContext::unclassified_control_plane())
            .with_interaction_capabilities(interaction_capabilities(&request.get_ref().interaction_capabilities)?)
        };
        submit_prompt_with_ingress(self, request.into_inner(), ingress).await
    }

    async fn get_pending_turn_interaction(
        &self,
        request: tonic::Request<GetPendingTurnInteractionRequest>,
    ) -> Result<tonic::Response<GetPendingTurnInteractionReply>, tonic::Status> {
        let session = local_interaction_session(self, &request, &request.get_ref().session_id)?;
        let interaction = self.app.pending_turn_interaction(&session, UserId::local_single_user())
            .await.map_err(map_interaction_error)?;
        let interaction = interaction.map(|interaction| -> anyhow::Result<_> {
            Ok(PendingTurnInteraction {
                interaction_id: interaction.interaction_id.0.to_string(),
                session_id: interaction.binding.session_id.0.to_string(),
                task_id: interaction.binding.task_id.0.to_string(),
                turn_id: interaction.binding.turn_id,
                tool_call_id: interaction.binding.tool_call_id,
                kind: match interaction.kind {
                    InteractionKind::Question => InteractionCapability::Question,
                    InteractionKind::PlanReview => InteractionCapability::PlanReview,
                } as i32,
                revision: interaction.revision,
                expires_at: interaction.expires_at.format(&time::format_description::well_known::Rfc3339)?,
                payload_json: interaction.payload.to_string(),
            })
        }).transpose().map_err(map_interaction_error)?;
        Ok(tonic::Response::new(GetPendingTurnInteractionReply { interaction }))
    }

    async fn set_session_plan_mode(
        &self,
        request: tonic::Request<SetSessionPlanModeRequest>,
    ) -> Result<tonic::Response<SetSessionPlanModeReply>, tonic::Status> {
        let session = local_interaction_session(self, &request, &request.get_ref().session_id)?;
        self.app.pending_turn_interaction(&session, UserId::local_single_user())
            .await.map_err(map_interaction_error)?;
        let enabled = request.into_inner().enabled;
        self.app.set_session_plan_mode(&session, enabled).await.map_err(map_interaction_error)?;
        Ok(tonic::Response::new(SetSessionPlanModeReply { enabled }))
    }

    async fn resolve_turn_interaction(
        &self,
        request: tonic::Request<ResolveTurnInteractionRequest>,
    ) -> Result<tonic::Response<ResolveTurnInteractionReply>, tonic::Status> {
        let session = local_interaction_session(self, &request, &request.get_ref().session_id)?;
        let request = request.into_inner();
        let id = InteractionId(uuid::Uuid::parse_str(&request.interaction_id)
            .map_err(|_| tonic::Status::not_found("resource not found"))?);
        let decision = match request.decision.ok_or_else(|| tonic::Status::invalid_argument("interaction.invalid_decision"))? {
            Decision::ChooseOption(value) => InteractionDecision::ChooseOption { option_id: value.option_id },
            Decision::AnswerText(value) => InteractionDecision::AnswerText { text: value.text },
            Decision::ApprovePlan(value) => InteractionDecision::ApprovePlan { plan_id: value.plan_id, plan_revision: value.plan_revision, digest: value.digest },
            Decision::ReturnPlan(value) => InteractionDecision::ReturnPlan { plan_id: value.plan_id, plan_revision: value.plan_revision, digest: value.digest, feedback: value.feedback },
            Decision::CancelInteraction(_) => InteractionDecision::CancelInteraction,
        };
        self.app.resolve_turn_interaction(&session, UserId::local_single_user(), &id, request.expected_revision, decision)
            .await.map_err(map_interaction_error)?;
        Ok(tonic::Response::new(ResolveTurnInteractionReply {}))
    }

    async fn submit_acp_prompt(
        &self,
        request: tonic::Request<SubmitPromptRequest>,
    ) -> Result<tonic::Response<SubmitPromptReply>, tonic::Status> {
        submit_prompt_with_ingress(
            self,
            request.into_inner(),
            zen_agent_app::TrustedIngressContext::acp_bridge(),
        )
        .await
    }

    async fn interrupt_session(
        &self,
        request: tonic::Request<InterruptSessionRequest>,
    ) -> Result<tonic::Response<InterruptSessionReply>, tonic::Status> {
        let reply = self
            .app
            .session()
            .interrupt_session(request.into_inner().session_id)
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(InterruptSessionReply {
            session_id: reply.session_id,
            lifecycle_state: reply.lifecycle_state,
            workspace_id: reply.workspace_id,
            runtime_event_count: reply.runtime_event_count as u64,
            last_event_type: reply.last_event_type.unwrap_or_default(),
            authorization_root: reply.authorization_root.to_string_lossy().to_string(),
            working_directory: reply.working_directory.to_string_lossy().to_string(),
        }))
    }

    async fn cancel_turn(
        &self,
        request: tonic::Request<CancelTurnRequest>,
    ) -> Result<tonic::Response<CancelTurnReply>, tonic::Status> {
        let request = request.into_inner();
        let reply = self
            .app
            .session()
            .cancel_turn(zen_agent_app::CancelTurnInput {
                session_id: request.session_id,
                turn_id: request.turn_id,
                reason: request.reason,
                request_id: request.request_id,
            })
            .await
            .map_err(map_cancel_turn_error)?;

        Ok(tonic::Response::new(CancelTurnReply {
            session_id: reply.session_id,
            turn_id: reply.turn_id,
            outcome: match reply.outcome {
                zen_agent_app::CancelTurnOutcome::Accepted => {
                    ProtoCancelTurnOutcome::Accepted as i32
                }
                zen_agent_app::CancelTurnOutcome::AlreadyCancelling => {
                    ProtoCancelTurnOutcome::AlreadyCancelling as i32
                }
                zen_agent_app::CancelTurnOutcome::AlreadyTerminal => {
                    ProtoCancelTurnOutcome::AlreadyTerminal as i32
                }
                zen_agent_app::CancelTurnOutcome::NotFound => {
                    ProtoCancelTurnOutcome::NotFound as i32
                }
            },
            terminal_state: reply.terminal_state.unwrap_or_default(),
            last_event_sequence: reply.last_event_sequence,
        }))
    }

    async fn resume_session(
        &self,
        request: tonic::Request<ResumeSessionRequest>,
    ) -> Result<tonic::Response<ResumeSessionReply>, tonic::Status> {
        let reply = self
            .app
            .session()
            .resume_session(request.into_inner().session_id)
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(ResumeSessionReply {
            session_id: reply.session_id,
            lifecycle_state: reply.lifecycle_state,
            workspace_id: reply.workspace_id,
            runtime_event_count: reply.runtime_event_count as u64,
            last_event_type: reply.last_event_type.unwrap_or_default(),
            authorization_root: reply.authorization_root.to_string_lossy().to_string(),
            working_directory: reply.working_directory.to_string_lossy().to_string(),
        }))
    }

    async fn get_session_transcript(
        &self,
        request: tonic::Request<GetSessionTranscriptRequest>,
    ) -> Result<tonic::Response<GetSessionTranscriptReply>, tonic::Status> {
        if let Some(actor) = self.resource_actor(&request)? {
            self.require_resource_session(&actor, &request.get_ref().session_id)
                .await?;
        }
        let snapshot = self
            .app
            .session()
            .get_session_transcript(request.into_inner().session_id)
            .await
            .map_err(map_app_service_error)?;

        Ok(tonic::Response::new(GetSessionTranscriptReply {
            session_id: snapshot.session_id,
            items: snapshot
                .items
                .into_iter()
                .map(|item| TranscriptItem {
                    sequence_no: item.sequence_no as u64,
                    role: item.role,
                    text: item.text,
                    source_event_type: item.source_event_type,
                    recorded_at: item.recorded_at,
                })
                .collect(),
            runtime_event_count: snapshot.runtime_event_count as u64,
            last_event_type: snapshot.last_event_type.unwrap_or_default(),
        }))
    }

    async fn watch_session_events(
        &self,
        request: tonic::Request<WatchSessionEventsRequest>,
    ) -> Result<tonic::Response<Self::WatchSessionEventsStream>, tonic::Status> {
        let actor = self.resource_actor(&request)?;
        let stream_token = if actor.is_some() {
            let bearer = request
                .metadata()
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix("Bearer "))
                .ok_or_else(|| tonic::Status::unauthenticated("invalid_token"))?;
            Some(crate::team_auth::TeamTokenHash(
                zen_agent_app::team_auth::credential_hash(bearer),
            ))
        } else {
            None
        };
        if let Some(actor) = &actor {
            self.require_resource_session(actor, &request.get_ref().session_id)
                .await?;
        }
        let resource_store = self.provider_profiles.clone();
        let request = request.into_inner();
        let session_id = request.session_id;
        let after_sequence_no = request.after_sequence_no as i64;
        let requested_after_sequence_no = request.after_sequence_no;
        let replay_limit = if request.replay_limit == 0 {
            256usize
        } else {
            (request.replay_limit as usize).clamp(1, 512)
        };

        let snapshot = self
            .app
            .session()
            .get_session(session_id.clone())
            .await
            .map_err(map_app_service_error)?
            .ok_or_else(|| tonic::Status::not_found("session not found"))?;

        if requested_after_sequence_no > snapshot.runtime_event_count as u64 {
            let payload_json = format!(
                "{{\"requested_after_sequence_no\":{},\"latest_sequence_no\":{},\"reason\":\"requested cursor is beyond latest session runtime event\"}}",
                requested_after_sequence_no, snapshot.runtime_event_count
            );
            let reply = WatchSessionEventsReply {
                session_id,
                sequence_no: snapshot.runtime_event_count as u64,
                event_type: "WatchCursorOutOfRange".to_owned(),
                payload_json,
                recorded_at: OffsetDateTime::now_utc()
                    .format(&time::format_description::well_known::Rfc3339)
                    .map_err(|error| internal_error(error.into()))?,
                requested_after_sequence_no,
                latest_sequence_no: snapshot.runtime_event_count as u64,
                replay_kind: "CURSOR_OUT_OF_RANGE".to_owned(),
                stream_terminal: true,
            };
            return Ok(tonic::Response::new(
                Box::pin(tokio_stream::iter(vec![Ok(reply)])) as Self::WatchSessionEventsStream,
            ));
        }

        let runner = self.app.session_event_watch_runner();
        let mut event_rx = self.provider_profiles.subscribe_runtime_events();
        let mut revocation_rx = self.provider_profiles.subscribe_revocations();
        let watched_session_id = uuid::Uuid::parse_str(&session_id)
            .ok()
            .map(zen_agent_domain::SessionId);
        let (tx, rx) = mpsc::channel(16);

        tokio::spawn(async move {
            let mut last_seen = after_sequence_no;
            let mut caught_up_once = false;

            loop {
                if let Some(actor) = &actor {
                    if let Some(token) = &stream_token {
                        if token.require_current(&resource_store, actor).await.is_err() {
                            let _ = tx
                                .send(Err(tonic::Status::unauthenticated("invalid_token")))
                                .await;
                            return;
                        }
                    }
                    let resources = zen_agent_app::team_resources::TeamResourceService::new(
                        Arc::new(resource_store.clone()),
                    );
                    let id =
                        zen_agent_domain::SessionId(match uuid::Uuid::parse_str(&session_id) {
                            Ok(id) => id,
                            Err(_) => return,
                        });
                    if !resources
                        .get_session(actor, &id)
                        .await
                        .is_ok_and(|record| record.is_some())
                    {
                        let _ = tx
                            .send(Err(tonic::Status::permission_denied(
                                "resource not permitted",
                            )))
                            .await;
                        return;
                    }
                }
                let latest_sequence_no = match runner.get_session(session_id.clone()).await {
                    Ok(Some(session)) => session.runtime_event_count as u64,
                    Ok(None) => {
                        let _ = tx
                            .send(Err(tonic::Status::not_found("session not found")))
                            .await;
                        return;
                    }
                    Err(error) => {
                        let _ = tx.send(Err(map_app_service_error(error))).await;
                        return;
                    }
                };
                let events = if let Some(actor) = &actor {
                    let resources = zen_agent_app::team_resources::TeamResourceService::new(
                        Arc::new(resource_store.clone()),
                    );
                    let id = zen_agent_domain::SessionId(
                        uuid::Uuid::parse_str(&session_id).expect("validated session"),
                    );
                    resources
                        .events(actor, &id, last_seen, replay_limit)
                        .await
                        .and_then(|records| {
                            records
                                .into_iter()
                                .map(|record| {
                                    Ok(zen_agent_app::RuntimeEventDeltaSnapshot {
                                        sequence_no: record.sequence_no,
                                        event_kind: record.event_kind.as_str().into(),
                                        payload_json: record.payload_json,
                                        recorded_at: record.recorded_at.format(
                                            &time::format_description::well_known::Rfc3339,
                                        )?,
                                    })
                                })
                                .collect()
                        })
                } else {
                    runner
                        .list_runtime_events_after_bounded(
                            session_id.clone(),
                            last_seen,
                            replay_limit,
                        )
                        .await
                };
                match events {
                    Ok(events) => {
                        let had_events = !events.is_empty();
                        if !had_events {
                            caught_up_once = true;
                        }
                        for event in events {
                            last_seen = event.sequence_no;
                            let replay_kind = if caught_up_once { "LIVE" } else { "REPLAY" };
                            let Ok(permit) = tx.reserve().await else {
                                return;
                            };
                            if let (Some(actor), Some(token)) = (&actor, &stream_token) {
                                let resources =
                                    zen_agent_app::team_resources::TeamResourceService::new(
                                        Arc::new(resource_store.clone()),
                                    );
                                let id = zen_agent_domain::SessionId(
                                    uuid::Uuid::parse_str(&session_id).expect("validated session"),
                                );
                                if token.require_current(&resource_store, actor).await.is_err()
                                    || !resources
                                        .get_session(actor, &id)
                                        .await
                                        .is_ok_and(|s| s.is_some())
                                {
                                    permit.send(Err(tonic::Status::permission_denied(
                                        "resource not permitted",
                                    )));
                                    return;
                                }
                            }
                            permit.send(Ok(WatchSessionEventsReply {
                                session_id: session_id.clone(),
                                sequence_no: event.sequence_no as u64,
                                event_type: event.event_kind,
                                payload_json: event.payload_json,
                                recorded_at: event.recorded_at,
                                requested_after_sequence_no,
                                latest_sequence_no,
                                replay_kind: replay_kind.to_owned(),
                                stream_terminal: false,
                            }));
                        }
                        if had_events && last_seen >= latest_sequence_no as i64 {
                            caught_up_once = true;
                        }
                    }
                    Err(error) => {
                        let _ = tx.send(Err(map_app_service_error(error))).await;
                        return;
                    }
                }

                let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
                loop {
                    tokio::select! {
                        _ = tx.closed() => return,
                        _ = tokio::time::sleep_until(deadline) => break,
                        rev = revocation_rx.recv() => {
                            match rev {
                                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break,
                                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                            }
                        }
                        notice = event_rx.recv() => {
                            match notice {
                                Ok(zen_agent_adapters::RuntimeEventNotice::Session(sid))
                                    if watched_session_id.as_ref() == Some(&sid) => break,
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
            Box::pin(ReceiverStream::new(rx)) as Self::WatchSessionEventsStream
        ))
    }
}

pub(super) async fn grpc_research_scope<T>(
    grpc: &ControlPlaneGrpc,
    request: &tonic::Request<T>,
    session: &str,
) -> Result<WebResearchScope, tonic::Status> {
    let not_found = || tonic::Status::not_found("resource not found");
    let record = if let Some(actor) = grpc.resource_actor(request)? {
        let id = SessionId(uuid::Uuid::parse_str(session).map_err(|_| not_found())?);
        grpc.team_resources().get_session(&actor, &id).await.map_err(team_resource_error)?
    } else {
        let id = local_interaction_session(grpc, request, session)?;
        grpc.provider_profiles.get_session(&id).await.map_err(internal_error)?
            .filter(|session| session.owner_id == UserId::local_single_user())
    };
    record.as_ref().map(research_scope).ok_or_else(not_found)
}

fn research_grpc_error(error: anyhow::Error) -> tonic::Status {
    match error.to_string().as_str() {
        "retrieval.invalid_argument" => tonic::Status::invalid_argument("retrieval.invalid_argument"),
        "web.actor_mismatch" => tonic::Status::not_found("resource not found"),
        "web.grant_revoked" => tonic::Status::aborted("web.grant_revoked"),
        "web.research_interaction_unavailable" => tonic::Status::failed_precondition("web.research_interaction_unavailable"),
        _ => internal_error(error),
    }
}

fn interaction_capabilities(capabilities: &[i32]) -> Result<Vec<InteractionKind>, tonic::Status> {
    let mut granted = Vec::new();
    for capability in capabilities {
        let kind = match InteractionCapability::try_from(*capability) {
            Ok(InteractionCapability::Question) => InteractionKind::Question,
            Ok(InteractionCapability::PlanReview) => InteractionKind::PlanReview,
            _ => return Err(tonic::Status::invalid_argument("interaction.invalid_capability")),
        };
        if !granted.contains(&kind) {
            granted.push(kind);
        }
    }
    Ok(granted)
}

fn local_interaction_session<T>(grpc: &ControlPlaneGrpc, request: &tonic::Request<T>, session: &str) -> Result<SessionId, tonic::Status> {
    if grpc.resource_actor(request)?.is_some() {
        return Err(tonic::Status::not_found("resource not found"));
    }
    let peer = request.extensions().get::<tonic::transport::server::TcpConnectInfo>()
        .and_then(|info| info.remote_addr);
    zen_agent_app::TrustedIngressContext::local_loopback_control_plane(grpc.control_plane_listener, peer)
        .map_err(|_| tonic::Status::not_found("resource not found"))?;
    Ok(SessionId(uuid::Uuid::parse_str(session).map_err(|_| tonic::Status::not_found("resource not found"))?))
}

fn map_interaction_error(error: anyhow::Error) -> tonic::Status {
    match error.to_string().as_str() {
        "team.resource.not_found" => tonic::Status::not_found("resource not found"),
        "interaction.revision_conflict" => tonic::Status::aborted("interaction.revision_conflict"),
        "interaction.plan_review_pending" => tonic::Status::aborted("interaction.plan_review_pending"),
        "interaction.invalid_decision" => tonic::Status::invalid_argument("interaction.invalid_decision"),
        _ => internal_error(error),
    }
}
