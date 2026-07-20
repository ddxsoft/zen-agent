mod support;

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use agent_client_protocol::schema::v1::{
    ContentBlock, NewSessionRequest, PromptRequest, RequestPermissionRequest, SessionId,
    SessionUpdate, StopReason, TextContent,
};
use anyhow::Result;
use async_trait::async_trait;
use tempfile::TempDir;
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{oneshot, Notify},
    time::sleep,
};
use zen_agent_acp::{
    cancel::handle_cancel_notification,
    error::BridgeError,
    methods::{
        session_new::handle_session_new,
        session_prompt::{run_prompt_turn, AcpUpdatePort, WriteToken},
    },
    permission::{AcpPermissionPort, PermissionResponseWaiter},
    session_runtime::{AcpSessionRegistry, SessionHealth},
    turn::TurnRuntimeConfig,
    zen_client::{ZenGrpcSessionClient, ZenGrpcTurnClient},
};

#[derive(Default)]
struct Updates(Mutex<Vec<SessionUpdate>>);
#[async_trait]
impl AcpUpdatePort for Updates {
    async fn send_update_acked(
        &self,
        _: &str,
        update: SessionUpdate,
    ) -> Result<WriteToken, BridgeError> {
        let mut updates = self.0.lock().unwrap();
        updates.push(update);
        Ok(WriteToken::new(updates.len() as u64))
    }
}

#[derive(Default)]
struct BlockingPermission {
    entered: Notify,
    requests: Mutex<Vec<RequestPermissionRequest>>,
}
#[async_trait]
impl AcpPermissionPort for BlockingPermission {
    async fn send_permission_request(
        &self,
        request: RequestPermissionRequest,
    ) -> Result<PermissionResponseWaiter, BridgeError> {
        self.requests.lock().unwrap().push(request);
        self.entered.notify_one();
        Ok(PermissionResponseWaiter::new(std::future::pending()))
    }
}

struct Fixture {
    _temp: TempDir,
    sessions: ZenGrpcSessionClient,
    turns: ZenGrpcTurnClient,
    registry: AcpSessionRegistry,
    acp: String,
    shutdown: oneshot::Sender<()>,
    server: tokio::task::JoinHandle<Result<()>>,
}
impl Fixture {
    async fn start() -> Result<Self> {
        let temp = TempDir::new()?;
        let workspace = temp.path().join("workspace");
        let profile = workspace.join(".zen-agent");
        std::fs::create_dir_all(&profile)?;
        let mut config =
            zen_agent_service::config::resolve_service_config(None, None, Some(profile))?;
        config.scheduler.enabled = false;
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let endpoint = format!("http://{}", listener.local_addr()?);
        let (shutdown, rx) = oneshot::channel();
        let server = tokio::spawn(async move {
            zen_agent_service::run_with_listener_config_shutdown(listener, config, async move {
                let _ = rx.await;
            })
            .await
        });
        for _ in 0..40 {
            if TcpStream::connect(endpoint.trim_start_matches("http://"))
                .await
                .is_ok()
            {
                break;
            }
            sleep(Duration::from_millis(50)).await;
        }
        let sessions = ZenGrpcSessionClient::new(endpoint.clone());
        let registry = AcpSessionRegistry::new(1);
        let created =
            handle_session_new(NewSessionRequest::new(&workspace), &sessions, &registry).await?;
        Ok(Self {
            _temp: temp,
            sessions,
            turns: ZenGrpcTurnClient::new(endpoint),
            registry,
            acp: created.session_id.0.to_string(),
            shutdown,
            server,
        })
    }
    async fn stop(self) -> Result<()> {
        self.shutdown.send(()).ok();
        self.server.await??;
        Ok(())
    }
}

#[tokio::test]
async fn real_grpc_cancel_emits_service_terminal_and_releases_session() -> Result<()> {
    let fixture = Fixture::start().await?;
    let permissions = Arc::new(BlockingPermission::default());
    let updates = Arc::new(Updates::default());
    let prompt = tokio::spawn({
        let registry = fixture.registry.clone();
        let acp = fixture.acp.clone();
        let sessions = fixture.sessions.clone();
        let turns = fixture.turns.clone();
        let permissions = Arc::clone(&permissions);
        let updates = Arc::clone(&updates);
        async move {
            run_prompt_turn(
                "grpc-cancel".into(),
                PromptRequest::new(
                    SessionId::new(acp),
                    vec![ContentBlock::Text(TextContent::new(
                        "request approval to echo hello",
                    ))],
                ),
                &registry,
                &sessions,
                &turns,
                permissions.as_ref(),
                updates.as_ref(),
                TurnRuntimeConfig::new(Duration::from_secs(10)),
            )
            .await
        }
    });
    permissions.entered.notified().await;
    handle_cancel_notification(
        &fixture.acp,
        &fixture.registry,
        &fixture.turns,
        Duration::from_secs(2),
    )
    .await?;
    let response = prompt.await??;
    assert_eq!(response.stop_reason, StopReason::Cancelled);
    assert_eq!(permissions.requests.lock().unwrap().len(), 1);
    let state = fixture.registry.get_by_acp(&fixture.acp).await.unwrap();
    assert_eq!(state.health, SessionHealth::Ready);
    assert!(state.in_flight.is_none());
    assert!(updates
        .0
        .lock()
        .unwrap()
        .iter()
        .any(|u| matches!(u, SessionUpdate::ToolCallUpdate(_))));
    fixture.stop().await
}
