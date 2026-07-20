mod support;

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use agent_client_protocol::schema::v1::{
    ContentBlock, NewSessionRequest, PromptRequest, RequestPermissionRequest, SessionId,
    SessionUpdate, StopReason, TextContent,
};
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use tempfile::TempDir;
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{oneshot, Notify},
    time::sleep,
};
use zen_agent_acp::{
    cancel::{handle_cancel_notification, CancelTurnInput},
    error::BridgeError,
    methods::{
        session_new::handle_session_new,
        session_prompt::{run_prompt_turn, AcpUpdatePort, WriteToken},
    },
    permission::{AcpPermissionPort, PermissionResponseWaiter},
    session_runtime::{AcpSessionRegistry, AcpSessionState, SessionHealth},
    turn::TurnRuntimeConfig,
    zen_client::{
        ApprovalDecisionInput, ZenEventWatcher, ZenGrpcSessionClient, ZenGrpcTurnClient,
        ZenTurnPort,
    },
};
use zen_agent_client::{ApprovalResponseSnapshot, CancelTurnSnapshot, SubmitPromptSnapshot};

#[derive(Default)]
struct RecordingUpdates(Mutex<Vec<SessionUpdate>>);

#[async_trait]
impl AcpUpdatePort for RecordingUpdates {
    async fn send_update_acked(
        &self,
        _: &str,
        update: SessionUpdate,
    ) -> Result<WriteToken, BridgeError> {
        let mut updates = self.0.lock().expect("updates lock");
        updates.push(update);
        Ok(WriteToken::new(updates.len() as u64))
    }
}

#[derive(Clone)]
struct RecordingTurns {
    inner: ZenGrpcTurnClient,
    turn_ids: Arc<Mutex<Vec<String>>>,
}

#[async_trait]
impl ZenTurnPort for RecordingTurns {
    async fn establish_event_watcher(
        &self,
        zen_session_id: &str,
        after_sequence_no: u64,
    ) -> Result<Box<dyn ZenEventWatcher>, BridgeError> {
        self.inner
            .establish_event_watcher(zen_session_id, after_sequence_no)
            .await
    }

    async fn submit_prompt_with_turn(
        &self,
        zen_session_id: &str,
        turn_id: &str,
        prompt_text: String,
    ) -> Result<SubmitPromptSnapshot, BridgeError> {
        let reply = self
            .inner
            .submit_prompt_with_turn(zen_session_id, turn_id, prompt_text)
            .await?;
        self.turn_ids
            .lock()
            .expect("turn ids lock")
            .push(reply.turn_id.clone());
        Ok(reply)
    }

    async fn respond_approval(
        &self,
        input: ApprovalDecisionInput,
    ) -> Result<ApprovalResponseSnapshot, BridgeError> {
        self.inner.respond_approval(input).await
    }

    async fn cancel_turn(&self, input: CancelTurnInput) -> Result<CancelTurnSnapshot, BridgeError> {
        self.inner.cancel_turn(input).await
    }
}

struct TurnEvidence {
    turn_id: String,
    stop_reason: StopReason,
    cursor: u64,
}

struct ContinuityFixture {
    _temp: TempDir,
    sessions: ZenGrpcSessionClient,
    turns: RecordingTurns,
    registry: AcpSessionRegistry,
    acp_session_id: String,
    shutdown: oneshot::Sender<()>,
    server: tokio::task::JoinHandle<Result<()>>,
}

impl ContinuityFixture {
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
        let (shutdown, shutdown_rx) = oneshot::channel();
        let server = tokio::spawn(async move {
            zen_agent_service::run_with_listener_config_shutdown(listener, config, async move {
                let _ = shutdown_rx.await;
            })
            .await
        });
        wait_until_ready(&endpoint).await?;
        let sessions = ZenGrpcSessionClient::new(endpoint.clone());
        let registry = AcpSessionRegistry::new(1);
        let created =
            handle_session_new(NewSessionRequest::new(&workspace), &sessions, &registry).await?;
        Ok(Self {
            _temp: temp,
            sessions,
            turns: RecordingTurns {
                inner: ZenGrpcTurnClient::new(endpoint),
                turn_ids: Arc::new(Mutex::new(Vec::new())),
            },
            registry,
            acp_session_id: created.session_id.0.to_string(),
            shutdown,
            server,
        })
    }

    async fn run_prompt(&self, request_id: &str, prompt: &str) -> Result<TurnEvidence> {
        self.run_prompt_with_permission(
            request_id,
            prompt,
            &support::permission::ScriptedPermissionPort::reject_once(),
        )
        .await
    }

    async fn run_prompt_with_permission(
        &self,
        request_id: &str,
        prompt: &str,
        permissions: &dyn AcpPermissionPort,
    ) -> Result<TurnEvidence> {
        let before = self.turns.turn_ids.lock().expect("turn ids lock").len();
        let updates = RecordingUpdates::default();
        let response = run_prompt_turn(
            request_id.to_owned(),
            PromptRequest::new(
                SessionId::new(self.acp_session_id.clone()),
                vec![ContentBlock::Text(TextContent::new(prompt))],
            ),
            &self.registry,
            &self.sessions,
            &self.turns,
            permissions,
            &updates,
            TurnRuntimeConfig::new(Duration::from_secs(10)),
        )
        .await?;
        let turn_id = self.turns.turn_ids.lock().expect("turn ids lock")[before].clone();
        let cursor = self.session_state().await.cursor;
        Ok(TurnEvidence {
            turn_id,
            stop_reason: response.stop_reason,
            cursor,
        })
    }

    async fn run_cancelled_prompt(&self, request_id: &str, prompt: &str) -> Result<TurnEvidence> {
        let before = self.turns.turn_ids.lock().expect("turn ids lock").len();
        let permissions = Arc::new(BlockingPermission::default());
        let updates = Arc::new(RecordingUpdates::default());
        let task = tokio::spawn({
            let registry = self.registry.clone();
            let sessions = self.sessions.clone();
            let turns = self.turns.clone();
            let acp_session_id = self.acp_session_id.clone();
            let permissions = Arc::clone(&permissions);
            let updates = Arc::clone(&updates);
            let request_id = request_id.to_owned();
            let prompt = prompt.to_owned();
            async move {
                run_prompt_turn(
                    request_id,
                    PromptRequest::new(
                        SessionId::new(acp_session_id),
                        vec![ContentBlock::Text(TextContent::new(prompt))],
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
            &self.acp_session_id,
            &self.registry,
            &self.turns,
            Duration::from_secs(2),
        )
        .await?;
        let response = task.await??;
        let turn_id = self.turns.turn_ids.lock().expect("turn ids lock")[before].clone();
        Ok(TurnEvidence {
            turn_id,
            stop_reason: response.stop_reason,
            cursor: self.session_state().await.cursor,
        })
    }

    async fn session_state(&self) -> AcpSessionState {
        self.registry
            .get_by_acp(&self.acp_session_id)
            .await
            .expect("registered ACP session")
    }

    async fn stop(self) -> Result<()> {
        self.shutdown.send(()).ok();
        self.server.await??;
        Ok(())
    }
}

#[derive(Default)]
struct BlockingPermission {
    entered: Notify,
}

#[async_trait]
impl AcpPermissionPort for BlockingPermission {
    async fn send_permission_request(
        &self,
        _: RequestPermissionRequest,
    ) -> Result<PermissionResponseWaiter, BridgeError> {
        self.entered.notify_one();
        Ok(PermissionResponseWaiter::new(std::future::pending()))
    }
}

#[tokio::test]
async fn normal_turn_reuses_session_with_new_turn_and_cursor() -> Result<()> {
    let fixture = ContinuityFixture::start().await?;
    let first = fixture.run_prompt("continuity-1", "first prompt").await?;
    let second = fixture.run_prompt("continuity-2", "second prompt").await?;

    assert_eq!(first.stop_reason, StopReason::EndTurn);
    assert_eq!(second.stop_reason, StopReason::EndTurn);
    assert_ne!(first.turn_id, second.turn_id);
    assert!(second.cursor > first.cursor);
    let state = fixture.session_state().await;
    assert_eq!(state.health, SessionHealth::Ready);
    assert!(state.in_flight.is_none());
    fixture.stop().await
}

#[tokio::test]
async fn allow_end_turn_then_next_prompt_reuses_same_session() -> Result<()> {
    let fixture = ContinuityFixture::start().await?;
    let allowed = fixture
        .run_prompt_with_permission(
            "allow-1",
            "request approval to echo hello",
            &support::permission::ScriptedPermissionPort::approve_once(),
        )
        .await?;
    let next = fixture.run_prompt("allow-2", "hello after allow").await?;

    assert_eq!(allowed.stop_reason, StopReason::EndTurn);
    assert_eq!(next.stop_reason, StopReason::EndTurn);
    assert_ne!(allowed.turn_id, next.turn_id);
    assert!(next.cursor > allowed.cursor);
    let state = fixture.session_state().await;
    assert_eq!(state.health, SessionHealth::Ready);
    assert!(state.in_flight.is_none());
    assert!(fixture
        .registry
        .shutdown_snapshot()
        .await
        .pending_permissions
        .is_empty());
    fixture.stop().await
}

#[tokio::test]
async fn reject_refusal_then_next_prompt_reuses_same_session() -> Result<()> {
    let fixture = ContinuityFixture::start().await?;
    let rejected = fixture
        .run_prompt_with_permission(
            "reject-1",
            "request approval to echo hello",
            &support::permission::ScriptedPermissionPort::reject_once(),
        )
        .await?;
    let next = fixture.run_prompt("reject-2", "hello after reject").await?;

    assert_eq!(rejected.stop_reason, StopReason::Refusal);
    assert_eq!(next.stop_reason, StopReason::EndTurn);
    assert_ne!(rejected.turn_id, next.turn_id);
    assert!(next.cursor > rejected.cursor);
    let state = fixture.session_state().await;
    assert_eq!(state.health, SessionHealth::Ready);
    assert!(state.in_flight.is_none());
    assert!(fixture
        .registry
        .shutdown_snapshot()
        .await
        .pending_permissions
        .is_empty());
    fixture.stop().await
}

#[tokio::test]
async fn cancel_then_next_prompt_reuses_same_session() -> Result<()> {
    let fixture = ContinuityFixture::start().await?;
    let cancelled = fixture
        .run_cancelled_prompt("cancel-1", "request approval to echo hello")
        .await?;
    let next = fixture.run_prompt("cancel-2", "hello after cancel").await?;

    assert_eq!(cancelled.stop_reason, StopReason::Cancelled);
    assert_eq!(next.stop_reason, StopReason::EndTurn);
    assert_ne!(cancelled.turn_id, next.turn_id);
    assert!(next.cursor > cancelled.cursor);
    let state = fixture.session_state().await;
    assert_eq!(state.health, SessionHealth::Ready);
    assert!(state.in_flight.is_none());
    fixture.stop().await
}

async fn wait_until_ready(endpoint: &str) -> Result<()> {
    for _ in 0..40 {
        if TcpStream::connect(endpoint.trim_start_matches("http://"))
            .await
            .is_ok()
        {
            return Ok(());
        }
        sleep(Duration::from_millis(50)).await;
    }
    Err(anyhow!("service did not become ready"))
}
