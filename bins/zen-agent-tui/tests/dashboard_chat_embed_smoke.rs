use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
use std::fs;
use std::path::{Path, PathBuf};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::time::{sleep, Duration};
use uuid::Uuid;
use zen_agent_tui::dashboard::chat_tab::{
    render_chat_tab_lines, render_chat_tab_lines_with_context, ChatIntent, ChatTab,
};
use zen_agent_tui::dashboard::{
    DashboardAction, DashboardPanels, DashboardRenderContext, DashboardState, DashboardTab,
    DashboardTabPanel,
};
use zen_agent_tui::{ui, InteractiveKeyAction};

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent {
        code,
        modifiers,
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    }
}

fn viewport(width: u16, height: u16) -> DashboardRenderContext {
    DashboardRenderContext::new(width, height)
}

fn read(path: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path))
        .unwrap_or_else(|err| panic!("failed to read {path}: {err}"))
}

#[test]
fn shared_interactive_key_contract_exposes_chat_actions() {
    let mut state = ui::InteractiveChatState::for_session("session-1".to_owned());

    assert_eq!(
        zen_agent_tui::handle_interactive_key_event(
            &mut state,
            key(KeyCode::Char('a'), KeyModifiers::CONTROL),
            0,
        ),
        InteractiveKeyAction::Approve
    );
    assert_eq!(
        zen_agent_tui::handle_interactive_key_event(
            &mut state,
            key(KeyCode::Char('d'), KeyModifiers::CONTROL),
            0,
        ),
        InteractiveKeyAction::Deny
    );
    assert_eq!(
        zen_agent_tui::handle_interactive_key_event(
            &mut state,
            key(KeyCode::Char('i'), KeyModifiers::CONTROL),
            0,
        ),
        InteractiveKeyAction::Interrupt
    );
    assert_eq!(
        zen_agent_tui::handle_interactive_key_event(
            &mut state,
            key(KeyCode::Char('r'), KeyModifiers::CONTROL),
            0,
        ),
        InteractiveKeyAction::Resume
    );
    assert_eq!(
        zen_agent_tui::handle_interactive_key_event(
            &mut state,
            key(KeyCode::Char('x'), KeyModifiers::CONTROL),
            0,
        ),
        InteractiveKeyAction::CancelLatestTask
    );
}

#[test]
fn shared_interactive_key_contract_keeps_composer_characters_local() {
    let mut state = ui::InteractiveChatState::for_session("session-1".to_owned());

    assert_eq!(
        zen_agent_tui::handle_interactive_key_event(
            &mut state,
            key(KeyCode::Char('/'), KeyModifiers::NONE),
            0,
        ),
        InteractiveKeyAction::Noop
    );
    assert_eq!(state.composer.display_text(), "/");
}

#[test]
fn chat_tab_without_session_renders_non_blocking_placeholder() {
    let rendered = render_chat_tab_lines(None, None, true, None).join("\n");

    assert!(rendered.contains("Active: Chat"));
    assert!(rendered.contains("no session selected"));
    assert!(rendered.contains("launch with --session-id"));
    assert!(rendered.contains("F1-F7 remain available"));
    assert!(!rendered.contains("Chat panel will be implemented in V0.12.1-M3"));
}

#[test]
fn chat_tab_render_preserves_trailing_blank_composer_line_after_alt_enter() {
    let mut chat = ui::InteractiveChatState::for_session("session-1".to_owned());
    chat.composer.insert_str("line1");
    assert_eq!(
        zen_agent_tui::handle_interactive_key_event(
            &mut chat,
            key(KeyCode::Enter, KeyModifiers::ALT),
            0,
        ),
        InteractiveKeyAction::Noop
    );
    assert_eq!(chat.composer.lines.len(), 2);
    assert_eq!(chat.composer.display_text(), "line1\n");

    let rendered = render_chat_tab_lines(Some(&chat), Some("session-1"), true, None);
    let composer_lines: Vec<_> = rendered
        .iter()
        .skip_while(|line| line.as_str() != "Composer")
        .skip(1)
        .take_while(|line| !line.starts_with("keys:"))
        .collect();

    assert_eq!(composer_lines.len(), 2);
    assert_eq!(composer_lines[0], "composer: line1");
    assert_eq!(composer_lines[1], "          ");
}

#[test]
fn chat_tab_with_state_renders_transcript_activity_and_composer() {
    let mut chat = ui::InteractiveChatState::for_session("session-1".to_owned());
    chat.transcript_lines = vec!["user: hello".to_owned(), "assistant: hi".to_owned()];
    chat.latest_tool_activity = vec!["ToolCallCompleted native.fs.read ok".to_owned()];
    chat.composer.clear();
    chat.composer.insert_str("next");
    chat.status_line = "ready".to_owned();

    let rendered = render_chat_tab_lines(Some(&chat), Some("session-1"), true, None).join("\n");

    assert!(rendered.contains("Active: Chat"));
    assert!(rendered.contains("Header"));
    assert!(rendered.contains("Transcript"));
    assert!(rendered.contains("Activity"));
    assert!(rendered.contains("Composer"));
    assert!(rendered.contains("user: hello"));
    assert!(rendered.contains("assistant: hi"));
    assert!(rendered.contains("ToolCallCompleted native.fs.read ok"));
    assert!(rendered.contains("composer: next"));
}

#[test]
fn sticky_terminal_status_resets_only_when_user_submits_again() {
    let mut chat = ui::InteractiveChatState::for_session("session-1".to_owned());
    chat.apply_runtime_event(&reliability_event(
        1,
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
    chat.apply_runtime_event(&reliability_event(
        2,
        "TaskStateChanged",
        serde_json::json!({
            "task_id": "task-1",
            "from_state": "EXECUTING",
            "to_state": "FAILED"
        }),
    ));
    assert_eq!(chat.status_line, "模型调用失败：请求超时");

    chat.begin_user_submit();
    assert_ne!(chat.status_line, "模型调用失败：请求超时");
}

fn reliability_event(
    sequence_no: u64,
    event_type: &str,
    payload: serde_json::Value,
) -> zen_agent_tui::client::RuntimeEventSnapshot {
    zen_agent_tui::client::RuntimeEventSnapshot {
        session_id: "session-1".to_owned(),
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

#[test]
fn chat_snapshot_refresh_preserves_local_composer_text() {
    let mut panels = DashboardPanels::operator_m3(Some("session-1".to_owned()));
    panels.set_chat_snapshot(chat_workflow_snapshot(
        "session-1",
        vec![("user", "before")],
        1,
    ));
    panels.append_chat_composer_for_test("draft message");

    panels.set_chat_snapshot(chat_workflow_snapshot(
        "session-1",
        vec![("user", "before"), ("assistant", "after")],
        2,
    ));

    let state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Chat,
        Some("session-1".to_owned()),
    );
    let rendered =
        zen_agent_tui::dashboard::render_dashboard_with_panels_to_string(&state, &panels, 140, 30);

    assert!(rendered.contains("assistant: after"));
    assert!(rendered.contains("composer: draft message"));
}

#[test]
fn chat_tab_transcript_scroll_changes_rendered_window() {
    let mut chat = ui::InteractiveChatState::for_session("session-1".to_owned());
    chat.transcript_lines = (1..=20).map(|index| format!("line {index:02}")).collect();
    let mut panel = ChatTab::with_state(chat);

    assert_eq!(
        panel.handle_key(key(KeyCode::Home, KeyModifiers::NONE)),
        zen_agent_tui::dashboard::TabAction::Status("Chat transcript top".to_owned())
    );
    let rendered = render_chat_tab_lines(panel.state(), Some("session-1"), true, None).join("\n");

    assert!(rendered.contains("line 01"));
    assert!(rendered.contains("line 12"));
    assert!(!rendered.contains("line 20"));
}

#[test]
fn chat_tab_page_up_from_follow_bottom_moves_rendered_window() {
    let mut chat = ui::InteractiveChatState::for_session("session-1".to_owned());
    chat.transcript_lines = (1..=30).map(|index| format!("line {index:02}")).collect();
    let mut panel = ChatTab::with_state(chat);

    // Default follow-bottom shows the last 12 lines.
    let bottom = render_chat_tab_lines(panel.state(), Some("session-1"), true, None).join("\n");
    assert!(bottom.contains("line 19"));
    assert!(bottom.contains("line 30"));
    assert!(!bottom.contains("line 01"));

    assert_eq!(
        panel.handle_key(key(KeyCode::PageUp, KeyModifiers::NONE)),
        zen_agent_tui::dashboard::TabAction::None
    );
    let scrolled = render_chat_tab_lines(panel.state(), Some("session-1"), true, None).join("\n");
    // max_scroll=18, PageUp step=10 → start at 8 → lines 09..=20
    assert!(scrolled.contains("line 09"));
    assert!(scrolled.contains("line 20"));
    assert!(!scrolled.contains("line 30"));
    assert!(!scrolled.contains("line 01"));
}

#[test]
fn dashboard_chat_scrolls_one_long_wrapped_message_by_visual_rows() {
    let long = (1..=30)
        .map(|index| format!("visual row {index:02}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut chat = ui::InteractiveChatState::for_session("session-1".to_owned());
    chat.transcript_lines = vec![format!("assistant: {long}")];
    let mut panel = ChatTab::with_state(chat);
    let context = viewport(80, 30);

    let bottom =
        render_chat_tab_lines_with_context(panel.state(), Some("session-1"), true, None, context)
            .join("\n");
    assert!(bottom.contains("visual row 30"));
    assert!(!bottom.contains("visual row 01"));

    panel.handle_key_with_context(key(KeyCode::PageUp, KeyModifiers::NONE), context);
    let previous =
        render_chat_tab_lines_with_context(panel.state(), Some("session-1"), true, None, context)
            .join("\n");
    assert!(previous.contains("visual row 09"));
    assert!(!previous.contains("visual row 30"));

    panel.handle_key_with_context(key(KeyCode::Home, KeyModifiers::NONE), context);
    let top =
        render_chat_tab_lines_with_context(panel.state(), Some("session-1"), true, None, context)
            .join("\n");
    assert!(top.contains("visual row 01"));

    panel.handle_key_with_context(key(KeyCode::End, KeyModifiers::NONE), context);
    let bottom =
        render_chat_tab_lines_with_context(panel.state(), Some("session-1"), true, None, context)
            .join("\n");
    assert!(bottom.contains("visual row 30"));
}

#[test]
fn dashboard_chat_resize_clamps_explicit_offset_to_live_visual_maximum() {
    let mut chat = ui::InteractiveChatState::for_session("session-1".to_owned());
    chat.transcript_lines = vec!["x".repeat(300)];
    chat.transcript_scroll_position = ui::TranscriptScrollPosition::Offset(5);

    let wide_context = viewport(80, 30);
    let narrow_context = viewport(20, 30);
    assert!(!render_chat_tab_lines_with_context(
        Some(&chat),
        Some("session-1"),
        true,
        None,
        wide_context,
    )
    .is_empty());
    assert!(!render_chat_tab_lines_with_context(
        Some(&chat),
        Some("session-1"),
        true,
        None,
        narrow_context,
    )
    .is_empty());

    let wide_max = zen_agent_tui::dashboard::chat_tab::dashboard_chat_transcript_max_scroll(
        &chat,
        wide_context.width,
    );
    let narrow_max = zen_agent_tui::dashboard::chat_tab::dashboard_chat_transcript_max_scroll(
        &chat,
        narrow_context.width,
    );
    assert_eq!(chat.current_transcript_scroll(wide_max), wide_max.min(5));
    assert_eq!(
        chat.current_transcript_scroll(narrow_max),
        narrow_max.min(5)
    );
    assert!(narrow_max > wide_max);
}

#[test]
fn dashboard_chat_append_preserves_explicit_offset_and_follow_bottom() {
    let context = viewport(80, 30);
    let mut chat = ui::InteractiveChatState::for_session("session-1".to_owned());
    chat.transcript_lines = (1..=20).map(|index| format!("row {index:02}")).collect();
    chat.scroll_transcript_top();

    let before =
        render_chat_tab_lines_with_context(Some(&chat), Some("session-1"), true, None, context);
    chat.transcript_lines.push("row 21".to_owned());
    let after =
        render_chat_tab_lines_with_context(Some(&chat), Some("session-1"), true, None, context);
    assert_eq!(
        before.iter().position(|line| line == "row 01"),
        after.iter().position(|line| line == "row 01")
    );
    assert!(!after.iter().any(|line| line == "row 21"));

    chat.scroll_transcript_bottom();
    chat.transcript_lines.push("row 22".to_owned());
    let followed =
        render_chat_tab_lines_with_context(Some(&chat), Some("session-1"), true, None, context);
    assert!(followed.iter().any(|line| line == "row 22"));
}

#[test]
fn chat_snapshot_and_watch_attempts_throttle_immediate_retry() {
    let mut panel = ChatTab::with_state(ui::InteractiveChatState::for_session(
        "session-1".to_owned(),
    ));
    panel.on_focus();

    assert!(panel.watch_requested());
    panel.mark_watch_attempted();
    panel.mark_watch_in_flight(false);
    assert!(!panel.watch_requested());

    let mut unloaded = ChatTab::new(Some("session-1".to_owned()));
    unloaded.on_focus();
    assert!(unloaded.snapshot_requested());
    unloaded.mark_snapshot_attempted();
    assert!(!unloaded.snapshot_requested());
}

#[test]
fn dashboard_chat_treats_already_resolved_approval_as_non_fatal() {
    assert!(
        zen_agent_tui::dashboard::is_already_resolved_approval_error(
            "RPC failed: approval request already resolved"
        )
    );
}

#[test]
fn dashboard_chat_frame_does_not_render_secret_markers() {
    let mut chat = ui::InteractiveChatState::for_session("session-1".to_owned());
    chat.transcript_lines = vec![
        "user: Bearer live-token".to_owned(),
        "assistant: tenant_access_token=hidden".to_owned(),
    ];
    chat.latest_tool_activity = vec!["ToolCallCompleted app_secret=hidden".to_owned()];
    chat.composer.clear();
    chat.composer.insert_str("password=hidden");
    chat.status_line = "api_key=hidden".to_owned();

    let rendered = render_chat_tab_lines(Some(&chat), Some("session-1"), true, None).join("\n");

    assert!(rendered.contains("REDACTED"));
    assert!(!rendered.contains("Bearer "));
    assert!(!rendered.contains("live-token"));
    assert!(!rendered.contains("tenant_access_token"));
    assert!(!rendered.contains("app_secret"));
    assert!(!rendered.contains("password=hidden"));
    assert!(!rendered.contains("api_key=hidden"));
}

#[test]
fn chat_tab_ctrl_actions_queue_intents_without_async_work() {
    let mut panel = ChatTab::with_state(ui::InteractiveChatState::for_session(
        "session-1".to_owned(),
    ));
    panel.state_mut_for_test().latest_approval_request_id = Some("approval-1".to_owned());
    panel.state_mut_for_test().latest_task_id = Some("task-1".to_owned());
    panel.state_mut_for_test().latest_task_state = Some("RUNNING".to_owned());

    assert_eq!(
        panel.handle_key(key(KeyCode::Char('a'), KeyModifiers::CONTROL)),
        zen_agent_tui::dashboard::TabAction::Status("Chat approve requested".to_owned())
    );
    assert_eq!(
        panel.take_pending_intent(),
        Some(ChatIntent::Approve {
            approval_request_id: "approval-1".to_owned(),
            note: "approved from tui dashboard".to_owned(),
        })
    );

    assert_eq!(
        panel.handle_key(key(KeyCode::Char('x'), KeyModifiers::CONTROL)),
        zen_agent_tui::dashboard::TabAction::Status("Chat cancel requested".to_owned())
    );
    assert_eq!(
        panel.take_pending_intent(),
        Some(ChatIntent::CancelLatestTask {
            task_id: "task-1".to_owned(),
            note: "canceled from tui dashboard".to_owned(),
        })
    );
}

#[test]
fn chat_tab_cancel_does_not_queue_terminal_task_intent() {
    let mut panel = ChatTab::with_state(ui::InteractiveChatState::for_session(
        "session-1".to_owned(),
    ));
    panel.state_mut_for_test().latest_task_id = Some("task-1".to_owned());
    panel.state_mut_for_test().latest_task_state = Some("COMPLETED".to_owned());

    assert_eq!(
        panel.handle_key(key(KeyCode::Char('x'), KeyModifiers::CONTROL)),
        zen_agent_tui::dashboard::TabAction::Status("latest task already terminal".to_owned())
    );
    assert_eq!(panel.take_pending_intent(), None);
}

#[test]
fn chat_tab_esc_does_not_queue_exit_intent() {
    let mut panel = ChatTab::with_state(ui::InteractiveChatState::for_session(
        "session-1".to_owned(),
    ));

    assert_eq!(
        panel.handle_key(key(KeyCode::Esc, KeyModifiers::NONE)),
        zen_agent_tui::dashboard::TabAction::Status(
            "Dashboard Chat ignores Esc; use Ctrl+Q to quit".to_owned()
        )
    );
    assert_eq!(panel.take_pending_intent(), None);
}

#[test]
fn operator_m3_mounts_real_chat_tab_and_keeps_status_tasks_real() {
    let state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Chat,
        Some("session-1".to_owned()),
    );
    let panels = DashboardPanels::operator_m3(Some("session-1".to_owned()));
    let rendered =
        zen_agent_tui::dashboard::render_dashboard_with_panels_to_string(&state, &panels, 140, 30);

    assert!(rendered.contains("Active: Chat"));
    assert!(rendered.contains("session-1"));
    assert!(!rendered.contains("Chat panel will be implemented in V0.12.1-M3"));

    let status = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Status,
        None,
    );
    let status_rendered =
        zen_agent_tui::dashboard::render_dashboard_with_panels_to_string(&status, &panels, 140, 30);
    assert!(!status_rendered.contains("Status panel will be implemented in V0.12.1-M2"));
}

#[test]
fn global_f_keys_and_ctrl_q_still_win_over_chat_composer() {
    let mut state = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Chat,
        Some("session-1".to_owned()),
    );
    let mut panels = DashboardPanels::operator_m3(Some("session-1".to_owned()));

    assert_eq!(
        zen_agent_tui::dashboard::handle_dashboard_key(
            &mut state,
            &mut panels,
            key(KeyCode::F(1), KeyModifiers::NONE),
        ),
        DashboardAction::SwitchTab(DashboardTab::Status)
    );
    assert_eq!(state.active_tab, DashboardTab::Status);

    state.active_tab = DashboardTab::Chat;
    assert_eq!(
        zen_agent_tui::dashboard::handle_dashboard_key(
            &mut state,
            &mut panels,
            key(KeyCode::Char('q'), KeyModifiers::CONTROL),
        ),
        DashboardAction::Quit
    );
}

#[test]
fn run_dashboard_mounts_operator_m5_panels() {
    let source = read("src/dashboard/mod.rs");
    assert!(source.contains("DashboardPanels::operator_m5(session_id.clone(), skill_names)"));
    assert!(!source.contains("let mut panels = DashboardPanels::operator_m4(session_id.clone())"));
    assert!(!source.contains("let mut panels = DashboardPanels::operator_m3(session_id.clone())"));
    assert!(!source.contains("let mut panels = DashboardPanels::operator_m2();"));
}

#[tokio::test]
async fn dashboard_chat_script_submits_prompt_and_streams_reply() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    wait_for_serving(&endpoint).await?;
    let session_id = start_session(endpoint.clone()).await?;

    let rendered = zen_agent_tui::run_dashboard_chat_script_for_test(
        endpoint.clone(),
        session_id,
        vec![
            zen_agent_tui::InteractiveChatTestAction::Type("hello dashboard chat".to_owned()),
            zen_agent_tui::InteractiveChatTestAction::Submit,
            zen_agent_tui::InteractiveChatTestAction::WaitForEvent(
                "AssistantTurnCompleted".to_owned(),
            ),
        ],
        180,
        40,
    )
    .await?;

    assert!(rendered.contains("Zen Agent Dashboard"));
    assert!(rendered.contains("Active: Chat"));
    assert!(rendered.contains("hello dashboard chat"));
    assert!(rendered.contains("assistant"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn dashboard_chat_script_handles_approval_interrupt_resume_and_cancel() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    wait_for_serving(&endpoint).await?;
    let session_id = start_session(endpoint.clone()).await?;

    let rendered = zen_agent_tui::run_dashboard_chat_script_for_test(
        endpoint.clone(),
        session_id,
        vec![
            zen_agent_tui::InteractiveChatTestAction::Type(
                "tool:native.fs.write {\"path\":\"m3.txt\",\"content\":\"ok\"}".to_owned(),
            ),
            zen_agent_tui::InteractiveChatTestAction::Submit,
            zen_agent_tui::InteractiveChatTestAction::WaitForEvent("ApprovalRequired".to_owned()),
            zen_agent_tui::InteractiveChatTestAction::Approve(
                "approved from dashboard chat smoke".to_owned(),
            ),
            zen_agent_tui::InteractiveChatTestAction::Interrupt,
            zen_agent_tui::InteractiveChatTestAction::Resume,
            zen_agent_tui::InteractiveChatTestAction::CancelLatestTask(
                "canceled from dashboard chat smoke".to_owned(),
            ),
        ],
        180,
        40,
    )
    .await?;

    assert!(rendered.contains("Active: Chat"));
    assert!(rendered.contains("ApprovalRequired") || rendered.contains("APPROVED"));
    assert!(rendered.contains("APPROVED"));
    assert!(rendered.contains("SessionResumed") || rendered.contains("session resumed"));
    assert!(!rendered.contains("tenant_access_token"));
    assert!(!rendered.contains("Bearer "));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

async fn start_session(endpoint: String) -> Result<String> {
    use zen_agent_proto::control::{
        session_control_client::SessionControlClient, StartSessionRequest,
    };

    let mut client = SessionControlClient::connect(endpoint).await?;
    let started = client
        .start_session(StartSessionRequest {
            working_directory: String::new(),
        })
        .await?
        .into_inner();
    Ok(started.session_id)
}

async fn spawn_test_server() -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    spawn_test_server_with_database(&temp_sqlite_database_url("dashboard-chat-smoke")).await
}

async fn spawn_test_server_with_database(
    database_url: &str,
) -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let endpoint = format!("http://{}", addr);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let database_url = database_url.to_owned();
    let workspace_root = temp_workspace_root("dashboard-chat-smoke-workspace")?;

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

async fn wait_for_serving(endpoint: &str) -> Result<()> {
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

fn temp_workspace_root(name: &str) -> Result<PathBuf> {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&path)?;
    Ok(path)
}

fn sqlite_url_from_path(path: PathBuf) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    format!("sqlite://{normalized}")
}

fn chat_workflow_snapshot(
    session_id: &str,
    transcript: Vec<(&str, &str)>,
    runtime_event_count: u64,
) -> zen_agent_tui::client::ChatWorkflowSnapshot {
    zen_agent_tui::client::ChatWorkflowSnapshot {
        session: zen_agent_tui::client::SessionSnapshot {
            session_id: session_id.to_owned(),
            lifecycle_state: "IDLE".to_owned(),
            workspace_id: "workspace-1".to_owned(),
            runtime_event_count,
            last_event_type: "AssistantTurnCompleted".to_owned(),
            authorization_root: "E:/workspace".into(),
            working_directory: "E:/workspace".into(),
        },
        transcript: zen_agent_tui::client::SessionTranscriptSnapshot {
            session_id: session_id.to_owned(),
            items: transcript
                .into_iter()
                .enumerate()
                .map(
                    |(index, (role, text))| zen_agent_tui::client::TranscriptItemSnapshot {
                        sequence_no: index as u64 + 1,
                        role: role.to_owned(),
                        text: text.to_owned(),
                        source_event_type: "TranscriptProjected".to_owned(),
                        recorded_at: "2026-07-09T00:00:00Z".to_owned(),
                    },
                )
                .collect(),
            runtime_event_count,
            last_event_type: "AssistantTurnCompleted".to_owned(),
        },
        latest_task: None,
        latest_approval: None,
        budget_usage: zen_agent_tui::client::BudgetUsageSnapshot {
            session_id: session_id.to_owned(),
            consumed_tool_units: 0,
            max_tool_units: 12,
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
