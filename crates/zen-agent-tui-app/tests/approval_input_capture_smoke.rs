use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::backend::TestBackend;
use ratatui::layout::Rect;
use ratatui::Terminal;
use zen_agent_client::snapshots::RuntimeEventSnapshot;
use zen_agent_tui_app::app::{
    reduce, Action, AppState, ApprovalDecision, ChatAction, ComposerAction, NavigationAction,
    OverlayKind, ServiceAction, TerminalAction, WatchMode,
};
use zen_agent_tui_app::effect::EffectKind;
use zen_agent_tui_app::input::{map_key_event, map_paste, ActionRegistry};
use zen_agent_tui_app::layout::{ChatLayout, LayoutContext};
use zen_agent_tui_app::preview::map_terminal_event;
use zen_agent_tui_app::runtime::{
    classify_safe_runtime_event, RuntimeInput, ScopedServiceBatch, SequenceOutcome,
    SequenceProcessor,
};
use zen_agent_tui_app::terminal::{BorderSet, TerminalCapabilities};
use zen_agent_tui_app::theme::{ColorDepth, Theme};
use zen_agent_tui_app::widgets::{render_shell_regions, RenderContext};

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

fn rendered_symbols(state: &AppState, width: u16, height: u16) -> Vec<String> {
    let layout = ChatLayout::compute(
        Rect::new(0, 0, width, height),
        &LayoutContext {
            overlay: state.overlay.map(|overlay| overlay.kind),
        },
    );
    let registry = ActionRegistry;
    let context = RenderContext {
        capabilities: TerminalCapabilities {
            stdout_is_terminal: true,
            unicode: false,
            border_set: BorderSet::Ascii,
            color_depth: ColorDepth::NoColor,
        },
        theme: Theme::default_dark(),
        registry: &registry,
        workspace_label: "workspace",
        endpoint_label: "endpoint",
    };
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("terminal");
    terminal
        .draw(|frame| render_shell_regions(frame, state, &layout, &context))
        .expect("draw");
    let width = usize::from(width);
    terminal
        .backend()
        .buffer()
        .content()
        .chunks(width)
        .map(|row| row.iter().map(|cell| cell.symbol()).collect())
        .collect()
}

fn word_cell(rows: &[String], word: &str) -> Option<(u16, u16)> {
    rows.iter().enumerate().find_map(|(row, line)| {
        line.find(word).map(|column| {
            (
                u16::try_from(column).expect("column"),
                u16::try_from(row).expect("row"),
            )
        })
    })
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
fn clicking_deny_selects_it_and_submits_the_decision() {
    let mut state = approval_state();
    let width = 100;
    let height = 28;
    reduce(
        &mut state,
        Action::Terminal(TerminalAction::Resized { width, height }),
    );
    let rows = rendered_symbols(&state, width, height);
    let (column, row) = word_cell(&rows, "Deny").expect("Deny stays visible in the approval layer");
    let event = crossterm::event::Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    });
    let Some(RuntimeInput::Action(action)) = map_terminal_event(event) else {
        panic!("approval choice click must become an action");
    };
    let reduction = reduce(&mut state, action);
    let decision = reduction
        .effects
        .iter()
        .find_map(|effect| match &effect.kind {
            EffectKind::RespondApproval { decision, .. } => Some(*decision),
            _ => None,
        });
    assert_eq!(decision, Some(ApprovalDecision::Deny));
    assert!(
        matches!(
            state.approval.as_ref().map(|approval| approval.posture),
            Some(zen_agent_tui_app::app::ApprovalPosture::Submitting {
                decision: ApprovalDecision::Deny,
                ..
            })
        ),
        "clicking Deny must submit and leave the layer in flight"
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
