use std::{path::PathBuf, sync::Mutex, time::Duration};

use agent_client_protocol::schema::v1::{
    ContentBlock, NewSessionRequest, PromptRequest, SessionId, SessionUpdate, StopReason,
    TextContent, ToolCallStatus,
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
    session_runtime::AcpSessionRegistry,
    turn::TurnRuntimeConfig,
    zen_client::{ZenGrpcSessionClient, ZenGrpcTurnClient},
};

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

struct Harness {
    _temp: TempDir,
    workspace: PathBuf,
    endpoint: String,
    shutdown: oneshot::Sender<()>,
    server: tokio::task::JoinHandle<anyhow::Result<()>>,
}

impl Harness {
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
        Ok(Self {
            _temp: temp,
            workspace,
            endpoint,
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

async fn run(prompt: &str) -> Result<(StopReason, Vec<SessionUpdate>, Harness)> {
    let harness = Harness::start().await?;
    let sessions = ZenGrpcSessionClient::new(harness.endpoint.clone());
    let turns = ZenGrpcTurnClient::new(harness.endpoint.clone());
    let registry = AcpSessionRegistry::new(1);
    let created = handle_session_new(
        NewSessionRequest::new(harness.workspace.clone()),
        &sessions,
        &registry,
    )
    .await?;
    let updates = RecordingUpdates::default();
    let response = run_prompt_turn(
        "real-grpc-tool".into(),
        PromptRequest::new(
            SessionId::new(created.session_id.0.to_string()),
            vec![ContentBlock::Text(TextContent::new(prompt))],
        ),
        &registry,
        &sessions,
        &turns,
        &updates,
        TurnRuntimeConfig::new(Duration::from_secs(10)),
    )
    .await?;
    let recorded = updates.0.lock().unwrap().clone();
    Ok((response.stop_reason, recorded, harness))
}

fn statuses(updates: &[SessionUpdate]) -> Vec<ToolCallStatus> {
    updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::ToolCall(call) => Some(call.status),
            SessionUpdate::ToolCallUpdate(patch) => patch.fields.status,
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn real_grpc_normal_tool_turn_projects_full_lifecycle() -> Result<()> {
    let (reason, updates, harness) = run("use a tool to echo hello").await?;
    assert_eq!(reason, StopReason::EndTurn);
    assert_eq!(
        statuses(&updates),
        vec![
            ToolCallStatus::Pending,
            ToolCallStatus::InProgress,
            ToolCallStatus::Completed
        ]
    );
    harness.stop().await
}

#[tokio::test]
async fn real_grpc_denied_tool_turn_projects_failed_before_refusal() -> Result<()> {
    let (reason, updates, harness) = run("request approval to echo hello").await?;
    assert_eq!(reason, StopReason::Refusal);
    assert_eq!(
        statuses(&updates),
        vec![ToolCallStatus::Pending, ToolCallStatus::Failed]
    );
    harness.stop().await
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
