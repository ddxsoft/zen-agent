use anyhow::Result;
use crossterm::{
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{
    backend::{CrosstermBackend, TestBackend},
    layout::{Constraint, Layout},
    prelude::Frame,
    widgets::{Block, Borders, Paragraph},
    Terminal,
};
use std::io::{stdout, Stdout};

use crate::client::{ControlPlaneStatusSnapshot, SessionTranscriptSnapshot};

pub fn draw_status_dashboard(frame: &mut Frame, snapshot: &ControlPlaneStatusSnapshot) {
    let rpc_lines = match snapshot.supported_rpcs.as_slice() {
        [a, b, c, d, e, f] => format!("{a} | {b}\n{c} | {d}\n{e}\n{f}"),
        _ => snapshot.supported_rpcs.join("\n"),
    };

    let areas = Layout::vertical([
        Constraint::Length(4),
        Constraint::Length(4),
        Constraint::Min(3),
    ])
    .split(frame.area());

    frame.render_widget(
        Paragraph::new(format!(
            "service: {}\nstatus: {}",
            snapshot.service_name, snapshot.status
        ))
        .block(Block::default().title("Connection").borders(Borders::ALL)),
        areas[0],
    );

    frame.render_widget(
        Paragraph::new(format!(
            "phase: {}\nprotocol: {}\ncrate: {}",
            snapshot.phase, snapshot.protocol_version, snapshot.crate_version
        ))
        .block(Block::default().title("Version").borders(Borders::ALL)),
        areas[1],
    );

    frame.render_widget(
        Paragraph::new(format!(
            "session_store_ready: {}\nsupported_rpcs:\n{}",
            snapshot.session_store_ready, rpc_lines
        ))
        .block(
            Block::default()
                .title("Session Shell")
                .borders(Borders::ALL),
        ),
        areas[2],
    );
}

pub fn render_status_to_terminal(snapshot: &ControlPlaneStatusSnapshot) -> Result<()> {
    let mut stdout: Stdout = stdout();
    enable_raw_mode()?;
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    terminal.draw(|frame| draw_status_dashboard(frame, snapshot))?;

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    Ok(())
}

pub fn render_status_to_string(
    snapshot: &ControlPlaneStatusSnapshot,
    width: u16,
    height: u16,
) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");

    terminal
        .draw(|frame| draw_status_dashboard(frame, snapshot))
        .expect("draw status panel");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}

pub fn draw_transcript_dashboard(frame: &mut Frame, snapshot: &SessionTranscriptSnapshot) {
    frame.render_widget(
        Paragraph::new(
            snapshot
                .items
                .iter()
                .map(|item| format!("{}: {}", item.role, item.text))
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .block(Block::default().title("Transcript").borders(Borders::ALL)),
        frame.area(),
    );
}

pub fn render_transcript_to_string(
    snapshot: &SessionTranscriptSnapshot,
    width: u16,
    height: u16,
) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");

    terminal
        .draw(|frame| draw_transcript_dashboard(frame, snapshot))
        .expect("draw transcript panel");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}
