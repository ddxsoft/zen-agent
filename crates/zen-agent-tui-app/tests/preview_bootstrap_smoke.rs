use std::convert::Infallible;
use std::sync::{Arc, Mutex};

use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers, MouseButton, MouseEvent,
    MouseEventKind,
};
use ratatui::backend::TestBackend;
use ratatui::Terminal;
use zen_agent_tui_app::app::{
    Action, AppState, ComposerAction, ConnectionState, NavigationAction, OverlayKind,
    PointerAction, RecoveryState, TerminalAction, WatchMode,
};
use zen_agent_tui_app::effect::{Effect, EffectExecutor, EffectKind};
use zen_agent_tui_app::preview::{
    dispatch_preview_bootstrap, map_terminal_event, render_runtime_preview, run_preview,
    PreviewConfig, PreviewEventMode,
};
use zen_agent_tui_app::runtime::{
    EffectDispatcher, RuntimeDriver, RuntimeIngress, RuntimeInput, RuntimeRenderer,
};
use zen_agent_tui_app::terminal::{BorderSet, TerminalCapabilities};
use zen_agent_tui_app::theme::ColorDepth;
use zen_agent_tui_app::widgets::safe_endpoint_label;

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
    let mut state = AppState::default();
    state.connection = ConnectionState::Degraded;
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
        color_depth: ColorDepth::Ansi16,
    };
    let backend = TestBackend::new(160, 30);
    let mut terminal = Terminal::new(backend).expect("test terminal should build");

    terminal
        .draw(|frame| render_runtime_preview(frame, &state, capabilities, "safe-host:50051"))
        .expect("preview should render");
    let rendered = rendered_text(&terminal);

    assert!(rendered.contains("Zen Agent"));
    assert!(rendered.contains("safe-host:50051"));
    assert!(rendered.contains("session-1"));
    assert!(!rendered.contains("M4 owns the final shell"));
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
    assert_eq!(driver.state().session.watch_mode, WatchMode::Poll);
    assert_eq!(driver.state().session.requested_watch_mode, WatchMode::Poll);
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
fn terminal_events_map_to_owned_runtime_inputs_through_the_registry() {
    let key = |code, modifiers| Event::Key(KeyEvent::new(code, modifiers));
    let action = |action| Some(RuntimeInput::Action(action));

    assert_eq!(
        map_terminal_event(key(KeyCode::Char('q'), KeyModifiers::CONTROL)),
        Some(RuntimeInput::Terminal(TerminalAction::QuitRequested))
    );
    assert_eq!(
        map_terminal_event(Event::Resize(101, 39)),
        Some(RuntimeInput::Terminal(TerminalAction::Resized {
            width: 101,
            height: 39
        }))
    );
    assert_eq!(
        map_terminal_event(key(KeyCode::Tab, KeyModifiers::NONE)),
        action(Action::Navigation(NavigationAction::FocusNext))
    );
    assert_eq!(
        map_terminal_event(key(KeyCode::BackTab, KeyModifiers::SHIFT)),
        action(Action::Navigation(NavigationAction::FocusPrevious))
    );
    for (event, kind) in [
        (
            key(KeyCode::Char('k'), KeyModifiers::CONTROL),
            OverlayKind::Command,
        ),
        (
            key(KeyCode::Char('e'), KeyModifiers::CONTROL),
            OverlayKind::Sessions,
        ),
        (
            key(KeyCode::Char('\\'), KeyModifiers::CONTROL),
            OverlayKind::Context,
        ),
        (key(KeyCode::F(1), KeyModifiers::NONE), OverlayKind::Help),
    ] {
        assert_eq!(
            map_terminal_event(event),
            action(Action::Navigation(NavigationAction::OpenOverlay(kind)))
        );
    }
    assert_eq!(
        map_terminal_event(key(KeyCode::Esc, KeyModifiers::NONE)),
        action(Action::Navigation(NavigationAction::Escape))
    );
    assert_eq!(
        map_terminal_event(key(KeyCode::Char('c'), KeyModifiers::CONTROL)),
        action(Action::Navigation(NavigationAction::InterruptOrClear))
    );
    assert_eq!(
        map_terminal_event(key(KeyCode::Enter, KeyModifiers::NONE)),
        action(Action::Navigation(NavigationAction::Activate))
    );
    assert_eq!(
        map_terminal_event(key(KeyCode::Enter, KeyModifiers::ALT)),
        action(Action::Composer(ComposerAction::InsertNewline))
    );
    assert_eq!(
        map_terminal_event(key(KeyCode::Char('界'), KeyModifiers::NONE)),
        action(Action::Composer(ComposerAction::InsertText(
            "界".to_owned()
        )))
    );
    assert_eq!(
        map_terminal_event(Event::Paste("a\nb".to_owned())),
        action(Action::Composer(ComposerAction::Paste("a\nb".to_owned())))
    );

    let release = Event::Key(KeyEvent {
        code: KeyCode::Char('x'),
        modifiers: KeyModifiers::NONE,
        kind: KeyEventKind::Release,
        state: KeyEventState::NONE,
    });
    let mouse = Event::Mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 1,
        row: 1,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(
        map_terminal_event(mouse),
        action(Action::Pointer(PointerAction::PrimaryClick {
            column: 1,
            row: 1,
        }))
    );
    for ignored in [release, Event::FocusGained, Event::FocusLost] {
        assert_eq!(map_terminal_event(ignored), None);
    }
}

#[test]
fn runtime_preview_never_renders_raw_endpoint_components() {
    let state = AppState::default();
    let capabilities = TerminalCapabilities {
        stdout_is_terminal: true,
        unicode: true,
        border_set: BorderSet::Unicode,
        color_depth: ColorDepth::Ansi16,
    };
    let backend = TestBackend::new(160, 30);
    let mut terminal = Terminal::new(backend).expect("test terminal should build");
    let raw_endpoint =
        "https://operator:secret@api.example.test:7443/private?token=secret#fragment";
    let safe_label = safe_endpoint_label(raw_endpoint);

    terminal
        .draw(|frame| render_runtime_preview(frame, &state, capabilities, &safe_label))
        .expect("preview should render");
    let rendered = rendered_text(&terminal);

    assert!(rendered.contains("endpoint: configured"));
    assert!(!rendered.contains(raw_endpoint));
    for secret in ["operator", "secret", "/private", "token", "fragment"] {
        assert!(!rendered.contains(secret));
    }
}

#[tokio::test]
async fn run_preview_rejects_non_tty_before_terminal_entry() {
    let error = run_preview(config(None, PreviewEventMode::Stream))
        .await
        .expect_err("captured test stdout must not enter terminal mode");
    assert!(error.to_string().contains("tui.preview.tty_required"));
}
