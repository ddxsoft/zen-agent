use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};
use std::fs;
use std::path::Path;
use zen_agent_tui::client::RuntimeEventSnapshot;
use zen_agent_tui::dashboard::approval::ApprovalResponseRequest;
use zen_agent_tui::dashboard::chat_tab::{render_chat_tab_lines, ChatTab};
use zen_agent_tui::dashboard::{DashboardPanels, DashboardState, DashboardTab};
use zen_agent_tui::test_support::approval::RecordingApprovalResponder;
use zen_agent_tui::ui::{self, InteractiveChatState};

fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
    KeyEvent {
        code,
        modifiers,
        kind: KeyEventKind::Press,
        state: KeyEventState::NONE,
    }
}

fn approval_required_event() -> RuntimeEventSnapshot {
    RuntimeEventSnapshot {
        session_id: "session-m2".to_owned(),
        sequence_no: 7,
        event_type: "ApprovalRequired".to_owned(),
        payload_json: serde_json::json!({
            "approval_request_id": "approval-m2",
            "task_id": "task-m2",
            "requested_action": "native.fs.write",
            "reason": "requires approval",
            "command": null,
            "path": "m2.txt",
            "workspace_root": "E:/workspace",
            "sandbox_profile_name": "WORKSPACE_WRITE",
            "estimated_tool_units": 1,
            "risk_reason": "writes a workspace file",
            "pattern_key": "native.fs.write:m2.txt",
            "operator_explanation": "file write requires approval"
        })
        .to_string(),
        recorded_at: "2026-07-13T00:00:00Z".to_owned(),
        requested_after_sequence_no: 6,
        latest_sequence_no: 7,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    }
}

fn pending_approval_state() -> InteractiveChatState {
    let mut state = InteractiveChatState::for_session("session-m2".to_owned());
    state.apply_runtime_event(&approval_required_event());
    state
}

fn panels_with_state(state: InteractiveChatState) -> DashboardPanels {
    DashboardPanels::new(vec![Box::new(ChatTab::with_state(state))])
}

#[test]
fn approval_prompt_renders_in_frame() {
    let state = pending_approval_state();
    let ratatui_frame = ui::render_interactive_chat_to_string(&state, 180, 40);
    let dashboard_frame =
        render_chat_tab_lines(Some(&state), Some("session-m2"), true, None).join("\n");

    for rendered in [&ratatui_frame, &dashboard_frame] {
        assert!(rendered.contains("approval-m2"));
        assert!(rendered.contains("PENDING"));
        assert!(rendered.contains("Ctrl+A approve"));
        assert!(rendered.contains("Ctrl+D deny"));
    }
    assert!(ratatui_frame.contains("m2.txt"));
    assert!(ratatui_frame.contains("WORKSPACE_WRITE"));
    assert!(ratatui_frame.contains("writes a workspace file"));
}
fn pending_dashboard() -> (DashboardState, DashboardPanels) {
    let state = pending_approval_state();
    (
        DashboardState::new(
            "http://127.0.0.1:50051".to_owned(),
            DashboardTab::Chat,
            Some("session-m2".to_owned()),
        ),
        panels_with_state(state),
    )
}

#[tokio::test]
async fn ctrl_a_submits_approve_intent() -> Result<()> {
    let (mut dashboard, mut panels) = pending_dashboard();
    let recorder = RecordingApprovalResponder::succeeding();

    zen_agent_tui::dashboard::handle_dashboard_key(
        &mut dashboard,
        &mut panels,
        key(KeyCode::Char('a'), KeyModifiers::CONTROL),
    );
    zen_agent_tui::dashboard::dispatch_pending_approval_with_responder_for_test(
        &mut panels,
        &recorder,
    )
    .await
    .map_err(anyhow::Error::msg)?;

    assert_eq!(
        recorder.calls(),
        vec![ApprovalResponseRequest {
            approval_request_id: "approval-m2".to_owned(),
            decision: "approve".to_owned(),
            note: "approved from tui dashboard".to_owned(),
        }]
    );
    Ok(())
}

#[tokio::test]
async fn ctrl_d_submits_deny_intent() -> Result<()> {
    let (mut dashboard, mut panels) = pending_dashboard();
    let recorder = RecordingApprovalResponder::succeeding();

    zen_agent_tui::dashboard::handle_dashboard_key(
        &mut dashboard,
        &mut panels,
        key(KeyCode::Char('d'), KeyModifiers::CONTROL),
    );
    zen_agent_tui::dashboard::dispatch_pending_approval_with_responder_for_test(
        &mut panels,
        &recorder,
    )
    .await
    .map_err(anyhow::Error::msg)?;

    assert_eq!(
        recorder.calls(),
        vec![ApprovalResponseRequest {
            approval_request_id: "approval-m2".to_owned(),
            decision: "deny".to_owned(),
            note: "denied from tui dashboard".to_owned(),
        }]
    );
    Ok(())
}

#[tokio::test]
async fn approval_already_resolved_is_non_fatal() -> Result<()> {
    let (mut dashboard, mut panels) = pending_dashboard();
    let recorder =
        RecordingApprovalResponder::failing("RPC failed: approval request already resolved");

    zen_agent_tui::dashboard::handle_dashboard_key(
        &mut dashboard,
        &mut panels,
        key(KeyCode::Char('a'), KeyModifiers::CONTROL),
    );
    zen_agent_tui::dashboard::dispatch_pending_approval_with_responder_for_test(
        &mut panels,
        &recorder,
    )
    .await
    .map_err(anyhow::Error::msg)?;

    assert_eq!(recorder.calls().len(), 1, "already-resolved must not retry");
    Ok(())
}

#[tokio::test]
async fn ordinary_approval_error_is_redacted_and_returned() {
    let (mut dashboard, mut panels) = pending_dashboard();
    let recorder =
        RecordingApprovalResponder::failing("RPC failed: Bearer live-token app_secret=hidden");

    zen_agent_tui::dashboard::handle_dashboard_key(
        &mut dashboard,
        &mut panels,
        key(KeyCode::Char('a'), KeyModifiers::CONTROL),
    );
    let error = zen_agent_tui::dashboard::dispatch_pending_approval_with_responder_for_test(
        &mut panels,
        &recorder,
    )
    .await
    .expect_err("ordinary approval failure must be returned");

    assert_eq!(error, "REDACTED");
    assert!(!error.contains("live-token"));
    assert_eq!(recorder.calls().len(), 1);
}

#[tokio::test]
async fn approval_hotkey_without_pending_request_does_not_call_backend() -> Result<()> {
    let state = InteractiveChatState::for_session("session-m2".to_owned());
    let mut dashboard = DashboardState::new(
        "http://127.0.0.1:50051".to_owned(),
        DashboardTab::Chat,
        Some("session-m2".to_owned()),
    );
    let mut panels = panels_with_state(state);
    let recorder = RecordingApprovalResponder::succeeding();

    zen_agent_tui::dashboard::handle_dashboard_key(
        &mut dashboard,
        &mut panels,
        key(KeyCode::Char('a'), KeyModifiers::CONTROL),
    );
    zen_agent_tui::dashboard::dispatch_pending_approval_with_responder_for_test(
        &mut panels,
        &recorder,
    )
    .await
    .map_err(anyhow::Error::msg)?;

    assert_eq!(dashboard.status_line, "no pending approval");
    assert!(recorder.calls().is_empty());
    Ok(())
}

#[test]
fn permission_e2e_source_has_no_live_service_dependencies() -> Result<()> {
    let source = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/permission_e2e_smoke.rs"),
    )?;
    let forbidden = [
        concat!("Tcp", "Listener"),
        concat!("zen_agent_", "service"),
        concat!("DATABASE_", "URL"),
        concat!("OPENAI_", "API_KEY"),
        concat!("FEISHU_", "APP_SECRET"),
        concat!("respond_", "approval("),
    ];
    for token in forbidden {
        assert!(
            !source.contains(token),
            "permission E2E must not contain live dependency token {token}"
        );
    }
    Ok(())
}
