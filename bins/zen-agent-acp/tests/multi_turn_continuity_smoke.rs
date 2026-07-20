mod support;

use std::{sync::Mutex, time::Duration};

use agent_client_protocol::schema::v1::{
    ContentBlock, NewSessionRequest, PromptRequest, SessionId, SessionUpdate, StopReason,
    TextContent,
};
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use tempfile::TempDir;
use tokio::{
    net::{TcpListener, TcpStream},
    sync::oneshot,
    time::sleep,
};
use zen_agent_acp::{
    cancel::CancelTurnInput,
    error::BridgeError,
    methods::{
        session_new::handle_session_new,
        session_prompt::{run_prompt_turn, AcpUpdatePort, WriteToken},
    },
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

struct RecordingTurns {
    inner: ZenGrpcTurnClient,
    turn_ids: Mutex<Vec<String>>,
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
                turn_ids: Mutex::new(Vec::new()),
            },
            registry,
            acp_session_id: created.session_id.0.to_string(),
            shutdown,
            server,
        })
    }

    async fn run_prompt(&self, request_id: &str, prompt: &str) -> Result<TurnEvidence> {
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
            &support::permission::ScriptedPermissionPort::reject_once(),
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
