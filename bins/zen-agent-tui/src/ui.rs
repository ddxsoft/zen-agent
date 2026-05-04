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

use crate::client::ControlPlaneStatusSnapshot;

pub fn draw_status_dashboard(frame: &mut Frame, snapshot: &ControlPlaneStatusSnapshot) {
    let areas = Layout::vertical([
        Constraint::Length(5),
        Constraint::Length(5),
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
            "session_store_ready: {}\nsupported_rpcs: {}",
            snapshot.session_store_ready,
            snapshot.supported_rpcs.join(",")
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
