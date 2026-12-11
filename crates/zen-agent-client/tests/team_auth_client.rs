use std::{
    pin::Pin,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
};
use tokio::net::TcpListener;
use tokio_stream::{wrappers::TcpListenerStream, Stream};
use tokio_util::sync::CancellationToken;
use tonic::{transport::Server, Request, Response, Status};
use zen_agent_client::auth::{InMemoryProtectedSecretBackend, TeamAuthClient};
use zen_agent_proto::control::{
    session_control_server::{SessionControl, SessionControlServer},
    team_auth_control_server::{TeamAuthControl, TeamAuthControlServer},
    *,
};

#[derive(Clone, Default)]
struct Fixture {
    headers: Arc<Mutex<Vec<Option<String>>>>,
    pending: Arc<AtomicBool>,
    fail_revoke: Arc<AtomicBool>,
    revoked: Arc<AtomicUsize>,
    polls: Arc<AtomicUsize>,
    pending_seen: Arc<tokio::sync::Notify>,
    disabled: Arc<AtomicBool>,
}
impl Fixture {
    fn record<T>(&self, req: &Request<T>) -> Result<(), Status> {
        let header = req
            .metadata()
            .get("authorization")
            .map(|s| s.to_str().unwrap().to_owned());
        self.headers.lock().unwrap().push(header.clone());
        if header.as_deref() != Some(&format!("Bearer zen_{}", "a".repeat(64))) {
            return Err(Status::unauthenticated("missing token"));
        }
        Ok(())
    }
}
#[tonic::async_trait]
impl TeamAuthControl for Fixture {
    async fn start_device_login(
        &self,
        _: Request<StartDeviceLoginRequest>,
    ) -> Result<Response<StartDeviceLoginReply>, Status> {
        if self.disabled.load(Ordering::SeqCst) {
            return Err(Status::unavailable("login_not_configured"));
        }
        Ok(Response::new(StartDeviceLoginReply {
            device_secret: "private-device-secret".into(),
            user_code: "ABCD-EFGH".into(),
            verification_uri: "https://login.example/confirm".into(),
            expires_in: 10,
            interval: 1,
        }))
    }
    async fn poll_device_login(
        &self,
        _: Request<PollDeviceLoginRequest>,
    ) -> Result<Response<PollDeviceLoginReply>, Status> {
        self.polls.fetch_add(1, Ordering::SeqCst);
        let pending = self.pending.load(Ordering::SeqCst);
        if pending {
            self.pending_seen.notify_one();
        }
        Ok(Response::new(PollDeviceLoginReply {
            status: if pending {
                "authorization_pending"
            } else {
                "complete"
            }
            .into(),
            token: if pending {
                String::new()
            } else {
                format!("zen_{}", "a".repeat(64))
            },
            user_id: "user-a".into(),
            expires_in: 600,
        }))
    }
    async fn who_am_i(
        &self,
        req: Request<TeamWhoAmIRequest>,
    ) -> Result<Response<TeamWhoAmIReply>, Status> {
        self.record(&req)?;
        Ok(Response::new(TeamWhoAmIReply {
            user_id: "user-a".into(),
            display_name: "Alice".into(),
            org_role: "member".into(),
        }))
    }
    async fn revoke_current_token(
        &self,
        req: Request<RevokeCurrentTokenRequest>,
    ) -> Result<Response<RevokeCurrentTokenReply>, Status> {
        self.record(&req)?;
        if self.fail_revoke.load(Ordering::SeqCst) {
            return Err(Status::unavailable("fixture down"));
        }
        self.revoked.fetch_add(1, Ordering::SeqCst);
        Ok(Response::new(RevokeCurrentTokenReply {}))
    }
}
#[tonic::async_trait]
impl SessionControl for Fixture {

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
    async fn watch_session_events(
        &self,
        req: Request<WatchSessionEventsRequest>,
    ) -> Result<Response<Self::WatchSessionEventsStream>, Status> {
        self.record(&req)?;
        Ok(Response::new(Box::pin(tokio_stream::iter([Ok(
            WatchSessionEventsReply::default(),
        )]))))
    }
    async fn get_session_shell(
        &self,
        _: Request<GetSessionShellRequest>,
    ) -> Result<Response<GetSessionShellReply>, Status> {
        Err(Status::unimplemented("unused"))
    }
    async fn start_session(
        &self,
        _: Request<StartSessionRequest>,
    ) -> Result<Response<StartSessionReply>, Status> {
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
}

#[tokio::test]
async fn device_login_shared_transport_scoping_logout_and_cancel() {
    let fixture = Fixture::default();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let svc = fixture.clone();
    let server = tokio::spawn(async move {
        Server::builder()
            .add_service(TeamAuthControlServer::new(svc.clone()))
            .add_service(SessionControlServer::new(svc))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    let backend = InMemoryProtectedSecretBackend::default();
    let auth = TeamAuthClient::with_backend(endpoint.clone(), backend.clone()).unwrap();
    // Keep a channel created before login: every call must read current credentials.
    let channel = auth.channel().await.unwrap();
    let mut unary = team_auth_control_client::TeamAuthControlClient::new(channel.clone());
    let mut events = session_control_client::SessionControlClient::new(channel);
    let cancel = CancellationToken::new();
    let identity = auth
        .login("cli", "fixture", &cancel, |info| {
            assert_eq!(info.user_code, "ABCD-EFGH");
            assert_eq!(info.verification_uri, "https://login.example/confirm");
            assert!(!format!("{info:?}").contains("private-device-secret"));
        })
        .await
        .unwrap();
    assert_eq!(identity.user_id, "user-a");
    unary.who_am_i(TeamWhoAmIRequest {}).await.unwrap();
    events
        .watch_session_events(WatchSessionEventsRequest::default())
        .await
        .unwrap()
        .into_inner()
        .message()
        .await
        .unwrap()
        .unwrap();
    let other =
        TeamAuthClient::with_backend(endpoint.replace("127.0.0.1", "localhost"), backend).unwrap();
    let error = other.status().await.unwrap_err().to_string();
    assert!(error.contains("auth login"));
    assert_eq!(fixture.headers.lock().unwrap().last().unwrap(), &None);
    let result = auth.logout().await.unwrap();
    assert!(result.revoked);
    assert_eq!(fixture.revoked.load(Ordering::SeqCst), 1);
    assert!(unary.who_am_i(TeamWhoAmIRequest {}).await.is_err());
    auth.login("cli", "fixture", &cancel, |_| {}).await.unwrap();
    fixture.fail_revoke.store(true, Ordering::SeqCst);
    let result = auth.logout().await.unwrap();
    assert!(!result.revoked);
    assert!(result.warning.unwrap().contains("local credential cleared"));
    assert!(auth.status().await.is_err());
    fixture.pending.store(true, Ordering::SeqCst);
    let stopped = CancellationToken::new();
    let trigger = stopped.clone();
    let before = fixture.polls.load(Ordering::SeqCst);
    let seen = fixture.pending_seen.clone();
    tokio::spawn(async move {
        seen.notified().await;
        trigger.cancel();
    });
    let result = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        auth.login("cli", "fixture", &stopped, |_| {}),
    )
    .await
    .unwrap();
    assert!(result.unwrap_err().to_string().contains("cancel"));
    assert_eq!(fixture.polls.load(Ordering::SeqCst), before + 1);
    fixture.disabled.store(true, Ordering::SeqCst);
    assert!(auth
        .login("cli", "fixture", &cancel, |_| {})
        .await
        .unwrap_err()
        .to_string()
        .contains("administrator"));
    assert!(TeamAuthClient::new("http://example.com:50051").is_err());
    server.abort();
}
