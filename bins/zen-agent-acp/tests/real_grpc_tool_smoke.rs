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
    map::tool_calls::{APPROVAL_DENIED_SUMMARY, TOOL_FAILURE_REASON_META_KEY},
    methods::{
        session_new::handle_session_new,
        session_prompt::{run_prompt_turn, AcpUpdatePort, WriteToken},
    },
    session_runtime::{AcpSessionRegistry, SessionHealth},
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

async fn run(
    prompt: &str,
) -> Result<(
    StopReason,
    Vec<SessionUpdate>,
    AcpSessionRegistry,
    String,
    Harness,
)> {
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
    let acp_session_id = created.session_id.0.to_string();
    let updates = RecordingUpdates::default();
    let response = run_prompt_turn(
        "real-grpc-tool".into(),
        PromptRequest::new(
            SessionId::new(acp_session_id.clone()),
            vec![ContentBlock::Text(TextContent::new(prompt))],
        ),
        &registry,
        &sessions,
        &turns,
        &support::permission::ScriptedPermissionPort::reject_once(),
        &updates,
        TurnRuntimeConfig::new(Duration::from_secs(10)),
    )
    .await?;
    let recorded = updates.0.lock().unwrap().clone();
    Ok((
        response.stop_reason,
        recorded,
        registry,
        acp_session_id,
        harness,
    ))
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

fn tool_call_ids(updates: &[SessionUpdate]) -> Vec<String> {
    updates
        .iter()
        .filter_map(|update| match update {
            SessionUpdate::ToolCall(call) => Some(call.tool_call_id.0.to_string()),
            SessionUpdate::ToolCallUpdate(patch) => Some(patch.tool_call_id.0.to_string()),
            _ => None,
        })
        .collect()
}

fn tool_wire(updates: &[SessionUpdate]) -> Vec<serde_json::Value> {
    updates
        .iter()
        .filter(|update| {
            matches!(
                update,
                SessionUpdate::ToolCall(_) | SessionUpdate::ToolCallUpdate(_)
            )
        })
        .map(|update| serde_json::to_value(update).expect("serialize official ACP update"))
        .collect()
}

fn assert_stable_non_empty_tool_id(updates: &[SessionUpdate]) {
    let ids = tool_call_ids(updates);
    assert!(!ids.is_empty());
    assert!(!ids[0].is_empty());
    assert!(ids.iter().all(|id| id == &ids[0]));
}

fn assert_forbidden_tool_fields_absent(values: &[serde_json::Value]) {
    for value in values {
        for key in ["rawInput", "rawOutput", "locations", "diff", "terminal"] {
            assert!(value.get(key).is_none(), "forbidden field {key}: {value}");
        }
    }
}

async fn assert_runtime_released(registry: &AcpSessionRegistry, acp_session_id: &str) {
    let state = registry
        .get_by_acp(acp_session_id)
        .await
        .expect("registered ACP session");
    assert_eq!(state.health, SessionHealth::Ready);
    assert_eq!(state.in_flight, None);
    let shutdown = registry.shutdown_snapshot().await;
    assert!(shutdown.in_flight.is_empty());
    assert!(shutdown.pending_approvals.is_empty());
}

#[tokio::test]
async fn real_grpc_normal_tool_turn_projects_full_lifecycle() -> Result<()> {
    let (reason, updates, registry, acp_session_id, harness) =
        run("use a tool to echo hello").await?;
    assert_eq!(reason, StopReason::EndTurn);
    assert_eq!(
        statuses(&updates),
        vec![
            ToolCallStatus::Pending,
            ToolCallStatus::InProgress,
            ToolCallStatus::Completed,
        ]
    );
    assert_stable_non_empty_tool_id(&updates);
    let wire = tool_wire(&updates);
    assert_eq!(wire.len(), 3);
    assert_forbidden_tool_fields_absent(&wire);
    let summary = wire[2]["content"][0]["content"]["text"]
        .as_str()
        .expect("completed summary text");
    assert!(!summary.is_empty());
    assert!(summary.len() <= 16_384);
    assert!(wire[2].get("_meta").is_none());
    assert_runtime_released(&registry, &acp_session_id).await;
    harness.stop().await
}

#[tokio::test]
async fn real_grpc_denied_tool_turn_projects_failed_before_refusal() -> Result<()> {
    let (reason, updates, registry, acp_session_id, harness) =
        run("request approval to echo hello").await?;
    assert_eq!(reason, StopReason::Refusal);
    assert_eq!(
        statuses(&updates),
        vec![ToolCallStatus::Pending, ToolCallStatus::Failed]
    );
    assert_stable_non_empty_tool_id(&updates);
    let wire = tool_wire(&updates);
    assert_eq!(wire.len(), 2);
    assert_forbidden_tool_fields_absent(&wire);
    assert_eq!(
        wire[1]["_meta"][TOOL_FAILURE_REASON_META_KEY],
        serde_json::json!("denied")
    );
    assert_eq!(
        wire[1]["content"][0]["content"]["text"],
        serde_json::json!(APPROVAL_DENIED_SUMMARY)
    );
    assert_runtime_released(&registry, &acp_session_id).await;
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
mod support;
