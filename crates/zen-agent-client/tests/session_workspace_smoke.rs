use std::{
    pin::Pin,
    sync::{Arc, Mutex},
};

use tokio::net::TcpListener;
use tokio_stream::{wrappers::TcpListenerStream, Stream};
use tonic::{transport::Server, Request, Response, Status};
use zen_agent_client::{
    start_session, start_session_in_directory, validate_session_resource_path, ClientError,
};
use zen_agent_proto::control::{
    session_control_server::{SessionControl, SessionControlServer},
    CancelTurnReply, CancelTurnRequest, GetSessionReply, GetSessionRequest, GetSessionShellReply,
    GetSessionShellRequest, GetSessionTranscriptReply, GetSessionTranscriptRequest,
    InterruptSessionReply, InterruptSessionRequest, ListSessionsReply, ListSessionsRequest,
    ResumeSessionReply, ResumeSessionRequest, StartSessionReply, StartSessionRequest,
    SubmitPromptReply, SubmitPromptRequest, ValidateSessionResourcePathReply,
    ValidateSessionResourcePathRequest, WatchSessionEventsReply, WatchSessionEventsRequest,
};

#[derive(Clone)]
struct SessionWorkspaceService {
    root: String,
    requests: Arc<Mutex<Vec<String>>>,
}

#[tonic::async_trait]
impl SessionControl for SessionWorkspaceService {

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

    async fn start_session(
        &self,
        request: Request<StartSessionRequest>,
    ) -> Result<Response<StartSessionReply>, Status> {
        let requested = request.into_inner().working_directory;
        self.requests.lock().unwrap().push(requested.clone());
        if requested.contains("outside") {
            return Err(Status::invalid_argument(
                "session.working_directory.outside_authorization_root",
            ));
        }
        let cwd = if requested.is_empty() {
            self.root.clone()
        } else {
            requested
        };
        Ok(Response::new(StartSessionReply {
            session_id: "session-1".to_owned(),
            lifecycle_state: "IDLE".to_owned(),
            workspace_id: "default".to_owned(),
            runtime_event_count: 1,
            last_event_type: "SessionStarted".to_owned(),
            authorization_root: self.root.clone(),
            working_directory: cwd,
        }))
    }

    async fn get_session_shell(
        &self,
        _: Request<GetSessionShellRequest>,
    ) -> Result<Response<GetSessionShellReply>, Status> {
        Err(Status::unimplemented("unused"))
    }

    async fn validate_session_resource_path(
        &self,
        request: Request<ValidateSessionResourcePathRequest>,
    ) -> Result<Response<ValidateSessionResourcePathReply>, Status> {
        let request = request.into_inner();
        if request.candidate_path.contains("outside") {
            return Err(Status::invalid_argument(
                "session.resource_path.outside_authorization_root",
            ));
        }
        Ok(Response::new(ValidateSessionResourcePathReply {
            canonical_path: request.candidate_path,
        }))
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
async fn session_workspace_client_preserves_legacy_and_directory_requests(
) -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("workspace");
    let nested = root.join("project-a");
    std::fs::create_dir_all(&nested)?;
    let root = root.canonicalize()?;
    let nested = nested.canonicalize()?;
    let requests = Arc::new(Mutex::new(Vec::new()));
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let service = SessionWorkspaceService {
        root: root.to_string_lossy().to_string(),
        requests: requests.clone(),
    };
    let server = tokio::spawn(async move {
        Server::builder()
            .add_service(SessionControlServer::new(service))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
    });
    let endpoint = format!("http://{address}");

    let legacy = start_session(endpoint.clone()).await?;
    assert_eq!(legacy.authorization_root, root);
    assert_eq!(legacy.working_directory, root);
    let scoped = start_session_in_directory(endpoint.clone(), nested.clone()).await?;
    assert_eq!(scoped.authorization_root, root);
    assert_eq!(scoped.working_directory, nested);
    let candidate = nested.join("src").join("lib.rs");
    let validated =
        validate_session_resource_path(endpoint.clone(), "session-1".to_owned(), candidate.clone())
            .await?;
    assert_eq!(validated.canonical_path, candidate);
    let error = start_session_in_directory(endpoint, root.join("outside"))
        .await
        .expect_err("invalid argument should surface through client mapping");
    match error {
        ClientError::RpcFailed { code, message } => {
            assert!(code.to_ascii_lowercase().contains("argument"));
            assert_eq!(
                message,
                "session.working_directory.outside_authorization_root"
            );
        }
        other => panic!("expected InvalidArgument RPC failure, got {other:?}"),
    }
    assert_eq!(requests.lock().unwrap()[0], "");
    assert_eq!(requests.lock().unwrap()[1], nested.to_string_lossy());

    server.abort();
    Ok(())
}
