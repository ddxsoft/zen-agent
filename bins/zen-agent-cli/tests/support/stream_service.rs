use std::{
    pin::Pin,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::net::TcpListener;
use tokio_stream::{
    wrappers::{ReceiverStream, TcpListenerStream},
    Stream,
};
use tonic::{transport::Server, Request, Response, Status};
use zen_agent_proto::control::{
    session_control_server::{SessionControl, SessionControlServer},
    CancelTurnOutcome, CancelTurnReply, CancelTurnRequest, GetSessionReply, GetSessionRequest,
    GetSessionShellReply, GetSessionShellRequest, GetSessionTranscriptReply,
    GetSessionTranscriptRequest, InterruptSessionReply, InterruptSessionRequest, ListSessionsReply,
    ListSessionsRequest, ResumeSessionReply, ResumeSessionRequest, StartSessionReply,
    StartSessionRequest, SubmitPromptReply, SubmitPromptRequest, ValidateSessionResourcePathReply,
    ValidateSessionResourcePathRequest, WatchSessionEventsReply, WatchSessionEventsRequest,
};

#[derive(Clone, Default)]
struct DelayedStreamService {
    turns: Arc<Mutex<Vec<String>>>,
    cancels: Arc<Mutex<Vec<CancelTurnRequest>>>,
    events: Arc<Mutex<Vec<WatchSessionEventsReply>>>,
    notify: Arc<tokio::sync::Notify>,
    pub submit_done: Arc<AtomicBool>,
    turn: Option<(Vec<(&'static str, serde_json::Value)>, &'static str)>,
}

#[tonic::async_trait]
impl SessionControl for DelayedStreamService {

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
        let request = request.into_inner();
        self.turns.lock().unwrap().push(request.turn_id.clone());
        let (events, final_text) = self.turn.clone().unwrap_or_else(|| {
            (
                vec![("AssistantDelta", serde_json::json!({"delta_text":"x"})); 21],
                "delayed final",
            )
        });
        let final_sequence = events.len() as u64 + 1;
        for (index, (event_type, payload)) in events.into_iter().enumerate() {
            let sequence_no = index as u64 + 1;
            self.events.lock().unwrap().push(WatchSessionEventsReply {
                session_id: request.session_id.clone(),
                sequence_no,
                event_type: event_type.into(),
                payload_json: payload.to_string(),
                latest_sequence_no: sequence_no,
                ..Default::default()
            });
        }
        self.notify.notify_waiters();
        tokio::time::sleep(Duration::from_millis(700)).await;
        self.events.lock().unwrap().push(WatchSessionEventsReply {
            session_id: request.session_id.clone(),
            sequence_no: final_sequence,
            event_type: "AssistantTurnCompleted".into(),
            payload_json: serde_json::json!({"assistant_text":final_text}).to_string(),
            latest_sequence_no: final_sequence,
            ..Default::default()
        });
        self.notify.notify_waiters();
        self.submit_done.store(true, Ordering::SeqCst);
        Ok(Response::new(SubmitPromptReply {
            session_id: request.session_id,
            turn_id: request.turn_id,
            task_id: "task".into(),
            assistant_text: final_text.into(),
            runtime_event_count: final_sequence,
            ..Default::default()
        }))
    }

    async fn submit_acp_prompt(
        &self,
        request: Request<SubmitPromptRequest>,
    ) -> Result<Response<SubmitPromptReply>, Status> {
        self.submit_prompt(request).await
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
        Ok(Response::new(GetSessionReply {
            session_id: "s".into(),
            ..Default::default()
        }))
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
        request: Request<CancelTurnRequest>,
    ) -> Result<Response<CancelTurnReply>, Status> {
        let request = request.into_inner();
        self.cancels.lock().unwrap().push(request.clone());
        let outcome = if request.request_id == "unspecified" {
            CancelTurnOutcome::Unspecified
        } else {
            CancelTurnOutcome::AlreadyTerminal
        };
        Ok(Response::new(CancelTurnReply {
            session_id: request.session_id,
            turn_id: request.turn_id,
            outcome: outcome as i32,
            terminal_state: "COMPLETED".to_owned(),
            last_event_sequence: 17,
        }))
    }
    async fn resume_session(
        &self,
        _: Request<ResumeSessionRequest>,
    ) -> Result<Response<ResumeSessionReply>, Status> {
        Err(Status::unimplemented("unused"))
    }
    async fn get_session_transcript(
        &self,
        _: Request<GetSessionTranscriptRequest>,
    ) -> Result<Response<GetSessionTranscriptReply>, Status> {
        Err(Status::unimplemented("unused"))
    }
    async fn watch_session_events(
        &self,
        _: Request<WatchSessionEventsRequest>,
    ) -> Result<Response<Self::WatchSessionEventsStream>, Status> {
        let (tx, rx) = tokio::sync::mpsc::channel(32);
        let events = self.events.clone();
        let notify = self.notify.clone();
        tokio::spawn(async move {
            let mut cursor = 0;
            loop {
                let notified = notify.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                let pending = events
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|e| e.sequence_no > cursor)
                    .cloned()
                    .collect::<Vec<_>>();
                for event in pending {
                    cursor = event.sequence_no;
                    if tx.send(Ok(event)).await.is_err() {
                        return;
                    }
                }
                tokio::select! { _ = notified => {}, _ = tx.closed() => return }
            }
        });
        Ok(Response::new(Box::pin(ReceiverStream::new(rx))))
    }
}

pub async fn server() -> (String, Arc<AtomicBool>, tokio::task::JoinHandle<()>) {
    start_server(DelayedStreamService::default()).await
}

async fn start_server(
    service: DelayedStreamService,
) -> (String, Arc<AtomicBool>, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let done = service.submit_done.clone();
    let task = tokio::spawn(async move {
        Server::builder()
            .add_service(SessionControlServer::new(service))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    (endpoint, done, task)
}

#[allow(dead_code)]
pub async fn server_with_turn(
    events: Vec<(&'static str, serde_json::Value)>,
    final_text: &'static str,
) -> (String, tokio::task::JoinHandle<()>) {
    let (endpoint, _, task) = start_server(DelayedStreamService {
        turn: Some((events, final_text)),
        ..Default::default()
    })
    .await;
    (endpoint, task)
}
