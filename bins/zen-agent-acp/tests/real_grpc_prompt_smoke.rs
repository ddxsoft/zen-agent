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
    session_runtime::AcpSessionRegistry,
    turn::TurnRuntimeConfig,
    zen_client::{ZenGrpcSessionClient, ZenGrpcTurnClient},
};

#[derive(Default)]
struct RecordingUpdates {
    updates: Mutex<Vec<SessionUpdate>>,
}

#[async_trait]
impl AcpUpdatePort for RecordingUpdates {
    async fn send_update_acked(
        &self,
        _acp_session_id: &str,
        update: SessionUpdate,
    ) -> Result<WriteToken, BridgeError> {
        let mut updates = self.updates.lock().expect("updates lock");
        updates.push(update);
        Ok(WriteToken::new(updates.len() as u64))
    }
}

#[tokio::test]
async fn real_grpc_prompt_streams_update_before_end_turn() -> Result<()> {
    let temp = TempDir::new()?;
    let workspace = temp.path().join("workspace");
    let profile = workspace.join(".zen-agent");
    std::fs::create_dir_all(&profile)?;
    let mut config = zen_agent_service::config::resolve_service_config(None, None, Some(profile))?;
    config.scheduler.enabled = false;

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let server = tokio::spawn(async move {
        zen_agent_service::run_with_listener_config_shutdown(listener, config, async move {
            let _ = shutdown_rx.await;
        })
        .await
    });
    wait_until_ready(&endpoint).await?;

    let sessions = ZenGrpcSessionClient::new(endpoint.clone());
    let turns = ZenGrpcTurnClient::new(endpoint);
    let registry = AcpSessionRegistry::new(1);
    let created =
        handle_session_new(NewSessionRequest::new(workspace), &sessions, &registry).await?;
    let updates = RecordingUpdates::default();
    let response = run_prompt_turn(
        "real-grpc-prompt-1".to_owned(),
        PromptRequest::new(
            SessionId::new(created.session_id.0.to_string()),
            vec![ContentBlock::Text(TextContent::new("hello over real grpc"))],
        ),
        &registry,
        &sessions,
        &turns,
        &support::permission::ScriptedPermissionPort::reject_once(),
        &updates,
        TurnRuntimeConfig::new(Duration::from_secs(10)),
    )
    .await?;

    assert_eq!(response.stop_reason, StopReason::EndTurn);
    let recorded = updates.updates.lock().expect("updates lock").clone();
    assert!(
        !recorded.is_empty(),
        "real service must emit an agent message chunk"
    );
    let text = recorded
        .into_iter()
        .filter_map(|update| match update {
            SessionUpdate::AgentMessageChunk(chunk) => match chunk.content {
                ContentBlock::Text(text) => Some(text.text),
                _ => None,
            },
            _ => None,
        })
        .collect::<String>();
    assert!(text.contains("stub-echo: hello over real grpc"));

    shutdown_tx.send(()).ok();
    server.await??;
    Ok(())
}

#[tokio::test]
async fn real_grpc_approval_denial_is_fail_closed() -> Result<()> {
    let temp = TempDir::new()?;
    let workspace = temp.path().join("workspace");
    let profile = workspace.join(".zen-agent");
    std::fs::create_dir_all(&profile)?;
    let mut config = zen_agent_service::config::resolve_service_config(None, None, Some(profile))?;
    config.scheduler.enabled = false;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let server = tokio::spawn(async move {
        zen_agent_service::run_with_listener_config_shutdown(listener, config, async move {
            let _ = shutdown_rx.await;
        })
        .await
    });
    wait_until_ready(&endpoint).await?;
    let sessions = ZenGrpcSessionClient::new(endpoint.clone());
    let turns = ZenGrpcTurnClient::new(endpoint);
    let registry = AcpSessionRegistry::new(1);
    let created =
        handle_session_new(NewSessionRequest::new(workspace), &sessions, &registry).await?;
    let updates = RecordingUpdates::default();
    let response = run_prompt_turn(
        "real-grpc-approval-1".to_owned(),
        PromptRequest::new(
            SessionId::new(created.session_id.0.to_string()),
            vec![ContentBlock::Text(TextContent::new(
                "request approval to echo hello",
            ))],
        ),
        &registry,
        &sessions,
        &turns,
        &support::permission::ScriptedPermissionPort::reject_once(),
        &updates,
        TurnRuntimeConfig::new(Duration::from_secs(10)),
    )
    .await?;
    assert_eq!(response.stop_reason, StopReason::Refusal);
    let recorded = updates.updates.lock().expect("updates lock").clone();
    assert!(recorded
        .iter()
        .any(|update| matches!(update, SessionUpdate::ToolCallUpdate(_))));
    shutdown_tx.send(()).ok();
    server.await??;
    Ok(())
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
