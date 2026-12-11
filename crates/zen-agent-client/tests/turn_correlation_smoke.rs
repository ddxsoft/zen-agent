use std::{
    pin::Pin,
    sync::{Arc, Mutex},
};

use tokio::net::TcpListener;
use tokio_stream::{wrappers::TcpListenerStream, Stream};
use tonic::{transport::Server, Request, Response, Status};
use zen_agent_client::{
    cancel_turn, submit_prompt, submit_prompt_with_turn, CancelTurnOutcomeSnapshot,
    CancelTurnRequestSnapshot, ClientError,
};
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
struct TurnCaptureService {
    turns: Arc<Mutex<Vec<String>>>,
    cancels: Arc<Mutex<Vec<CancelTurnRequest>>>,
}

#[tonic::async_trait]
impl SessionControl for TurnCaptureService {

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
        let turn_id = if request.turn_id.is_empty() {
            "22222222-2222-4222-8222-222222222222".to_owned()
        } else {
            request.turn_id
        };
        Ok(Response::new(SubmitPromptReply {
            session_id: request.session_id,
            task_id: "task-1".to_owned(),
            turn_id,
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
        Err(Status::unimplemented("unused"))
    }
}

#[tokio::test]
async fn client_cancel_turn_roundtrips_typed_contract() -> Result<(), Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let service = TurnCaptureService::default();
    let cancels = service.cancels.clone();
    let server = tokio::spawn(async move {
        Server::builder()
            .add_service(SessionControlServer::new(service))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
    });

    let result = cancel_turn(
        endpoint,
        CancelTurnRequestSnapshot {
            session_id: "session-1".to_owned(),
            turn_id: "turn-1".to_owned(),
            reason: "operator requested".to_owned(),
            request_id: "cancel-1".to_owned(),
        },
    )
    .await?;

    let captured = cancels.lock().unwrap();
    assert_eq!(captured.len(), 1);
    assert_eq!(captured[0].session_id, "session-1");
    assert_eq!(captured[0].turn_id, "turn-1");
    assert_eq!(captured[0].reason, "operator requested");
    assert_eq!(captured[0].request_id, "cancel-1");
    assert_eq!(result.outcome, CancelTurnOutcomeSnapshot::AlreadyTerminal);
    assert_eq!(result.terminal_state.as_deref(), Some("COMPLETED"));
    assert_eq!(result.last_event_sequence, 17);
    drop(captured);
    server.abort();
    Ok(())
}

#[tokio::test]
async fn client_cancel_turn_rejects_unspecified_outcome() -> Result<(), Box<dyn std::error::Error>>
{
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let service = TurnCaptureService::default();
    let server = tokio::spawn(async move {
        Server::builder()
            .add_service(SessionControlServer::new(service))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
    });

    let error = cancel_turn(
        endpoint,
        CancelTurnRequestSnapshot {
            session_id: "session-1".to_owned(),
            turn_id: "turn-1".to_owned(),
            reason: "operator requested".to_owned(),
            request_id: "unspecified".to_owned(),
        },
    )
    .await
    .expect_err("unspecified outcome must be rejected");
    assert_eq!(
        error,
        ClientError::InvalidResponse {
            message: "cancel turn outcome missing".to_owned()
        }
    );
    server.abort();
    Ok(())
}

#[tokio::test]
async fn client_turn_correlation_preserves_legacy_and_explicit_contracts(
) -> Result<(), Box<dyn std::error::Error>> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let service = TurnCaptureService::default();
    let turns = service.turns.clone();
    let server = tokio::spawn(async move {
        Server::builder()
            .add_service(SessionControlServer::new(service))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
    });

    let legacy = submit_prompt(
        endpoint.clone(),
        "session-1".to_owned(),
        "legacy".to_owned(),
    )
    .await?;
    let explicit_turn = "11111111-1111-4111-8111-111111111111".to_owned();
    let explicit = submit_prompt_with_turn(
        endpoint,
        "session-1".to_owned(),
        explicit_turn.clone(),
        "explicit".to_owned(),
        Vec::new(),
    )
    .await?;

    assert_eq!(legacy.turn_id, "22222222-2222-4222-8222-222222222222");
    assert_eq!(explicit.turn_id, explicit_turn);
    assert_eq!(&*turns.lock().unwrap(), &[String::new(), explicit_turn]);
    server.abort();
    Ok(())
}
