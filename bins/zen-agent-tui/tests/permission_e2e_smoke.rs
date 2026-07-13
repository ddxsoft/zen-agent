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
