use std::{
    pin::Pin,
    sync::{Arc, Mutex},
};
use std::{
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};
use tokio_stream::StreamExt;

async fn server() -> (String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let connections = Arc::new(AtomicUsize::new(0));
    let counter = connections.clone();
    let incoming = TcpListenerStream::new(listener).map(move |socket| {
        counter.fetch_add(1, Ordering::SeqCst);
        socket
    });
    let task = tokio::spawn(async move {
        Server::builder()
            .add_service(SessionControlServer::new(StreamLifecycleService::default()))
            .serve_with_incoming(incoming)
            .await
            .unwrap();
    });
    (endpoint, connections, task)
}

#[tokio::test]
async fn sparse_delta_returns_before_stream_idle_timeout() {
    let (endpoint, _, server) = server().await;
    let driver = zen_agent_client::ChatSessionDriver::new(endpoint, "s");
    let mut watcher = driver
        .watch_events(
            0,
            zen_agent_client::ChatEventLoopConfig {
                stream_idle_timeout: Duration::from_secs(2),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    watcher.establish().await.unwrap();
    let batch = tokio::time::timeout(Duration::from_millis(300), watcher.next_batch())
        .await
        .expect("first delta must not wait for the next event")
        .unwrap();
    assert_eq!(batch.events.len(), 1);
    server.abort();
}

#[tokio::test]
async fn sequential_unary_requests_reuse_transport_connection() {
    let (endpoint, count, server) = server().await;
    for _ in 0..3 {
        submit_prompt(endpoint.clone(), "s".into(), "hello".into())
            .await
            .unwrap();
    }
    assert_eq!(count.load(Ordering::SeqCst), 1);
    server.abort();
}

#[tokio::test]
async fn nonresponding_peer_has_bounded_request_timeout() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let peer = tokio::spawn(async move {
        let (_socket, _) = listener.accept().await.unwrap();
        std::future::pending::<()>().await;
    });
    let policy = zen_agent_client::connect::TransportPolicy {
        connect_timeout: Duration::from_millis(100),
        request_timeout: Duration::from_millis(100),
    };
    let result = tokio::time::timeout(Duration::from_millis(500), async {
        let channel =
            zen_agent_client::connect::connect_channel_with_policy(&endpoint, policy).await?;
        zen_agent_proto::control::session_control_client::SessionControlClient::new(channel)
            .submit_prompt(SubmitPromptRequest::default())
            .await
            .map(|_| ())
            .map_err(zen_agent_client::map_status)
    })
    .await
    .expect("stalled peer must terminate within transport policy");
    match result {
        Err(zen_agent_client::ClientError::Timeout { .. }) => {}
        Err(zen_agent_client::ClientError::RpcFailed { code, .. }) => {
            assert_eq!(code, "DEADLINE_EXCEEDED")
        }
        other => panic!("expected deadline error, got {other:?}"),
    }
    peer.abort();
}

#[tokio::test]
async fn lazy_cached_transport_does_not_bypass_eager_reachability_check() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let _lazy = zen_agent_client::connect_channel_lazy(&endpoint).unwrap();
    assert!(matches!(
        zen_agent_client::connect_channel(&endpoint).await,
        Err(zen_agent_client::ClientError::Unreachable { .. })
    ));
}

use tokio::net::TcpListener;
use tokio_stream::{wrappers::TcpListenerStream, Stream};
use tonic::{transport::Server, Request, Response, Status};
use zen_agent_client::submit_prompt;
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
struct StreamLifecycleService {
    turns: Arc<Mutex<Vec<String>>>,
    cancels: Arc<Mutex<Vec<CancelTurnRequest>>>,
}

#[tonic::async_trait]
impl SessionControl for StreamLifecycleService {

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
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        tokio::spawn(async move {
            let _ = tx
                .send(Ok(WatchSessionEventsReply {
                    session_id: "s".into(),
                    sequence_no: 1,
                    event_type: "AssistantTextDelta".into(),
                    payload_json: "{}".into(),
                    ..Default::default()
                }))
                .await;
            std::future::pending::<()>().await;
            drop(tx);
        });
        Ok(Response::new(Box::pin(
            tokio_stream::wrappers::ReceiverStream::new(rx),
        )))
    }
}
