use std::convert::Infallible;
use std::sync::{Arc, Mutex};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use ratatui::backend::TestBackend;
use ratatui::Terminal;
use zen_agent_tui_app::app::{AppState, ConnectionState, RecoveryState, TerminalAction, WatchMode};
use zen_agent_tui_app::effect::{Effect, EffectExecutor, EffectKind};
use zen_agent_tui_app::preview::{
    dispatch_preview_bootstrap, map_terminal_event, render_runtime_preview, run_preview,
    PreviewConfig, PreviewEventMode,
};
use zen_agent_tui_app::runtime::{
    EffectDispatcher, RuntimeDriver, RuntimeIngress, RuntimeRenderer,
};
use zen_agent_tui_app::terminal::{BorderSet, TerminalCapabilities};

fn rendered_text(terminal: &Terminal<TestBackend>) -> String {
    let buffer = terminal.backend().buffer();
    let width = buffer.area.width as usize;
    buffer
        .content()
        .chunks(width)
        .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Clone, Default)]
struct RecordingDispatcher(Arc<Mutex<Vec<Effect>>>);

impl EffectDispatcher for RecordingDispatcher {
    fn dispatch(&mut self, effect: Effect) {
        self.0.lock().unwrap().push(effect);
    }
}

#[derive(Clone, Default)]
struct NoopRenderer;

impl RuntimeRenderer for NoopRenderer {
    type Error = Infallible;

    fn draw(&mut self, _: &AppState) -> Result<(), Self::Error> {
        Ok(())
    }
}

fn config(session_id: Option<&str>, event_mode: PreviewEventMode) -> PreviewConfig {
    PreviewConfig {
        endpoint: "http://127.0.0.1:50051".to_owned(),
        session_id: session_id.map(str::to_owned),
        skill_names: vec!["skill.safe-execution".to_owned()],
        event_mode,
    }
}

#[test]
fn runtime_preview_uses_safe_typed_state_projection_and_ascii_fallback() {
    let mut state = AppState {
        connection: ConnectionState::Degraded,
        ..AppState::default()
    };
    state.session.selected_session_id = Some("session-1".to_owned());
    state.session.watch_mode = WatchMode::Poll;
    state.session.recovery = RecoveryState::Resyncing;
    state.conversation.applied_sequence = 17;
    let config = PreviewConfig {
        endpoint: "http://127.0.0.1:50051".to_owned(),
        session_id: Some("session-1".to_owned()),
        skill_names: vec!["skill.safe-execution".to_owned()],
        event_mode: PreviewEventMode::Poll,
    };
    let capabilities = TerminalCapabilities {
        stdout_is_terminal: true,
        unicode: false,
        border_set: BorderSet::Ascii,
    };
    let backend = TestBackend::new(80, 8);
    let mut terminal = Terminal::new(backend).expect("test terminal should build");

    terminal
        .draw(|frame| render_runtime_preview(frame, &state, capabilities))
        .expect("preview should render");
    let rendered = rendered_text(&terminal);

    assert!(rendered.contains("Zen Agent Next Preview"));
    assert!(rendered.contains("connection: degraded"));
    assert!(rendered.contains("session: session-1"));
    assert!(rendered.contains("watch mode: poll"));
    assert!(rendered.contains("recovery: resyncing"));
    assert!(rendered.contains("applied sequence: 17"));
    assert!(rendered.contains("M4 owns the final shell"));
    assert!(rendered.contains('+'));
    assert!(!rendered.contains(&config.endpoint));
    assert!(!rendered.contains(&config.skill_names[0]));
}

#[test]
fn bootstrap_and_optional_selection_are_reduced_in_order() {
    let (executor, completion_rx) = EffectExecutor::new();
    let (_ingress, queues) = RuntimeIngress::new(completion_rx);
    let dispatcher = RecordingDispatcher::default();
    let effects = dispatcher.0.clone();
    let mut driver = RuntimeDriver::new(AppState::default(), queues, dispatcher, NoopRenderer);

    dispatch_preview_bootstrap(
        &mut driver,
        &config(Some("session-1"), PreviewEventMode::Poll),
    );

    let effects = effects.lock().unwrap();
    assert!(matches!(effects[0].kind, EffectKind::Connect));
    assert!(matches!(effects[1].kind, EffectKind::ListSessions));
    assert!(matches!(effects[2].kind, EffectKind::CancelScope { .. }));
    assert!(
        matches!(effects[3].kind, EffectKind::LoadSession { ref session_id } if session_id == "session-1")
    );
    assert_eq!(driver.state().session.watch_mode, WatchMode::Stream);
    assert_eq!(
        driver.state().composer.configured_skills,
        vec!["skill.safe-execution".to_owned()]
    );
    assert_eq!(
        driver.state().session.selected_session_id.as_deref(),
        Some("session-1")
    );
    drop(executor);
}

#[test]
fn only_ctrl_q_and_resize_map_directly_to_m3_terminal_actions() {
    let ctrl_q = Event::Key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL));
    assert_eq!(
        map_terminal_event(ctrl_q),
        Some(TerminalAction::QuitRequested)
    );
    assert_eq!(
        map_terminal_event(Event::Resize(101, 39)),
        Some(TerminalAction::Resized {
            width: 101,
            height: 39
        })
    );
    assert_eq!(
        map_terminal_event(Event::Key(KeyEvent::new(
            KeyCode::Char('q'),
            KeyModifiers::NONE
        ))),
        None
    );
    assert_eq!(
        map_terminal_event(Event::Key(KeyEvent::new(
            KeyCode::Char('x'),
            KeyModifiers::CONTROL
        ))),
        None
    );
}

#[tokio::test]
async fn run_preview_rejects_non_tty_before_terminal_entry() {
    let error = run_preview(config(None, PreviewEventMode::Stream))
        .await
        .expect_err("captured test stdout must not enter terminal mode");
    assert!(error.to_string().contains("tui.preview.tty_required"));
}
