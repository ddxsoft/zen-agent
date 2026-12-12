#[path = "support/v0221_product_server.rs"]
#[allow(dead_code)]
mod product_server;

use anyhow::Result;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ModelMessage,
    ModelMessageRole, ModelToolCall, NormalizedProviderError,
};
use zen_agent_ports::{ChatModelPort, RuntimeEventStorePort};
use zen_agent_proto::control::{
    approval_control_client::ApprovalControlClient, session_control_client::SessionControlClient,
    RespondApprovalRequest, SubmitPromptRequest,
};

struct GatedRecallModel {
    started: Arc<Notify>,
    release: Arc<Notify>,
    fail: bool,
    recall_first: bool,
}

#[async_trait::async_trait]
impl ChatModelPort for GatedRecallModel {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        if !self.recall_first
            || request
                .messages
                .iter()
                .any(|m| m.role == ModelMessageRole::Tool)
        {
            self.started.notify_one();
            self.release.notified().await;
            if self.fail {
                return Err(NormalizedProviderError::auth_rejected(401).into());
            }
            return Ok(ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant(
                        "recall-completed-after-client-deadline",
                    ),
                },
            });
        }
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::ToolCalls {
                tool_calls: vec![ModelToolCall {
                    tool_call_id: "recall-call".into(),
                    tool_name: "memory.recall_on_demand".into(),
                    arguments_json: serde_json::json!({
                        "query_text":"briefing", "scopes":["USER","WORKSPACE"],
                        "limit":5, "char_budget":2000
                    })
                    .to_string(),
                }],
            },
        })
    }
    fn provider_label(&self) -> String {
        "deadline-regression".into()
    }
    fn model_label(&self) -> String {
        "gated-local-model".into()
    }
    fn max_context_units(&self) -> Option<u32> {
        Some(131072)
    }
}

#[tokio::test]
async fn accepted_approval_finishes_after_client_deadline() -> Result<()> {
    exercise(true, false).await
}

#[tokio::test]
async fn accepted_approval_records_failure_after_client_deadline() -> Result<()> {
    exercise(true, true).await
}

#[tokio::test]
async fn connected_approval_caller_keeps_terminal_response_semantics() -> Result<()> {
    exercise(false, false).await
}

#[tokio::test]
async fn accepted_initial_prompt_finishes_after_client_deadline() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(dir.path())?;
    let mut config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    config.workspace_root = dir.path().into();
    config.database_url = format!("sqlite://{}", dir.path().join("runtime.sqlite3").display());
    config.sandbox = None;
    config.approval = None;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    config.bind_address = listener.local_addr()?;
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let service = product_server::OwnedProductService::start(
        &config,
        listener,
        None,
        Arc::new(GatedRecallModel {
            started: started.clone(),
            release: release.clone(),
            fail: false,
            recall_first: false,
        }),
    )
    .await?;
    let channel = tonic::transport::Endpoint::from_shared(service.endpoint.clone())?
        .timeout(Duration::from_millis(150))
        .connect()
        .await?;
    let request = SubmitPromptRequest {
        subagent_preset: None,
        session_id: service.session.clone(),
        prompt_text: "Find earlier briefings".into(),
        ..Default::default()
    };
    let response = tokio::spawn(async move {
        SessionControlClient::new(channel)
            .submit_prompt(request)
            .await
    });
    tokio::time::timeout(Duration::from_secs(3), started.notified()).await?;
    assert!(
        response.await?.is_err(),
        "short client deadline must expire"
    );
    tokio::time::sleep(Duration::from_millis(50)).await;
    release.notify_one();
    let finished = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let tasks = zen_agent_client::list_tasks(service.endpoint.clone()).await?;
            if tasks.iter().any(|task| {
                task.session_id == service.session && task.lifecycle_state == "COMPLETED"
            }) {
                return Ok::<_, anyhow::Error>(());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        finished.is_ok(),
        "initial prompt stranded after client deadline"
    );
    finished??;
    service.stop().await
}

async fn exercise(client_deadline: bool, fail: bool) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(dir.path())?;
    let mut config =
        zen_agent_service::config::resolve_service_config(None, None, Some(layout.profile_dir))?;
    config.workspace_root = dir.path().into();
    config.database_url = format!("sqlite://{}", dir.path().join("runtime.sqlite3").display());
    config.sandbox = None;
    config.approval = None;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    config.bind_address = listener.local_addr()?;
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let service = product_server::OwnedProductService::start(
        &config,
        listener,
        None,
        Arc::new(GatedRecallModel {
            started: started.clone(),
            release: release.clone(),
            fail,
            recall_first: true,
        }),
    )
    .await?;
    let pending = zen_agent_client::submit_prompt(
        service.endpoint.clone(),
        service.session.clone(),
        "Find earlier briefings".into(),
    )
    .await?;
    assert_eq!(pending.task_lifecycle_state, "WAITING_APPROVAL");
    let timeout = if client_deadline {
        Duration::from_millis(150)
    } else {
        Duration::from_secs(5)
    };
    let channel = tonic::transport::Endpoint::from_shared(service.endpoint.clone())?
        .timeout(timeout)
        .connect()
        .await?;
    let request = RespondApprovalRequest {
        approval_request_id: pending.approval_request_id,
        decision: "APPROVE".into(),
        note: "deadline regression".into(),
        ..Default::default()
    };
    let response = tokio::spawn(async move {
        ApprovalControlClient::new(channel)
            .respond_approval(request)
            .await
    });
    tokio::time::timeout(Duration::from_secs(3), started.notified()).await?;
    if client_deadline {
        assert!(
            response.await?.is_err(),
            "short client deadline must expire"
        );
        // Give HTTP/2 cancellation time to reach the handler before releasing the model.
        tokio::time::sleep(Duration::from_millis(50)).await;
        release.notify_one();
    } else {
        release.notify_one();
        assert_eq!(
            response.await??.into_inner().task_lifecycle_state,
            "COMPLETED"
        );
    }
    let expected = if fail { "FAILED" } else { "COMPLETED" };
    let finished = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let task =
                zen_agent_client::get_task(service.endpoint.clone(), pending.task_id.clone())
                    .await?
                    .expect("accepted task persists");
            if task.lifecycle_state == expected {
                return Ok::<_, anyhow::Error>(());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await;
    assert!(
        finished.is_ok(),
        "approval continuation stranded instead of reaching {expected}"
    );
    finished??;
    let events = service
        .store
        .list_session_events(&zen_agent_domain::SessionId(uuid::Uuid::parse_str(
            &service.session,
        )?))
        .await?;
    assert!(
        events.iter().any(|e| {
            if fail {
                e.event_kind == zen_agent_domain::RuntimeEventKind::AssistantTurnFailed
            } else {
                e.payload_json
                    .contains("recall-completed-after-client-deadline")
            }
        }),
        "the user must receive terminal evidence"
    );
    service.stop().await
}
