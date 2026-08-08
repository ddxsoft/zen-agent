use ratatui::backend::TestBackend;
use ratatui::Terminal;
use zen_agent_tui_app::preview::{render_preview, PreviewConfig, PreviewEventMode};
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

#[test]
fn static_preview_uses_safe_config_projection_and_ascii_fallback() {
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
        .draw(|frame| render_preview(frame, &config, capabilities))
        .expect("preview should render");
    let rendered = rendered_text(&terminal);

    assert!(rendered.contains("Zen Agent Next Preview"));
    assert!(rendered.contains("Application core bootstrap"));
    assert!(rendered.contains("session: session-1"));
    assert!(rendered.contains("event mode: poll"));
    assert!(rendered.contains('+'));
    assert!(!rendered.contains("http://127.0.0.1:50051"));
    assert!(!rendered.contains("skill.safe-execution"));
}
