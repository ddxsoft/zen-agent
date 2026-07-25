use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use zen_agent_tui::client::SessionListItemSnapshot;
use zen_agent_tui::dashboard::chat_tab::{ChatIntent, ChatTab};
use zen_agent_tui::dashboard::session_sidebar::{
    render_session_sidebar_lines, SessionSidebarState,
};
use zen_agent_tui::dashboard::DashboardTabPanel;
use zen_agent_tui::ui::InteractiveChatState;

#[test]
fn sidebar_renders_redacted_recent_sessions_and_selection() {
    const SENSITIVE_SUMMARY: &str = "ApprovalRequired api_key=sk-test-secret";

    let mut sidebar = SessionSidebarState::new();
    sidebar.apply_items(vec![
        item(
            "session-2",
            "IDLE",
            "2026-07-09T00:02:00Z",
            "AssistantTurnCompleted",
        ),
        item(
            "session-1",
            "INTERRUPTED",
            "2026-07-09T00:01:00Z",
            SENSITIVE_SUMMARY,
        ),
    ]);

    let rendered = render_session_sidebar_lines(&sidebar).join("\n");

    assert!(rendered.contains("Session Sidebar"));
    assert!(rendered.contains("> session-2"));
    assert!(rendered.contains("IDLE"));
    assert!(rendered.contains("AssistantTurnCompleted"));
    assert!(rendered.contains("n new"));
    assert!(!rendered.contains("api_key"));
    assert!(!rendered.contains("sk-test-secret"));
    assert!(rendered.contains("REDACTED"));
}

#[test]
fn sidebar_navigation_clamps_to_available_sessions() {
    let mut sidebar = SessionSidebarState::new();
    sidebar.apply_items(vec![
        item(
            "session-2",
            "IDLE",
            "2026-07-09T00:02:00Z",
            "AssistantTurnCompleted",
        ),
        item(
            "session-1",
            "IDLE",
            "2026-07-09T00:01:00Z",
            "SessionStarted",
        ),
    ]);

    sidebar.move_selection(1);
    assert_eq!(sidebar.selected_session_id(), Some("session-1"));
    sidebar.move_selection(1);
    assert_eq!(sidebar.selected_session_id(), Some("session-1"));
    sidebar.move_selection(-1);
    assert_eq!(sidebar.selected_session_id(), Some("session-2"));
}

#[test]
fn sidebar_records_pending_switch_confirmation() {
    let mut sidebar = SessionSidebarState::new();
    sidebar.request_confirm_switch("session-2".to_owned());

    assert_eq!(sidebar.confirming_switch_to(), Some("session-2"));
    assert!(render_session_sidebar_lines(&sidebar)
        .join("\n")
        .contains("confirm switch"));
}

#[test]
fn ctrl_e_toggles_session_sidebar_without_submitting_composer() {
    let mut panel = ChatTab::with_state(InteractiveChatState::for_session("session-1".to_owned()));

    let _ = panel.handle_key(key(KeyCode::Char('e'), KeyModifiers::CONTROL));

    assert!(panel.sidebar_visible_for_test());
    assert_eq!(panel.take_pending_intent(), None);
}

#[test]
fn sidebar_enter_requests_switch_for_selected_session() {
    let mut panel = ChatTab::with_state(InteractiveChatState::for_session("session-1".to_owned()));
    panel.apply_session_list(vec![
        item(
            "session-2",
            "IDLE",
            "2026-07-09T00:02:00Z",
            "AssistantTurnCompleted",
        ),
        item(
            "session-1",
            "IDLE",
            "2026-07-09T00:01:00Z",
            "SessionStarted",
        ),
    ]);
    let _ = panel.handle_key(key(KeyCode::Char('e'), KeyModifiers::CONTROL));

    let _ = panel.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));

    assert_eq!(
        panel.take_pending_intent(),
        Some(ChatIntent::SwitchSession {
            session_id: "session-2".to_owned()
        })
    );
}

#[test]
fn sidebar_new_session_requests_service_start() {
    let mut panel = ChatTab::with_state(InteractiveChatState::for_session("session-1".to_owned()));
    let _ = panel.handle_key(key(KeyCode::Char('e'), KeyModifiers::CONTROL));

    let _ = panel.handle_key(key(KeyCode::Char('n'), KeyModifiers::NONE));

    assert_eq!(panel.take_pending_intent(), Some(ChatIntent::NewSession));
}

#[test]
fn sidebar_switch_with_pending_approval_requires_second_enter() {
    let mut state = InteractiveChatState::for_session("session-1".to_owned());
    state.latest_approval_request_id = Some("approval-1".to_owned());
    state.latest_approval_state = Some("PENDING".to_owned());
    let mut panel = ChatTab::with_state(state);
    panel.apply_session_list(vec![item(
        "session-2",
        "IDLE",
        "2026-07-09T00:02:00Z",
        "AssistantTurnCompleted",
    )]);
    let _ = panel.handle_key(key(KeyCode::Char('e'), KeyModifiers::CONTROL));

    let first = panel.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(panel.take_pending_intent(), None);
    assert!(format!("{first:?}").contains("confirm"));

    let _ = panel.handle_key(key(KeyCode::Enter, KeyModifiers::NONE));
    assert_eq!(
        panel.take_pending_intent(),
        Some(ChatIntent::SwitchSession {
            session_id: "session-2".to_owned()
        })
    );
}

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent::new(code, modifiers)
}

fn item(id: &str, state: &str, last_activity_at: &str, summary: &str) -> SessionListItemSnapshot {
    SessionListItemSnapshot {
        session_id: id.to_owned(),
        lifecycle_state: state.to_owned(),
        workspace_id: "bootstrap".to_owned(),
        authorization_root: PathBuf::from("bootstrap"),
        working_directory: PathBuf::from("bootstrap"),
        runtime_event_count: 1,
        last_event_type: Some(summary.to_owned()),
        last_activity_at: last_activity_at.to_owned(),
        title_summary: summary.to_owned(),
    }
}

use std::path::PathBuf;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::time::{sleep, Duration};
use uuid::Uuid;
use zen_agent_tui::dashboard::{
    dispatch_pending_chat_intent_for_test, drain_dashboard_data_events,
    render_dashboard_with_panels_to_string, DashboardDataEvent, DashboardPanels,
    DashboardRefreshState, DashboardState, DashboardTab,
};

#[tokio::test]
async fn switch_session_reloads_transcript() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) =
        spawn_test_server_with_database(&temp_sqlite_database_url("tui-sidebar-switch")).await?;
    wait_for_serving(&endpoint).await?;
    let first = zen_agent_tui::client::start_session(endpoint.clone()).await?;
    let second = zen_agent_tui::client::start_session(endpoint.clone()).await?;
    zen_agent_tui::client::ChatSessionDriver::new(endpoint.clone(), first.session_id.clone())
        .submit_prompt("marker-from-first-session".to_owned())
        .await?;
    let mut state = DashboardState::new(
        endpoint.clone(),
        DashboardTab::Chat,
        Some(first.session_id.clone()),
    );
    let mut panels = DashboardPanels::operator_m5(Some(first.session_id.clone()), Vec::new());
    panels.set_chat_intent_for_test(ChatIntent::SwitchSession {
        session_id: second.session_id.clone(),
    })?;

    dispatch_pending_chat_intent_for_test(endpoint, &mut state, &mut panels).await?;

    assert_eq!(
        state.session_id.as_deref(),
        Some(second.session_id.as_str())
    );
    assert_eq!(
        panels.chat_session_id_for_test(),
        Some(second.session_id.clone())
    );
    assert_ne!(
        panels.chat_session_id_for_test(),
        Some(first.session_id.clone())
    );
    assert!(
        state.status_line.contains("Chat session active"),
        "status_line should reflect applied switch: {}",
        state.status_line
    );
    assert!(
        state.status_line.contains(&second.session_id),
        "status_line should name switched session: {}",
        state.status_line
    );
    assert!(
        panels.chat_latest_sequence_no().is_some(),
        "snapshot/transcript path should load chat state for switched session"
    );
    let rendered = render_dashboard_with_panels_to_string(&state, &panels, 120, 40);
    assert!(
        rendered.contains(&format!("session={}", second.session_id)),
        "chat header should reflect switched session transcript snapshot"
    );
    assert!(
        !rendered.contains(&format!("session={}", first.session_id)),
        "chat header should not keep first session after switch"
    );
    assert!(
        !rendered.contains("marker-from-first-session"),
        "switching sessions must not keep prior session transcript lines: {rendered}"
    );
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[test]
fn stale_watch_events_after_session_switch_are_dropped() {
    let mut state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Chat,
        Some("session-2".to_owned()),
    );
    let mut panels = DashboardPanels::operator_m5(Some("session-2".to_owned()), Vec::new());
    panels.set_chat_snapshot(minimal_chat_workflow_snapshot("session-2"));
    let mut refresh = DashboardRefreshState::default();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();

    tx.send(DashboardDataEvent::ChatRuntimeBatch {
        session_id: "session-1".to_owned(),
        result: Ok(zen_agent_tui::client::ChatEventLoopBatch {
            session_id: "session-1".to_owned(),
            events: vec![runtime_event("session-1", 7, "marker-from-old-session")],
            effective_event_mode: zen_agent_tui::client::ChatEventMode::Stream,
            notice: None,
        }),
    })
    .expect("send stale event batch");

    drain_dashboard_data_events(&mut state, &mut panels, &mut refresh, &mut rx);

    let rendered = render_dashboard_with_panels_to_string(&state, &panels, 120, 40);
    assert!(rendered.contains("session=session-2"));
    assert!(!rendered.contains("marker-from-old-session"));
    assert!(!state.status_line.contains("Chat events applied"));
}

#[tokio::test]
async fn new_session_starts_empty_chat() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) =
        spawn_test_server_with_database(&temp_sqlite_database_url("tui-sidebar-new")).await?;
    wait_for_serving(&endpoint).await?;
    let first = zen_agent_tui::client::start_session(endpoint.clone()).await?;
    let mut state =
        DashboardState::new(endpoint.clone(), DashboardTab::Chat, Some(first.session_id));
    let mut panels = DashboardPanels::operator_m5(state.session_id.clone(), Vec::new());
    panels.set_chat_intent_for_test(ChatIntent::NewSession)?;

    dispatch_pending_chat_intent_for_test(endpoint, &mut state, &mut panels).await?;

    let switched = state.session_id.clone().expect("new session selected");
    assert_ne!(switched, "");
    assert_eq!(panels.chat_session_id_for_test(), Some(switched.clone()));
    assert!(state.status_line.contains("Chat session active"));
    assert!(panels.chat_latest_sequence_no().is_some());
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn new_session_from_no_active_session_starts_empty_chat() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) =
        spawn_test_server_with_database(&temp_sqlite_database_url("tui-sidebar-new-none")).await?;
    wait_for_serving(&endpoint).await?;
    let mut state = DashboardState::new(endpoint.clone(), DashboardTab::Chat, None);
    let mut panels = DashboardPanels::operator_m5(None, Vec::new());
    panels.set_chat_intent_for_test(ChatIntent::NewSession)?;

    dispatch_pending_chat_intent_for_test(endpoint, &mut state, &mut panels).await?;

    let new_session_id = state.session_id.clone().expect("new session selected");
    assert_ne!(new_session_id, "");
    assert_eq!(
        panels.chat_session_id_for_test(),
        Some(new_session_id.clone())
    );
    assert!(state.status_line.contains("Chat session active"));
    assert!(state.status_line.contains(&new_session_id));
    assert!(panels.chat_latest_sequence_no().is_some());
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn tui_client_list_sessions_helper_reads_service_sessions() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) =
        spawn_test_server_with_database(&temp_sqlite_database_url("tui-client-list-sessions"))
            .await?;
    wait_for_serving(&endpoint).await?;
    let first = zen_agent_tui::client::start_session(endpoint.clone()).await?;
    let second = zen_agent_tui::client::start_session(endpoint.clone()).await?;

    let listed = zen_agent_tui::client::list_sessions(endpoint, 10, None).await?;

    assert!(listed.items.len() >= 2);
    assert_eq!(listed.items[0].session_id, second.session_id);
    assert_eq!(listed.items[1].session_id, first.session_id);
    assert_eq!(listed.items[0].title_summary, "SessionStarted");
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn list_sessions_orders_by_latest_runtime_activity() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) =
        spawn_test_server_with_database(&temp_sqlite_database_url("tui-list-session-activity"))
            .await?;
    wait_for_serving(&endpoint).await?;
    let first = zen_agent_tui::client::start_session(endpoint.clone()).await?;
    let second = zen_agent_tui::client::start_session(endpoint.clone()).await?;

    zen_agent_tui::client::ChatSessionDriver::new(endpoint.clone(), first.session_id.clone())
        .submit_prompt("make-first-session-most-recent".to_owned())
        .await?;
    let listed = zen_agent_tui::client::list_sessions(endpoint, 10, None).await?;

    assert!(listed.items.len() >= 2);
    assert_eq!(listed.items[0].session_id, first.session_id);
    assert_eq!(listed.items[1].session_id, second.session_id);
    assert_ne!(
        listed.items[0].last_event_type.as_deref(),
        Some("SessionStarted")
    );
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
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
    let workspace_root = temp_workspace_root("session-sidebar-smoke-workspace")?;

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
        sleep(Duration::from_millis(50)).await;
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
