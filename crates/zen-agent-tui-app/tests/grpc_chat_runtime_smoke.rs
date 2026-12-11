use std::convert::Infallible;
use std::error::Error;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::net::TcpListener;
use tokio::sync::{mpsc, Notify};
use tokio::time::timeout;
use tokio_stream::{wrappers::TcpListenerStream, Stream};
use tonic::{transport::Server, Request, Response, Status};
use zen_agent_client::{ChatEventLoopConfig, ChatEventMode};
use zen_agent_proto::control::{
    diagnostics_control_server::{DiagnosticsControl, DiagnosticsControlServer},
    session_control_server::{SessionControl, SessionControlServer},
    ApprovalRequestSnapshot, BootstrapManagedRuntimeReply, BootstrapManagedRuntimeRequest,
    BudgetUsageSnapshot, CancelTurnReply, CancelTurnRequest, GetAggregatedDiagnosticsReply,
    GetAggregatedDiagnosticsRequest, GetCanaryPromotionAssessmentReply,
    GetCanaryPromotionAssessmentRequest, GetReadinessReply, GetReadinessRequest,
    GetSessionDiagnosticsReply, GetSessionDiagnosticsRequest, GetSessionReply, GetSessionRequest,
    GetSessionShellReply, GetSessionShellRequest, GetSessionTranscriptReply,
    GetSessionTranscriptRequest, GetTaskDiagnosticsReply, GetTaskDiagnosticsRequest,
    GetWorkspaceReductionMetricsReply, GetWorkspaceReductionMetricsRequest, InterruptSessionReply,
    InterruptSessionRequest, ListCanaryPromotionAssessmentsReply,
    ListCanaryPromotionAssessmentsRequest, ListExternalSourceTrustPoliciesReply,
    ListExternalSourceTrustPoliciesRequest, ListSessionsReply, ListSessionsRequest,
    RecordCanaryPromotionAssessmentReply, RecordCanaryPromotionAssessmentRequest,
    ResumeSessionReply, ResumeSessionRequest, StartSessionReply, StartSessionRequest,
    SubmitPromptReply, SubmitPromptRequest, TranscriptItem, UpsertExternalSourceTrustPolicyReply,
    UpsertExternalSourceTrustPolicyRequest, ValidateSessionResourcePathReply,
    ValidateSessionResourcePathRequest, WatchSessionEventsReply, WatchSessionEventsRequest,
};
use zen_agent_tui_app::app::{
    reduce, Action, AppState, ComposerAction, NavigationAction, SessionAction, SubmissionState,
    SubmitDisposition, TerminalAction, WatchMode,
};
use zen_agent_tui_app::effect::{
    Effect, EffectCompletion, EffectExecutor, EffectFailureCode, EffectId, EffectKind,
    EffectResult, EffectRuntime, EffectScope, LoadedApproval, TypedClientEffectHandler,
};
use zen_agent_tui_app::runtime::{
    CycleControl, RuntimeDriver, RuntimeIngress, RuntimeRenderer, ScopedServiceBatch,
};

#[derive(Debug, Clone, Copy)]
enum SubmitReplyMode {
    Completed,
    WaitingApproval,
    WaitingApprovalEmptyId,
    RpcFailure,
    Pending,
}

#[derive(Debug, Clone, Copy)]
enum WatchReplyMode {
    Open,
    FailThenPoll,
}

#[derive(Clone)]
struct RuntimeCaptureService {
    submit_mode: SubmitReplyMode,
    watch_mode: WatchReplyMode,
    calls: Arc<Mutex<Vec<&'static str>>>,
    submits: Arc<Mutex<Vec<SubmitPromptRequest>>>,
    interrupts: Arc<Mutex<Vec<InterruptSessionRequest>>>,
    watch_count: Arc<Mutex<usize>>,
    submit_started: Arc<Notify>,
    release_submit: Arc<Notify>,
}

impl RuntimeCaptureService {
    fn new(submit_mode: SubmitReplyMode, watch_mode: WatchReplyMode) -> Self {
        Self {
            submit_mode,
            watch_mode,
            calls: Arc::new(Mutex::new(Vec::new())),
            submits: Arc::new(Mutex::new(Vec::new())),
            interrupts: Arc::new(Mutex::new(Vec::new())),
            watch_count: Arc::new(Mutex::new(0)),
            submit_started: Arc::new(Notify::new()),
            release_submit: Arc::new(Notify::new()),
        }
    }
}

#[tonic::async_trait]
impl SessionControl for RuntimeCaptureService {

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

    async fn submit_prompt(
        &self,
        request: Request<SubmitPromptRequest>,
    ) -> Result<Response<SubmitPromptReply>, Status> {
        self.calls.lock().unwrap().push("submit");
        self.submits.lock().unwrap().push(request.into_inner());
        self.submit_started.notify_one();
        match self.submit_mode {
            SubmitReplyMode::RpcFailure => return Err(Status::internal("typed submit failure")),
            SubmitReplyMode::Pending => self.release_submit.notified().await,
            SubmitReplyMode::Completed
            | SubmitReplyMode::WaitingApproval
            | SubmitReplyMode::WaitingApprovalEmptyId => {}
        }
        let lifecycle_state = match self.submit_mode {
            SubmitReplyMode::WaitingApproval | SubmitReplyMode::WaitingApprovalEmptyId => {
                "WAITING_APPROVAL"
            }
            _ => "COMPLETED",
        };
        let (approval_request_id, approval_request_state) = match self.submit_mode {
            SubmitReplyMode::WaitingApproval => ("approval-1".to_owned(), "PENDING".to_owned()),
            _ => (String::new(), String::new()),
        };
        Ok(Response::new(SubmitPromptReply {
            session_id: "session-1".to_owned(),
            lifecycle_state: lifecycle_state.to_owned(),
            task_id: "task-1".to_owned(),
            turn_id: "turn-server".to_owned(),
            approval_request_id,
            approval_request_state,
            ..Default::default()
        }))
    }

    async fn submit_acp_prompt(
        &self,
        _: Request<SubmitPromptRequest>,
    ) -> Result<Response<SubmitPromptReply>, Status> {
        Err(Status::unimplemented("unused"))
    }

    async fn get_session_transcript(
        &self,
        _: Request<GetSessionTranscriptRequest>,
    ) -> Result<Response<GetSessionTranscriptReply>, Status> {
        self.calls.lock().unwrap().push("transcript");
        Ok(Response::new(GetSessionTranscriptReply {
            session_id: "session-1".to_owned(),
            items: vec![TranscriptItem {
                sequence_no: 1,
                role: "assistant".to_owned(),
                text: "done".to_owned(),
                source_event_type: "AssistantMessage".to_owned(),
                recorded_at: "2026-08-08T00:00:00Z".to_owned(),
            }],
            runtime_event_count: 1,
            last_event_type: "AssistantMessage".to_owned(),
        }))
    }

    async fn watch_session_events(
        &self,
        _: Request<WatchSessionEventsRequest>,
    ) -> Result<Response<Self::WatchSessionEventsStream>, Status> {
        self.calls.lock().unwrap().push("watch");
        let call = {
            let mut count = self.watch_count.lock().unwrap();
            *count += 1;
            *count
        };
        let stream: Self::WatchSessionEventsStream = match (self.watch_mode, call) {
            (WatchReplyMode::Open, _) => Box::pin(tokio_stream::pending()),
            (WatchReplyMode::FailThenPoll, 1) => Box::pin(tokio_stream::iter(vec![Err(
                Status::unavailable("stream failed"),
            )])),
            (WatchReplyMode::FailThenPoll, _) => {
                Box::pin(tokio_stream::iter(vec![Ok(WatchSessionEventsReply {
                    session_id: "session-1".to_owned(),
                    sequence_no: 1,
                    event_type: "AssistantDelta".to_owned(),
                    payload_json: r#"{"stream_id":"turn-1","accumulated_text":"hello"}"#.to_owned(),
                    recorded_at: "2026-08-08T00:00:00Z".to_owned(),
                    requested_after_sequence_no: 0,
                    latest_sequence_no: 1,
                    replay_kind: "EVENT".to_owned(),
                    stream_terminal: false,
                })]))
            }
        };
        Ok(Response::new(stream))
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
        request: Request<InterruptSessionRequest>,
    ) -> Result<Response<InterruptSessionReply>, Status> {
        self.calls.lock().unwrap().push("interrupt");
        self.interrupts.lock().unwrap().push(request.into_inner());
        Ok(Response::new(InterruptSessionReply::default()))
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

#[tonic::async_trait]
impl DiagnosticsControl for RuntimeCaptureService {
    async fn get_session_diagnostics(
        &self,
        request: Request<GetSessionDiagnosticsRequest>,
    ) -> Result<Response<GetSessionDiagnosticsReply>, Status> {
        self.calls.lock().unwrap().push("diagnostics");
        let session_id = request.into_inner().session_id;
        let latest_approval = match self.submit_mode {
            SubmitReplyMode::WaitingApproval | SubmitReplyMode::WaitingApprovalEmptyId => {
                Some(ApprovalRequestSnapshot {
                    approval_request_id: "approval-1".to_owned(),
                    task_id: "task-1".to_owned(),
                    approval_state: "PENDING".to_owned(),
                    requested_action: "native.shell.run".to_owned(),
                    command: Some("cargo test".to_owned()),
                    workspace_root: Some("E:/taiyi-soft/zen-agent".to_owned()),
                    authorization_root: Some("E:/taiyi-soft/zen-agent".to_owned()),
                    working_directory: Some("E:/taiyi-soft/zen-agent".to_owned()),
                    sandbox_profile_name: "WORKSPACE_SHELL".to_owned(),
                    estimated_tool_units: 1,
                    risk_reason: "workspace command".to_owned(),
                    ..Default::default()
                })
            }
            _ => None,
        };
        Ok(Response::new(GetSessionDiagnosticsReply {
            session: Some(GetSessionReply {
                session_id: session_id.clone(),
                ..Default::default()
            }),
            budget_usage: Some(BudgetUsageSnapshot {
                session_id,
                ..Default::default()
            }),
            latest_approval,
            ..Default::default()
        }))
    }

    async fn get_task_diagnostics(
        &self,
        _: Request<GetTaskDiagnosticsRequest>,
    ) -> Result<Response<GetTaskDiagnosticsReply>, Status> {
        Err(Status::unimplemented("unused"))
    }

    async fn get_aggregated_diagnostics(
        &self,
        _: Request<GetAggregatedDiagnosticsRequest>,
    ) -> Result<Response<GetAggregatedDiagnosticsReply>, Status> {
        Err(Status::unimplemented("unused"))
    }

    async fn get_workspace_reduction_metrics(
        &self,
        _: Request<GetWorkspaceReductionMetricsRequest>,
    ) -> Result<Response<GetWorkspaceReductionMetricsReply>, Status> {
        Err(Status::unimplemented("unused"))
    }

    async fn record_canary_promotion_assessment(
        &self,
        _: Request<RecordCanaryPromotionAssessmentRequest>,
    ) -> Result<Response<RecordCanaryPromotionAssessmentReply>, Status> {
        Err(Status::unimplemented("unused"))
    }

    async fn get_canary_promotion_assessment(
        &self,
        _: Request<GetCanaryPromotionAssessmentRequest>,
    ) -> Result<Response<GetCanaryPromotionAssessmentReply>, Status> {
        Err(Status::unimplemented("unused"))
    }

    async fn list_canary_promotion_assessments(
        &self,
        _: Request<ListCanaryPromotionAssessmentsRequest>,
    ) -> Result<Response<ListCanaryPromotionAssessmentsReply>, Status> {
        Err(Status::unimplemented("unused"))
    }

    async fn get_readiness(
        &self,
        _: Request<GetReadinessRequest>,
    ) -> Result<Response<GetReadinessReply>, Status> {
        Err(Status::unimplemented("unused"))
    }

    async fn bootstrap_managed_runtime(
        &self,
        _: Request<BootstrapManagedRuntimeRequest>,
    ) -> Result<Response<BootstrapManagedRuntimeReply>, Status> {
        Err(Status::unimplemented("unused"))
    }

    async fn list_external_source_trust_policies(
        &self,
        _: Request<ListExternalSourceTrustPoliciesRequest>,
    ) -> Result<Response<ListExternalSourceTrustPoliciesReply>, Status> {
        Err(Status::unimplemented("unused"))
    }

    async fn upsert_external_source_trust_policy(
        &self,
        _: Request<UpsertExternalSourceTrustPolicyRequest>,
    ) -> Result<Response<UpsertExternalSourceTrustPolicyReply>, Status> {
        Err(Status::unimplemented("unused"))
    }
}

struct RuntimeGrpcFixture {
    endpoint: String,
    service: RuntimeCaptureService,
    server: tokio::task::JoinHandle<Result<(), tonic::transport::Error>>,
}

impl RuntimeGrpcFixture {
    async fn start(
        submit_mode: SubmitReplyMode,
        watch_mode: WatchReplyMode,
    ) -> Result<Self, Box<dyn Error>> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let endpoint = format!("http://{}", listener.local_addr()?);
        let service = RuntimeCaptureService::new(submit_mode, watch_mode);
        let server_service = service.clone();
        let server = tokio::spawn(async move {
            Server::builder()
                .add_service(SessionControlServer::new(server_service.clone()))
                .add_service(DiagnosticsControlServer::new(server_service))
                .serve_with_incoming(TcpListenerStream::new(listener))
                .await
        });
        Ok(Self {
            endpoint,
            service,
            server,
        })
    }

    async fn run_watch_then_submit(&self) -> Result<EffectResult, Box<dyn Error>> {
        let (executor, mut completion_rx) = EffectExecutor::new();
        let (ingress, _queues) = RuntimeIngress::new(mpsc::channel(1).1);
        let handler = TypedClientEffectHandler::new(self.endpoint.clone()).with_watch_config(
            ChatEventLoopConfig {
                event_mode: ChatEventMode::Stream,
                stream_idle_timeout: Duration::from_secs(30),
                ..Default::default()
            },
        );
        let mut runtime = EffectRuntime::new(handler, executor, ingress.service_sender());
        let scope = selected_scope();
        runtime.dispatch(effect(
            1,
            scope.clone(),
            EffectKind::WatchEvents {
                session_id: "session-1".to_owned(),
                after_sequence: 0,
            },
        ));
        runtime.dispatch(effect(
            2,
            scope,
            EffectKind::SubmitPrompt {
                session_id: "session-1".to_owned(),
                text: "hello".to_owned(),
                skills: Vec::new(),
            },
        ));
        let completion = timeout(Duration::from_secs(3), async {
            loop {
                let completion = completion_rx.recv().await.expect("completion channel open");
                if completion.id == EffectId(2) {
                    break completion;
                }
            }
        })
        .await?;
        Ok(completion.result)
    }

    fn call_order(&self) -> Vec<&'static str> {
        self.service.calls.lock().unwrap().clone()
    }

    fn captured_submit(&self) -> SubmitPromptRequest {
        self.service.submits.lock().unwrap()[0].clone()
    }

    fn captured_interrupts(&self) -> Vec<InterruptSessionRequest> {
        self.service.interrupts.lock().unwrap().clone()
    }
}

impl Drop for RuntimeGrpcFixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

fn selected_scope() -> EffectScope {
    EffectScope {
        generation: 1,
        session_id: Some("session-1".to_owned()),
    }
}

fn effect(id: u64, scope: EffectScope, kind: EffectKind) -> Effect {
    Effect::new(EffectId(id), scope, kind)
}

fn submit_reconciled(result: EffectResult) -> (SubmitDisposition, Option<String>) {
    match result {
        EffectResult::SubmitReconciled {
            disposition,
            pending_approval,
            ..
        } => (
            disposition,
            pending_approval.map(|approval| approval.approval_request_id),
        ),
        other => panic!("expected reconciled submit, got {other:?}"),
    }
}

#[tokio::test]
async fn watcher_is_established_before_empty_turn_submit() -> Result<(), Box<dyn Error>> {
    let fixture =
        RuntimeGrpcFixture::start(SubmitReplyMode::Completed, WatchReplyMode::Open).await?;
    let result = fixture.run_watch_then_submit().await?;

    assert_eq!(fixture.call_order(), ["watch", "submit", "transcript"]);
    assert_eq!(fixture.captured_submit().turn_id, "");
    let (disposition, pending_approval) = submit_reconciled(result);
    assert_eq!(disposition, SubmitDisposition::Completed);
    assert_eq!(pending_approval, None);
    Ok(())
}

#[tokio::test]
async fn waiting_approval_is_quiescent_and_never_sends_approval_response(
) -> Result<(), Box<dyn Error>> {
    let fixture =
        RuntimeGrpcFixture::start(SubmitReplyMode::WaitingApproval, WatchReplyMode::Open).await?;
    let result = fixture.run_watch_then_submit().await?;

    let (disposition, pending_approval) = submit_reconciled(result);
    assert_eq!(disposition, SubmitDisposition::WaitingApproval);
    assert_eq!(pending_approval.as_deref(), Some("approval-1"));
    assert_eq!(
        fixture.call_order(),
        ["watch", "submit", "transcript", "diagnostics"]
    );
    assert!(!fixture.call_order().contains(&"approval_response"));
    Ok(())
}

#[tokio::test]
async fn waiting_approval_submit_projects_latest_approval_command_and_risk(
) -> Result<(), Box<dyn Error>> {
    let fixture =
        RuntimeGrpcFixture::start(SubmitReplyMode::WaitingApproval, WatchReplyMode::Open).await?;
    let result = fixture.run_watch_then_submit().await?;

    let approval: LoadedApproval = match result {
        EffectResult::SubmitReconciled {
            pending_approval: Some(approval),
            disposition: SubmitDisposition::WaitingApproval,
            ..
        } => approval,
        other => panic!("expected waiting approval overlay, got {other:?}"),
    };
    assert_eq!(
        fixture.call_order(),
        ["watch", "submit", "transcript", "diagnostics"]
    );
    assert_eq!(approval.approval_request_id, "approval-1");
    assert!(
        approval.block.summary.contains("native.shell.run"),
        "live submit must project requested action, got {}",
        approval.block.summary
    );
    assert!(
        approval.block.summary.contains("cargo test"),
        "live submit must project command, got {}",
        approval.block.summary
    );
    assert!(
        approval.block.summary.contains("workspace command"),
        "live submit must project risk, got {}",
        approval.block.summary
    );
    Ok(())
}

#[tokio::test]
async fn waiting_approval_with_empty_request_id_does_not_fabricate_overlay(
) -> Result<(), Box<dyn Error>> {
    let fixture = RuntimeGrpcFixture::start(
        SubmitReplyMode::WaitingApprovalEmptyId,
        WatchReplyMode::Open,
    )
    .await?;
    let result = fixture.run_watch_then_submit().await?;

    let (disposition, pending_approval) = submit_reconciled(result);
    assert_eq!(disposition, SubmitDisposition::WaitingApproval);
    assert_eq!(pending_approval, None);
    assert_eq!(
        fixture.call_order(),
        ["watch", "submit", "transcript", "diagnostics"]
    );
    Ok(())
}

#[tokio::test]
async fn typed_submit_rpc_failure_returns_exact_failure_code() -> Result<(), Box<dyn Error>> {
    let fixture =
        RuntimeGrpcFixture::start(SubmitReplyMode::RpcFailure, WatchReplyMode::Open).await?;
    let result = fixture.run_watch_then_submit().await?;

    assert_eq!(
        result,
        EffectResult::Failed(EffectFailureCode::SubmitFailed)
    );
    assert_eq!(fixture.call_order(), ["watch", "submit"]);
    Ok(())
}

#[tokio::test]
async fn stream_failure_is_followed_by_a_poll_mode_service_batch() -> Result<(), Box<dyn Error>> {
    let fixture =
        RuntimeGrpcFixture::start(SubmitReplyMode::Completed, WatchReplyMode::FailThenPoll).await?;
    let (executor, _completion_rx) = EffectExecutor::new();
    let (ingress, mut queues) = RuntimeIngress::new(mpsc::channel(1).1);
    let handler = TypedClientEffectHandler::new(fixture.endpoint.clone()).with_watch_config(
        ChatEventLoopConfig {
            event_mode: ChatEventMode::Stream,
            batch_limit: 1,
            stream_idle_timeout: Duration::from_secs(1),
            poll_interval: Duration::from_millis(1),
            ..Default::default()
        },
    );
    let mut runtime = EffectRuntime::new(handler, executor, ingress.service_sender());
    runtime.dispatch(effect(
        1,
        selected_scope(),
        EffectKind::WatchEvents {
            session_id: "session-1".to_owned(),
            after_sequence: 0,
        },
    ));

    let batch = timeout(Duration::from_secs(3), queues.service_rx.recv())
        .await?
        .expect("poll service batch");
    assert_eq!(batch.effective_mode, WatchMode::Poll);
    assert_eq!(batch.notice_code, Some("stream_fallback_to_poll"));
    assert_eq!(batch.events.len(), 1);
    assert_eq!(fixture.call_order()[..2], ["watch", "watch"]);
    Ok(())
}

#[derive(Clone, Default)]
struct DrawCounter(Arc<Mutex<usize>>);

impl RuntimeRenderer for DrawCounter {
    type Error = Infallible;

    fn draw(&mut self, _: &AppState) -> Result<(), Self::Error> {
        *self.0.lock().unwrap() += 1;
        Ok(())
    }
}

#[tokio::test]
async fn pending_real_unary_keeps_resize_redraw_and_quit_responsive() -> Result<(), Box<dyn Error>>
{
    let fixture = RuntimeGrpcFixture::start(SubmitReplyMode::Pending, WatchReplyMode::Open).await?;
    let mut state = AppState::default();
    let selection = reduce(
        &mut state,
        Action::Session(SessionAction::Select("session-1".to_owned())),
    );
    let load = selection
        .effects
        .iter()
        .find(|effect| matches!(effect.kind, EffectKind::LoadSession { .. }))
        .unwrap()
        .clone();
    let (executor, completion_rx) = EffectExecutor::new();
    let (ingress, queues) = RuntimeIngress::new(completion_rx);
    let handler = TypedClientEffectHandler::new(fixture.endpoint.clone()).with_watch_config(
        ChatEventLoopConfig {
            stream_idle_timeout: Duration::from_secs(30),
            ..Default::default()
        },
    );
    let runtime = EffectRuntime::new(handler, executor, ingress.service_sender());
    let renderer = DrawCounter::default();
    let draws = renderer.0.clone();
    let mut driver = RuntimeDriver::new(state, queues, runtime, renderer);
    driver.dispatch_action(Action::EffectCompleted(EffectCompletion {
        id: load.id,
        scope: load.scope,
        result: EffectResult::SessionLoaded {
            session_id: "session-1".to_owned(),
            blocks: Vec::new(),
            applied_sequence: 0,
            pending_approval: None,
        },
    }));
    ingress
        .send_action(Action::Composer(ComposerAction::ReplaceBuffer(
            "hello".to_owned(),
        )))
        .await?;
    driver.run_cycle().await?;
    ingress
        .send_action(Action::Composer(ComposerAction::Submit {
            skills: Vec::new(),
        }))
        .await?;
    driver.run_cycle().await?;
    timeout(
        Duration::from_secs(3),
        fixture.service.submit_started.notified(),
    )
    .await?;

    let draws_before_resize = *draws.lock().unwrap();
    ingress
        .send_terminal(TerminalAction::Resized {
            width: 100,
            height: 40,
        })
        .await?;
    let resize = driver.run_cycle().await?;
    assert_eq!(resize.draws, 1);
    assert_eq!(driver.terminal_size(), Some((100, 40)));
    assert_eq!(*draws.lock().unwrap(), draws_before_resize + 1);

    ingress
        .send_action(Action::Composer(ComposerAction::InsertText(
            "queued while pending".to_owned(),
        )))
        .await?;
    let input = driver.run_cycle().await?;
    assert_eq!(input.draws, 1);
    assert_eq!(driver.state().composer.buffer, "queued while pending");

    ingress
        .send_action(Action::Navigation(NavigationAction::InterruptOrClear))
        .await?;
    driver.run_cycle().await?;
    timeout(Duration::from_secs(3), async {
        loop {
            driver.run_cycle().await.unwrap();
            if matches!(driver.state().composer.submission, SubmissionState::Idle) {
                break;
            }
        }
    })
    .await?;
    let interrupts = fixture.captured_interrupts();
    assert_eq!(interrupts.len(), 1);
    assert_eq!(interrupts[0].session_id, "session-1");
    assert!(!driver.state().composer.interrupt_pending);
    assert_eq!(driver.state().conversation.applied_sequence, 1);
    assert_eq!(
        driver.state().conversation.scrollback.store.blocks().len(),
        1
    );
    fixture.service.release_submit.notify_waiters();

    ingress.send_terminal(TerminalAction::QuitRequested).await?;
    let quit = driver.run_cycle().await?;
    assert_eq!(quit.control, CycleControl::Exit);
    assert_eq!(fixture.call_order()[..2], ["watch", "submit"]);
    Ok(())
}

#[allow(dead_code)]
fn _service_batch_is_publicly_typed(_: ScopedServiceBatch) {}
