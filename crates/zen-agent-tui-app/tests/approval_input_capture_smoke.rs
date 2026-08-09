use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use zen_agent_client::snapshots::RuntimeEventSnapshot;
use zen_agent_tui_app::app::{
    reduce, Action, AppState, ChatAction, ComposerAction, NavigationAction, OverlayKind,
    ServiceAction, TerminalAction, WatchMode,
};
use zen_agent_tui_app::input::{map_key_event, map_paste, ActionRegistry};
use zen_agent_tui_app::runtime::{
    classify_safe_runtime_event, RuntimeInput, ScopedServiceBatch, SequenceOutcome,
    SequenceProcessor,
};

const SESSION_ID: &str = "session-1";
const REQUEST_ID: &str = "approval-request-input";

fn approval_state() -> AppState {
    let mut state = AppState::default();
    state.session.selected_session_id = Some(SESSION_ID.to_owned());
    state.composer.buffer = "draft".to_owned();
    state.composer.cursor = state.composer.buffer.len();
    let event = RuntimeEventSnapshot {
        session_id: SESSION_ID.to_owned(),
        sequence_no: 1,
        event_type: "ApprovalRequired".to_owned(),
        payload_json: format!(
            r#"{{"approval_request_id":"{REQUEST_ID}","task_id":"task-1","session_id":"{SESSION_ID}","approval_state":"PENDING","requested_action":"native.shell.run","reason":"review","command":"cargo test","workspace_root":"E:/workspace","authorization_root":"E:/workspace","working_directory":"E:/workspace","sandbox_profile_name":"WORKSPACE_SHELL","estimated_tool_units":1,"risk_reason":"workspace command"}}"#
        ),
        recorded_at: "2026-08-09T00:00:00Z".to_owned(),
        requested_after_sequence_no: 0,
        latest_sequence_no: 1,
        replay_kind: "LIVE".to_owned(),
        stream_terminal: false,
    };
    let scope = state.effect_scope();
    let mut processor = SequenceProcessor::new(scope.clone(), 0);
    let SequenceOutcome::Applied(batch) = processor.push(ScopedServiceBatch {
        effect_id: zen_agent_tui_app::effect::EffectId(77),
        scope,
        session_id: SESSION_ID.to_owned(),
        effective_mode: WatchMode::Stream,
        notice_code: None,
        events: vec![classify_safe_runtime_event(&event)],
    }) else {
        panic!("approval event should project");
    };
    reduce(
        &mut state,
        Action::Service(ServiceAction::EventsApplied(batch)),
    );
    state
}

fn mapped_action(key: KeyEvent) -> Action {
    let Some(RuntimeInput::Action(action)) = map_key_event(&ActionRegistry, key) else {
        panic!("expected mapped action");
    };
    action
}

#[test]
fn approval_layer_swallows_plain_text_page_scroll_and_drawer_shortcuts() {
    let mut state = approval_state();
    let composer_before = state.composer.clone();
    let viewport_before = state.conversation.scrollback.viewport.clone();
    let overlay_before = state.overlay;

    let actions = [
        mapped_action(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE)),
        Action::Chat(ChatAction::ScrollBy(8)),
        Action::Navigation(NavigationAction::OpenOverlay(OverlayKind::Context)),
    ];
    for action in actions {
        let reduction = reduce(&mut state, action);
        assert!(reduction.effects.is_empty());
        assert_eq!(state.composer, composer_before);
        assert_eq!(state.conversation.scrollback.viewport, viewport_before);
        assert_eq!(state.overlay, overlay_before);
    }
}

#[test]
fn approval_layer_keeps_escape_ctrl_c_ctrl_q_semantics_explicit() {
    let mut escaped = approval_state();
    reduce(
        &mut escaped,
        mapped_action(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
    );
    assert!(escaped.approval.is_none());
    assert_eq!(escaped.composer.buffer, "draft");

    let mut interrupted = approval_state();
    reduce(
        &mut interrupted,
        mapped_action(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)),
    );
    assert!(interrupted.approval.is_none());
    assert_eq!(interrupted.composer.buffer, "draft");
    reduce(
        &mut interrupted,
        mapped_action(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)),
    );
    assert!(interrupted.composer.buffer.is_empty());

    assert_eq!(
        map_key_event(
            &ActionRegistry,
            KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL),
        ),
        Some(RuntimeInput::Terminal(TerminalAction::QuitRequested))
    );
}

#[test]
fn paste_arrives_as_one_action_and_is_blocked_by_overlay() {
    let mapped = map_paste("line one\nline two".to_owned());
    assert_eq!(
        mapped,
        Some(RuntimeInput::Action(Action::Composer(
            ComposerAction::Paste("line one\nline two".to_owned())
        )))
    );

    let mut state = approval_state();
    let before = state.composer.clone();
    let Some(RuntimeInput::Action(action)) = mapped else {
        panic!("paste should map to one action");
    };
    let reduction = reduce(&mut state, action);
    assert!(reduction.effects.is_empty());
    assert_eq!(state.composer, before);
}
