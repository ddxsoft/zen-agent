use std::error::Error;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_stream::{wrappers::TcpListenerStream, Stream};
use tonic::{transport::Server, Request, Response, Status};
use zen_agent_client::snapshots::RuntimeEventSnapshot;
use zen_agent_proto::control::{
    approval_control_server::{ApprovalControl, ApprovalControlServer},
    session_control_server::{SessionControl, SessionControlServer},
    ApprovalScopeValue, CancelTurnReply, CancelTurnRequest, GetSessionReply, GetSessionRequest,
    GetSessionShellReply, GetSessionShellRequest, GetSessionTranscriptReply,
    GetSessionTranscriptRequest, InterruptSessionReply, InterruptSessionRequest,
    ListRememberedApprovalsReply, ListRememberedApprovalsRequest, ListSessionsReply,
    ListSessionsRequest, RespondApprovalReply, RespondApprovalRequest, ResumeSessionReply,
    ResumeSessionRequest, RevokeRememberedApprovalReply, RevokeRememberedApprovalRequest,
    StartSessionReply, StartSessionRequest, SubmitPromptReply, SubmitPromptRequest, TranscriptItem,
    ValidateSessionResourcePathReply, ValidateSessionResourcePathRequest, WatchSessionEventsReply,
    WatchSessionEventsRequest,
};
use zen_agent_tui_app::app::{
    reduce, Action, AppState, ApprovalAction, ApprovalDecision, ApprovalPosture, ServiceAction,
    TerminalAction, WatchMode,
};
use zen_agent_tui_app::effect::{
    Effect, EffectCompletion, EffectFailureCode, EffectHandler, EffectId, EffectKind, EffectResult,
    EffectScope, TypedClientEffectHandler,
};
use zen_agent_tui_app::runtime::{
    classify_safe_runtime_event, ScopedServiceBatch, SequenceOutcome, SequenceProcessor,
};

const SESSION_ID: &str = "session-1";
const REQUEST_ID: &str = "approval-request-42";

#[derive(Clone, Default)]
struct ApprovalGrpcService {
    requests: Arc<Mutex<Vec<RespondApprovalRequest>>>,
    fail_response: bool,
}

#[tonic::async_trait]
impl ApprovalControl for ApprovalGrpcService {
    async fn get_approval_decision_summary(
        &self,
        _: tonic::Request<zen_agent_proto::control::GetApprovalDecisionSummaryRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::GetApprovalDecisionSummaryReply>, tonic::Status> {
        Err(tonic::Status::unimplemented("not used by owner approval fixture"))
    }

    async fn respond_approval(
        &self,
        request: Request<RespondApprovalRequest>,
    ) -> Result<Response<RespondApprovalReply>, Status> {
        let request = request.into_inner();
        self.requests.lock().unwrap().push(request.clone());
        if self.fail_response {
            return Err(Status::internal("private transport detail"));
        }
        Ok(Response::new(RespondApprovalReply {
            approval_request_id: request.approval_request_id,
            approval_state: request.decision,
            session_id: SESSION_ID.to_owned(),
            effective_scope: request.approval_scope,
            ..Default::default()
        }))
    }

    async fn list_remembered_approvals(
        &self,
        _: Request<ListRememberedApprovalsRequest>,
    ) -> Result<Response<ListRememberedApprovalsReply>, Status> {
        Err(Status::unimplemented("unused"))
    }

    async fn revoke_remembered_approval(
        &self,
        _: Request<RevokeRememberedApprovalRequest>,
    ) -> Result<Response<RevokeRememberedApprovalReply>, Status> {
        Err(Status::unimplemented("unused"))
    }
}

#[tonic::async_trait]
impl SessionControl for ApprovalGrpcService {

    async fn get_web_research_grant(
        &self,
        _: tonic::Request<zen_agent_proto::control::GetWebResearchGrantRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::WebResearchGrantReply>, tonic::Status> {
        Err(tonic::Status::unimplemented("web research grants"))
    }

    async fn create_web_research_grant(
        &self,
        _: tonic::Request<zen_agent_proto::control::CreateWebResearchGrantRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::WebResearchGrantReply>, tonic::Status> {
        Err(tonic::Status::unimplemented("web research grants"))
    }

    async fn revoke_web_research_grant(
        &self,
        _: tonic::Request<zen_agent_proto::control::RevokeWebResearchGrantRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::WebResearchGrantReply>, tonic::Status> {
        Err(tonic::Status::unimplemented("web research grants"))
    }

    async fn set_session_plan_mode(
        &self,
        _: tonic::Request<zen_agent_proto::control::SetSessionPlanModeRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::SetSessionPlanModeReply>, tonic::Status> {
        Err(tonic::Status::unimplemented("plan mode test server"))
    }

    async fn get_pending_turn_interaction(
        &self,
        _: tonic::Request<zen_agent_proto::control::GetPendingTurnInteractionRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::GetPendingTurnInteractionReply>, tonic::Status> {
        Err(tonic::Status::unimplemented("turn interactions"))
    }

    async fn resolve_turn_interaction(
        &self,
        _: tonic::Request<zen_agent_proto::control::ResolveTurnInteractionRequest>,
    ) -> Result<tonic::Response<zen_agent_proto::control::ResolveTurnInteractionReply>, tonic::Status> {
        Err(tonic::Status::unimplemented("turn interactions"))
    }
    type WatchSessionEventsStream =
        Pin<Box<dyn Stream<Item = Result<WatchSessionEventsReply, Status>> + Send>>;

    async fn get_session_transcript(
        &self,
        _: Request<GetSessionTranscriptRequest>,
    ) -> Result<Response<GetSessionTranscriptReply>, Status> {
        Ok(Response::new(GetSessionTranscriptReply {
            session_id: SESSION_ID.to_owned(),
            items: vec![TranscriptItem {
                sequence_no: 7,
                role: "assistant".to_owned(),
                text: if self.fail_response {
                    "Assistant turn failed: tool execution failed"
                } else {
                    "approval resolved"
                }
                .to_owned(),
                source_event_type: if self.fail_response {
                    "AssistantTurnFailed"
                } else {
                    "AssistantMessage"
                }
                .to_owned(),
                recorded_at: "2026-08-09T00:00:00Z".to_owned(),
            }],
            runtime_event_count: 7,
            last_event_type: "AssistantMessage".to_owned(),
        }))
    }

    async fn watch_session_events(
        &self,
        _: Request<WatchSessionEventsRequest>,
    ) -> Result<Response<Self::WatchSessionEventsStream>, Status> {
        Ok(Response::new(Box::pin(tokio_stream::empty())))
    }

    async fn submit_prompt(
        &self,
        _: Request<SubmitPromptRequest>,
    ) -> Result<Response<SubmitPromptReply>, Status> {
        Err(Status::unimplemented("unused"))
    }
    async fn submit_acp_prompt(
        &self,
        _: Request<SubmitPromptRequest>,
    ) -> Result<Response<SubmitPromptReply>, Status> {
        Err(Status::unimplemented("unused"))
    }
    async fn start_session(
        &self,
        _: Request<StartSessionRequest>,
    ) -> Result<Response<StartSessionReply>, Status> {
        Err(Status::unimplemented("unused"))
    }
    async fn get_session_shell(
        &self,
        _: Request<GetSessionShellRequest>,
    ) -> Result<Response<GetSessionShellReply>, Status> {
        Err(Status::unimplemented("unused"))
    }
    async fn validate_session_resource_path(
        &self,
        _: Request<ValidateSessionResourcePathRequest>,
    ) -> Result<Response<ValidateSessionResourcePathReply>, Status> {
        Err(Status::unimplemented("unused"))
    }
    async fn get_session(
        &self,
        _: Request<GetSessionRequest>,
    ) -> Result<Response<GetSessionReply>, Status> {
        Err(Status::unimplemented("unused"))
    }
    async fn list_sessions(
        &self,
        _: Request<ListSessionsRequest>,
    ) -> Result<Response<ListSessionsReply>, Status> {
        Err(Status::unimplemented("unused"))
    }
    async fn interrupt_session(
        &self,
        _: Request<InterruptSessionRequest>,
    ) -> Result<Response<InterruptSessionReply>, Status> {
        Err(Status::unimplemented("unused"))
    }
    async fn cancel_turn(
        &self,
        _: Request<CancelTurnRequest>,
    ) -> Result<Response<CancelTurnReply>, Status> {
        Err(Status::unimplemented("unused"))
    }
    async fn resume_session(
        &self,
        _: Request<ResumeSessionRequest>,
    ) -> Result<Response<ResumeSessionReply>, Status> {
        Err(Status::unimplemented("unused"))
    }
}

struct GrpcFixture {
    endpoint: String,
    requests: Arc<Mutex<Vec<RespondApprovalRequest>>>,
    server: tokio::task::JoinHandle<Result<(), tonic::transport::Error>>,
}

impl GrpcFixture {
    async fn start() -> Result<Self, Box<dyn Error>> {
        Self::start_with_failure(false).await
    }

    async fn start_with_failure(fail_response: bool) -> Result<Self, Box<dyn Error>> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let endpoint = format!("http://{}", listener.local_addr()?);
        let service = ApprovalGrpcService {
            fail_response,
            ..Default::default()
        };
        let requests = service.requests.clone();
        let server = tokio::spawn(async move {
            Server::builder()
                .add_service(ApprovalControlServer::new(service.clone()))
                .add_service(SessionControlServer::new(service))
                .serve_with_incoming(TcpListenerStream::new(listener))
                .await
        });
        Ok(Self {
            endpoint,
            requests,
            server,
        })
    }

    async fn respond(&self, id: u64, decision: ApprovalDecision) -> EffectCompletion {
        let handler = TypedClientEffectHandler::new(self.endpoint.clone());
        let (service_tx, _service_rx) = mpsc::channel(1);
        handler
            .run(
                Effect::new(
                    EffectId(id),
                    scope(),
                    EffectKind::RespondApproval {
                        session_id: SESSION_ID.to_owned(),
                        approval_request_id: REQUEST_ID.to_owned(),
                        decision,
                        approval_scope: zen_agent_client::ApprovalScopeSnapshot::Once,
                    },
                ),
                service_tx,
                None,
            )
            .await
            .expect("approval completion")
    }
}

impl Drop for GrpcFixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

fn scope() -> EffectScope {
    EffectScope {
        generation: 0,
        session_id: Some(SESSION_ID.to_owned()),
    }
}

fn selected_state() -> AppState {
    let mut state = AppState::default();
    reduce(
        &mut state,
        Action::Terminal(TerminalAction::Resized {
            width: 100,
            height: 28,
        }),
    );
    state.session.selected_session_id = Some(SESSION_ID.to_owned());
    apply_required(&mut state);
    state
}

fn apply_required(state: &mut AppState) {
    let event = RuntimeEventSnapshot {
        session_id: SESSION_ID.to_owned(),
        sequence_no: 1,
        event_type: "ApprovalRequired".to_owned(),
        payload_json: format!(
            r#"{{"approval_request_id":"{REQUEST_ID}","task_id":"task-1","session_id":"{SESSION_ID}","approval_state":"PENDING","requested_action":"native.shell.run","reason":"review","command":"cargo test","workspace_root":"E:/workspace","authorization_root":"E:/workspace","working_directory":"E:/workspace","sandbox_profile_name":"WORKSPACE_SHELL","estimated_tool_units":1,"risk_reason":"workspace command"}}"#
        ),
        recorded_at: "2026-08-09T00:00:00Z".to_owned(),
        requested_after_sequence_no: 0,
        latest_sequence_no: 1,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    };
    let current_scope = state.effect_scope();
    let mut processor = SequenceProcessor::new(current_scope.clone(), 0);
    let SequenceOutcome::Applied(batch) = processor.push(ScopedServiceBatch {
        effect_id: EffectId(99),
        scope: current_scope,
        session_id: SESSION_ID.to_owned(),
        effective_mode: WatchMode::Stream,
        notice_code: None,
        events: vec![classify_safe_runtime_event(&event)],
    }) else {
        panic!("approval event should project");
    };
    reduce(state, Action::Service(ServiceAction::EventsApplied(batch)));
}

fn submit(state: &mut AppState) -> Effect {
    reduce(state, Action::Approval(ApprovalAction::Submit))
        .effects
        .into_iter()
        .next()
        .expect("approval effect")
}

#[tokio::test]
async fn approve_and_deny_call_real_grpc_once_with_typed_decision() -> Result<(), Box<dyn Error>> {
    let fixture = GrpcFixture::start().await?;

    for (id, decision, expected, expected_note) in [
        (1, ApprovalDecision::Approve, "approve", "Approved from TUI"),
        (2, ApprovalDecision::Deny, "deny", "Denied from TUI"),
    ] {
        let completion = fixture.respond(id, decision).await;
        assert!(matches!(
            completion.result,
            EffectResult::ApprovalResponded { .. }
        ));
        let captured = fixture.requests.lock().unwrap();
        let request = captured.last().expect("captured approval");
        assert_eq!(request.approval_request_id, REQUEST_ID);
        assert_eq!(request.decision, expected);
        assert_eq!(request.approval_scope, ApprovalScopeValue::Once as i32);
        assert_eq!(request.note, expected_note);
        let correlated = !request.session_id.is_empty()
            && !request.turn_id.is_empty()
            && !request.tool_call_id.is_empty()
            && !request.request_id.is_empty();
        let uncorrelated = request.session_id.is_empty()
            && request.turn_id.is_empty()
            && request.tool_call_id.is_empty()
            && request.request_id.is_empty();
        assert!(
            correlated || uncorrelated,
            "approval response must not send a partial correlation, got session={} turn={} tool={} request={}",
            request.session_id,
            request.turn_id,
            request.tool_call_id,
            request.request_id
        );
        assert_eq!(captured.len(), id as usize);
    }
    Ok(())
}

#[test]
fn duplicate_submit_while_pending_emits_no_second_effect() {
    let mut state = selected_state();

    let first = reduce(&mut state, Action::Approval(ApprovalAction::Submit));
    let second = reduce(&mut state, Action::Approval(ApprovalAction::Submit));

    assert_eq!(first.effects.len(), 1);
    assert!(second.effects.is_empty());
}

#[test]
fn stale_or_wrong_request_completion_is_exact_noop() {
    let mut state = selected_state();
    let effect = submit(&mut state);
    let before = state.clone();

    let mut stale_scope = effect.scope.clone();
    stale_scope.generation += 1;
    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: effect.id,
            scope: stale_scope,
            result: EffectResult::ApprovalResponded {
                session_id: SESSION_ID.to_owned(),
                approval_request_id: REQUEST_ID.to_owned(),
                decision: ApprovalDecision::Approve,
                effective_scope: zen_agent_client::ApprovalScopeSnapshot::Once,
                blocks: Vec::new(),
                applied_sequence: 7,
            },
        }),
    );
    assert_eq!(state, before);

    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: effect.id,
            scope: effect.scope,
            result: EffectResult::ApprovalResponded {
                session_id: SESSION_ID.to_owned(),
                approval_request_id: "wrong-request".to_owned(),
                decision: ApprovalDecision::Approve,
                effective_scope: zen_agent_client::ApprovalScopeSnapshot::Once,
                blocks: Vec::new(),
                applied_sequence: 7,
            },
        }),
    );
    assert_eq!(state, before);
}

#[test]
fn failure_keeps_safe_context_and_enables_retry() {
    let mut state = selected_state();
    let safe_block = state.approval.as_ref().unwrap().block.clone();
    let effect = submit(&mut state);

    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: effect.id,
            scope: effect.scope,
            result: EffectResult::Failed(EffectFailureCode::ApprovalFailed),
        }),
    );

    assert_eq!(state.approval.as_ref().unwrap().block, safe_block);
    assert_eq!(
        state.approval.as_ref().unwrap().posture,
        ApprovalPosture::Failed {
            decision: ApprovalDecision::Approve
        }
    );
    let retry = reduce(&mut state, Action::Approval(ApprovalAction::Retry));
    assert_eq!(retry.effects.len(), 1);
}

#[test]
fn success_reconciles_projection_and_closes_overlay() {
    let mut state = selected_state();
    let effect = submit(&mut state);

    reduce(
        &mut state,
        Action::EffectCompleted(EffectCompletion {
            id: effect.id,
            scope: effect.scope,
            result: EffectResult::ApprovalResponded {
                session_id: SESSION_ID.to_owned(),
                approval_request_id: REQUEST_ID.to_owned(),
                decision: ApprovalDecision::Approve,
                effective_scope: zen_agent_client::ApprovalScopeSnapshot::Once,
                blocks: Vec::new(),
                applied_sequence: 7,
            },
        }),
    );

    assert_eq!(state.conversation.applied_sequence, 7);
    assert!(state.approval.is_none());
    assert!(state.overlay.is_none());
    assert!(state.validate().is_ok());
}

#[tokio::test]
async fn failed_approval_refreshes_persisted_failure_without_claiming_success(
) -> Result<(), Box<dyn Error>> {
    let fixture = GrpcFixture::start_with_failure(true).await?;
    let mut state = selected_state();
    let effect = submit(&mut state);
    let completion = fixture
        .respond(effect.id.0, ApprovalDecision::Approve)
        .await;
    assert!(!matches!(
        completion.result,
        EffectResult::ApprovalResponded { .. }
    ));
    assert!(!format!("{:?}", completion.result).contains("private transport detail"));
    reduce(&mut state, Action::EffectCompleted(completion));
    assert_eq!(state.conversation.applied_sequence, 7);
    assert!(
        format!("{:?}", state.conversation.scrollback.store.blocks())
            .contains("Assistant turn failed: tool execution failed")
    );
    assert!(matches!(
        state.approval.as_ref().unwrap().posture,
        ApprovalPosture::Failed { .. }
    ));
    assert!(state.overlay.is_none(), "persisted failure must be visible");
    assert!(!format!("{:?}", state.notifications).contains("ApprovalOnceApplied"));
    Ok(())
}
