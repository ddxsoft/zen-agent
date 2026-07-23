use std::path::PathBuf;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::time::{timeout, Duration};
use uuid::Uuid;
use zen_agent_tui::dashboard::{
    drain_dashboard_data_events, DashboardDataEvent, DashboardPanels, DashboardRefreshState,
    DashboardState, DashboardTab,
};
use zen_agent_tui::ui;

#[test]
fn dashboard_stream_batch_updates_current_chat_session() {
    let mut state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Chat,
        Some("session-1".to_owned()),
    );
    let mut panels = DashboardPanels::operator_m5(Some("session-1".to_owned()), Vec::new());
    panels.set_chat_snapshot(minimal_chat_workflow_snapshot("session-1"));
    let mut refresh = DashboardRefreshState::default();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();

    tx.send(DashboardDataEvent::ChatRuntimeBatch {
        session_id: "session-1".to_owned(),
        result: Ok(stream_batch(
            "session-1",
            vec![runtime_event("session-1", 2, "hello stream")],
            None,
        )),
    })
    .expect("send stream batch");

    drain_dashboard_data_events(&mut state, &mut panels, &mut refresh, &mut rx);

    let rendered =
        zen_agent_tui::dashboard::render_dashboard_with_panels_to_string(&state, &panels, 120, 40);
    assert!(rendered.contains("hello stream"));
    assert!(!rendered.contains("Chat events applied:"));
}

#[test]
fn reliability_status_prioritizes_retry_and_keeps_terminal_over_unrelated_events() {
    let mut chat = ui::InteractiveChatState::for_session("session-1".to_owned());
    chat.apply_runtime_event(&typed_runtime_event(
        "session-1",
        1,
        "ModelRetryScheduled",
        serde_json::json!({
            "task_id": "task-1",
            "turn_id": "turn-1",
            "model_call_id": "call-1",
            "next_attempt_no": 2,
            "delay_ms": 1_000,
            "category": "timeout",
            "remaining_total_attempts": 2
        }),
    ));
    assert_eq!(chat.status_line, "模型暂时不可用，1.0 秒后重试（2/3）");

    chat.apply_runtime_event(&typed_runtime_event(
        "session-1",
        2,
        "ToolCallStarted",
        serde_json::json!({ "tool_name": "native.fs.list" }),
    ));
    assert_eq!(chat.status_line, "模型暂时不可用，1.0 秒后重试（2/3）");

    chat.apply_runtime_event(&typed_runtime_event(
        "session-1",
        3,
        "ProviderClientRebuilt",
        serde_json::json!({
            "task_id": "task-1",
            "model_call_id": "call-1",
            "old_generation": 0,
            "new_generation": 1,
            "reason": "timeout"
        }),
    ));
    assert_eq!(chat.status_line, "模型连接已重建，正在重试");

    chat.apply_runtime_event(&typed_runtime_event(
        "session-1",
        4,
        "ApprovalRequired",
        serde_json::json!({
            "task_id": "task-1",
            "approval_request_id": "approval-1",
            "requested_action": "continue"
        }),
    ));
    assert_eq!(chat.status_line, "等待操作批准");

    chat.apply_runtime_event(&typed_runtime_event(
        "session-1",
        5,
        "ApprovalResolved",
        serde_json::json!({
            "approval_request_id": "approval-1",
            "decision": "approve"
        }),
    ));
    chat.apply_runtime_event(&typed_runtime_event(
        "session-1",
        6,
        "ModelFallbackSelected",
        serde_json::json!({
            "task_id": "task-1",
            "model_call_id": "call-1",
            "source_route": "provider-a/model-a",
            "destination_route": "provider-b/model-b",
            "reason": "unavailable"
        }),
    ));
    assert_eq!(chat.status_line, "已切换备用模型，正在重试");

    chat.apply_runtime_event(&typed_runtime_event(
        "session-1",
        7,
        "AssistantTurnFailed",
        serde_json::json!({
            "task_id": "task-1",
            "turn_id": "turn-1",
            "category": "timeout",
            "exhausted": true,
            "recovery_path": "retry_exhausted",
            "provider": "provider-a",
            "model": "model-a",
            "display_message": "请求超时"
        }),
    ));
    assert_eq!(chat.status_line, "模型调用失败：请求超时");

    chat.apply_runtime_event(&typed_runtime_event(
        "session-1",
        8,
        "ProviderUsageRecorded",
        serde_json::json!({}),
    ));
    assert_eq!(chat.status_line, "模型调用失败：请求超时");
    assert!(chat
        .latest_tool_activity
        .iter()
        .any(|line| line.contains("第 2/3 次尝试")));
}

#[test]
fn reliability_status_preserves_partial_output_on_interruption() {
    let mut chat = ui::InteractiveChatState::for_session("session-1".to_owned());
    chat.apply_runtime_event(&typed_runtime_event(
        "session-1",
        1,
        "AssistantTurnInterrupted",
        serde_json::json!({
            "task_id": "task-1",
            "turn_id": "turn-1",
            "category": "stream_interrupted",
            "display_message": "raw provider https://provider.internal",
            "partial_text": "已经生成的安全内容",
            "partial_output_preserved": true,
            "recovery_path": "partial_output_preserved"
        }),
    ));

    assert_eq!(chat.status_line, "模型调用已中断（已保留部分输出）");
    assert!(chat
        .transcript_lines
        .contains(&"assistant(partial): 已经生成的安全内容".to_owned()));
    assert!(!chat.status_line.contains("provider.internal"));
}

#[test]
fn dashboard_stream_fallback_notice_is_reported_once_per_session() {
    let mut state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Chat,
        Some("session-1".to_owned()),
    );
    let mut panels = DashboardPanels::operator_m5(Some("session-1".to_owned()), Vec::new());
    panels.set_chat_snapshot(minimal_chat_workflow_snapshot("session-1"));
    let mut refresh = DashboardRefreshState::default();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();

    tx.send(DashboardDataEvent::ChatRuntimeBatch {
        session_id: "session-1".to_owned(),
        result: Ok(stream_batch(
            "session-1",
            Vec::new(),
            Some("stream unavailable; falling back to poll".to_owned()),
        )),
    })
    .expect("send first fallback notice");

    drain_dashboard_data_events(&mut state, &mut panels, &mut refresh, &mut rx);
    assert_eq!(
        state.status_line,
        "Chat stream fallback: stream unavailable; falling back to poll"
    );

    state.status_line = "operator status".to_owned();
    tx.send(DashboardDataEvent::ChatRuntimeBatch {
        session_id: "session-1".to_owned(),
        result: Ok(stream_batch(
            "session-1",
            Vec::new(),
            Some("stream unavailable; falling back to poll".to_owned()),
        )),
    })
    .expect("send duplicate fallback notice");

    drain_dashboard_data_events(&mut state, &mut panels, &mut refresh, &mut rx);
    assert_eq!(state.status_line, "operator status");
}

#[tokio::test]
async fn service_stream_watcher_recovers_cursor_out_of_range() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) =
        spawn_test_server_with_database(&temp_sqlite_database_url("tui-stream-cursor")).await?;
    wait_for_serving(&endpoint).await?;
    let session = zen_agent_tui::client::start_session(endpoint.clone()).await?;
    let mut watcher = zen_agent_tui::client::chat_event_watcher(
        endpoint.clone(),
        session.session_id.clone(),
        session.runtime_event_count + 99,
        zen_agent_tui::client::ChatEventLoopConfig {
            event_mode: zen_agent_tui::client::ChatEventMode::Stream,
            replay_limit: 8,
            batch_limit: 8,
            stream_idle_timeout: Duration::from_millis(100),
            ..Default::default()
        },
    )
    .await?;

    let first = timeout(Duration::from_secs(2), watcher.next_batch()).await??;
    assert_eq!(first.events.len(), 1);
    assert_eq!(first.events[0].event_type, "WatchCursorOutOfRange");
    assert!(first.events[0].stream_terminal);

    let second = timeout(Duration::from_secs(2), watcher.next_batch()).await??;
    assert!(
        second
            .events
            .iter()
            .all(|event| event.event_type != "WatchCursorOutOfRange"),
        "cursor should recover to latest after terminal out-of-range marker: {:?}",
        second.events
    );

    drop(watcher);
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn legacy_chat_watch_loop_keeps_retrying_after_initial_connect_failure() {
    let endpoint = "http://127.0.0.1:9".to_owned();
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);

    let task = zen_agent_tui::spawn_interactive_chat_event_watcher_for_test(
        endpoint,
        "session-1".to_owned(),
        0,
        zen_agent_tui::client::ChatEventMode::Stream,
        tx,
        Duration::from_millis(20),
    );

    tokio::time::sleep(Duration::from_millis(75)).await;
    assert!(
        matches!(
            rx.try_recv(),
            Err(tokio::sync::mpsc::error::TryRecvError::Empty)
        ),
        "watch loop should keep sender alive and retry instead of exiting after connect failure"
    );
    task.abort();
}

fn stream_batch(
    session_id: &str,
    events: Vec<zen_agent_tui::client::RuntimeEventSnapshot>,
    notice: Option<String>,
) -> zen_agent_tui::client::ChatEventLoopBatch {
    zen_agent_tui::client::ChatEventLoopBatch {
        session_id: session_id.to_owned(),
        events,
        effective_event_mode: zen_agent_tui::client::ChatEventMode::Stream,
        notice: notice.map(|message| zen_agent_tui::client::ChatEventLoopNotice {
            code: "stream_fallback_to_poll".to_owned(),
            message,
        }),
    }
}

fn minimal_chat_workflow_snapshot(session_id: &str) -> zen_agent_tui::client::ChatWorkflowSnapshot {
    zen_agent_tui::client::ChatWorkflowSnapshot {
        session: zen_agent_tui::client::SessionSnapshot {
            session_id: session_id.to_owned(),
            lifecycle_state: "IDLE".to_owned(),
            workspace_id: "bootstrap".to_owned(),
            runtime_event_count: 1,
            last_event_type: "SessionStarted".to_owned(),
            authorization_root: "E:/workspace".into(),
            working_directory: "E:/workspace".into(),
        },
        transcript: zen_agent_tui::client::SessionTranscriptSnapshot {
            session_id: session_id.to_owned(),
            items: Vec::new(),
            runtime_event_count: 1,
            last_event_type: "SessionStarted".to_owned(),
        },
        latest_task: None,
        latest_approval: None,
        budget_usage: zen_agent_tui::client::BudgetUsageSnapshot {
            session_id: session_id.to_owned(),
            consumed_tool_units: 0,
            max_tool_units: 100,
        },
        runtime_events: Vec::new(),
        latest_context_pressure_state: None,
        latest_context_used_units: None,
        latest_context_max_units: None,
        memory_recall_state: None,
        memory_recall_count: None,
        latest_memory_recall_summary: None,
        memory_recall_citations: Vec::new(),
        memory_write_state: None,
        recovery_projection_state: None,
        latest_compression_summary: None,
        latest_provider_error_category: None,
        latest_provider_error_message: None,
        latest_provider_error_provider: None,
        latest_provider_error_model: None,
        latest_provider_error_note: None,
        active_provider: None,
        active_model: None,
        active_streaming_state: None,
        active_streaming_unsupported_reason: None,
        active_tool_calls_state: None,
        active_tool_calls_unsupported_reason: None,
        active_max_context_units: None,
        latest_tool_name: String::new(),
        latest_tool_outcome: String::new(),
        latest_tool_contract_kind: String::new(),
        latest_tool_not_executed: false,
        latest_tool_message: String::new(),
        latest_failure_chain: None,
        latest_stuck_reason: None,
        latest_recovery_path: None,
        latest_replay_rebuild_source: None,
        profile_context_state: None,
        profile_context_count: None,
    }
}

fn runtime_event(
    session_id: &str,
    sequence_no: u64,
    prompt_text: &str,
) -> zen_agent_tui::client::RuntimeEventSnapshot {
    zen_agent_tui::client::RuntimeEventSnapshot {
        session_id: session_id.to_owned(),
        sequence_no,
        event_type: "UserPromptSubmitted".to_owned(),
        payload_json: serde_json::json!({ "prompt_text": prompt_text }).to_string(),
        recorded_at: "2026-07-09T00:00:00Z".to_owned(),
        requested_after_sequence_no: sequence_no.saturating_sub(1),
        latest_sequence_no: sequence_no,
        replay_kind: "watch".to_owned(),
        stream_terminal: false,
    }
}

fn typed_runtime_event(
    session_id: &str,
    sequence_no: u64,
    event_type: &str,
    payload: serde_json::Value,
) -> zen_agent_tui::client::RuntimeEventSnapshot {
    zen_agent_tui::client::RuntimeEventSnapshot {
        session_id: session_id.to_owned(),
        sequence_no,
        event_type: event_type.to_owned(),
        payload_json: payload.to_string(),
        recorded_at: "2026-07-22T00:00:00Z".to_owned(),
        requested_after_sequence_no: sequence_no.saturating_sub(1),
        latest_sequence_no: sequence_no,
        replay_kind: "watch".to_owned(),
        stream_terminal: false,
    }
}

async fn spawn_test_server_with_database(
    database_url: &str,
) -> anyhow::Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<anyhow::Result<()>>,
)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let endpoint = format!("http://{}", addr);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let database_url = database_url.to_owned();
    let workspace_root = temp_workspace_root("chat-streaming-smoke-workspace")?;

    let server_task = tokio::spawn(async move {
        zen_agent_service::run_with_listener_shutdown_database_url_workspace_root(
            listener,
            database_url,
            workspace_root,
            async move {
                let _ = shutdown_rx.await;
            },
        )
        .await
    });

    Ok((endpoint, shutdown_tx, server_task))
}

async fn wait_for_serving(endpoint: &str) -> anyhow::Result<()> {
    use zen_agent_proto::control::{
        health_control_client::HealthControlClient, HealthCheckRequest,
    };

    for _ in 0..40 {
        if let Ok(mut client) = HealthControlClient::connect(endpoint.to_owned()).await {
            if let Ok(reply) = client.check(HealthCheckRequest {}).await {
                if reply.into_inner().status == "SERVING" {
                    return Ok(());
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    anyhow::bail!("service never reached SERVING")
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    sqlite_url_from_path(path)
}

fn temp_workspace_root(name: &str) -> anyhow::Result<PathBuf> {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&path)?;
    Ok(path)
}

fn sqlite_url_from_path(path: PathBuf) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}
