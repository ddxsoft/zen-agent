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
    error::BridgeError,
    methods::{
        session_new::handle_session_new,
        session_prompt::{run_prompt_turn, AcpUpdatePort, WriteToken},
    },
    session_runtime::{AcpSessionRegistry, SessionHealth},
    turn::TurnRuntimeConfig,
    zen_client::{
        ApprovalDecisionInput, ZenEventWatcher, ZenGrpcSessionClient, ZenGrpcTurnClient,
        ZenTurnPort,
    },
};
use zen_agent_client::{ApprovalResponseSnapshot, ApprovalScopeSnapshot, SubmitPromptSnapshot};

#[derive(Default)]
struct RecordingUpdates(Mutex<Vec<SessionUpdate>>);

#[async_trait]
impl AcpUpdatePort for RecordingUpdates {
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

struct RecordingTurns {
    inner: ZenGrpcTurnClient,
    turn_id: Mutex<Option<String>>,
    approval_reply: Mutex<Option<ApprovalResponseSnapshot>>,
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
        *self.turn_id.lock().unwrap() = Some(reply.turn_id.clone());
        Ok(reply)
    }

    async fn respond_approval(
        &self,
        input: ApprovalDecisionInput,
    ) -> Result<ApprovalResponseSnapshot, BridgeError> {
        let reply = self.inner.respond_approval(input).await?;
        *self.approval_reply.lock().unwrap() = Some(reply.clone());
        Ok(reply)
    }

    async fn cancel_turn(
        &self,
        input: zen_agent_acp::cancel::CancelTurnInput,
    ) -> Result<zen_agent_client::CancelTurnSnapshot, BridgeError> {
        self.inner.cancel_turn(input).await
    }
}

struct RealPermissionFixture {
    _temp: TempDir,
    sessions: ZenGrpcSessionClient,
    turns: RecordingTurns,
    registry: AcpSessionRegistry,
    acp_session_id: String,
    shutdown: oneshot::Sender<()>,
    server: tokio::task::JoinHandle<Result<()>>,
}

struct RealPromptOutcome {
    response: agent_client_protocol::schema::v1::PromptResponse,
    turn_id: String,
    approval_reply: ApprovalResponseSnapshot,
    updates: Vec<SessionUpdate>,
}

impl RealPermissionFixture {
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
                turn_id: Mutex::new(None),
                approval_reply: Mutex::new(None),
            },
            registry,
            acp_session_id: created.session_id.0.to_string(),
            shutdown,
            server,
        })
    }

    async fn run_prompt(
        &self,
        prompt: &str,
        permissions: &support::permission::ScriptedPermissionPort,
    ) -> Result<RealPromptOutcome> {
        let updates = RecordingUpdates::default();
        let response = run_prompt_turn(
            "real-grpc-permission".into(),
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
        let recorded_updates = updates.0.lock().unwrap().clone();
        Ok(RealPromptOutcome {
            response,
            turn_id: self.turns.turn_id.lock().unwrap().clone().unwrap(),
            approval_reply: self.turns.approval_reply.lock().unwrap().clone().unwrap(),
            updates: recorded_updates,
        })
    }

    async fn session_health(&self) -> SessionHealth {
        self.registry
            .get_by_acp(&self.acp_session_id)
            .await
            .unwrap()
            .health
    }

    async fn shutdown(self) -> Result<()> {
        self.shutdown.send(()).ok();
        self.server.await??;
        Ok(())
    }
}

#[tokio::test]
async fn real_grpc_allow_preserves_identity_and_continues_to_end_turn() -> Result<()> {
    let fixture = RealPermissionFixture::start().await?;
    let permissions = support::permission::ScriptedPermissionPort::approve_once();
    let first = fixture
        .run_prompt("request approval to echo hello", &permissions)
        .await?;
    assert_eq!(first.response.stop_reason, StopReason::EndTurn);
    assert_eq!(permissions.requests().len(), 1);
    assert!(!first.turn_id.is_empty());
    assert_eq!(first.approval_reply.turn_id, first.turn_id);
    assert_eq!(
        first.approval_reply.effective_scope,
        ApprovalScopeSnapshot::Once
    );
    assert_eq!(
        first.approval_reply.tool_call_id,
        permissions.requests()[0].tool_call.tool_call_id.0.as_ref()
    );
    assert_eq!(fixture.session_health().await, SessionHealth::Ready);
    fixture.shutdown().await
}

#[tokio::test]
async fn real_grpc_reject_preserves_identity_and_returns_refusal_after_tool_failure() -> Result<()>
{
    let fixture = RealPermissionFixture::start().await?;
    let permissions = support::permission::ScriptedPermissionPort::reject_once();
    let first = fixture
        .run_prompt("request approval to echo hello", &permissions)
        .await?;
    assert_eq!(first.response.stop_reason, StopReason::Refusal);
    assert_eq!(
        first.approval_reply.effective_scope,
        ApprovalScopeSnapshot::Once
    );
    assert!(first
        .updates
        .iter()
        .any(|update| matches!(update, SessionUpdate::ToolCallUpdate(_))));
    assert_eq!(first.approval_reply.turn_id, first.turn_id);
    assert_eq!(fixture.session_health().await, SessionHealth::Ready);
    fixture.shutdown().await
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
