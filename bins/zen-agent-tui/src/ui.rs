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

use crate::client::{
    ControlPlaneStatusSnapshot, SessionSnapshot, SessionTranscriptSnapshot, TaskSnapshot,
};

pub fn draw_status_dashboard(frame: &mut Frame, snapshot: &ControlPlaneStatusSnapshot) {
    let rpc_lines = snapshot
        .supported_rpcs
        .chunks(3)
        .map(|chunk| chunk.join(" | "))
        .collect::<Vec<_>>()
        .join("\n");

    let areas = Layout::vertical([
        Constraint::Length(4),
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

pub fn draw_task_board(frame: &mut Frame, tasks: &[TaskSnapshot]) {
    let body = tasks
        .iter()
        .map(|task| {
            format!(
                "{} | {} | {} | {} | approval={} | background={}",
                task.task_id,
                task.lifecycle_state,
                task.session_id,
                task.last_event_type,
                task.latest_approval_request_state,
                task.latest_background_job_state
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    frame.render_widget(
        Paragraph::new(body).block(Block::default().title("Tasks").borders(Borders::ALL)),
        frame.area(),
    );
}

pub fn render_task_board_to_terminal(tasks: &[TaskSnapshot]) -> Result<()> {
    let mut stdout: Stdout = stdout();
    enable_raw_mode()?;
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    terminal.draw(|frame| draw_task_board(frame, tasks))?;

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    Ok(())
}

pub fn render_task_board_to_string(tasks: &[TaskSnapshot], width: u16, height: u16) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");

    terminal
        .draw(|frame| draw_task_board(frame, tasks))
        .expect("draw task board");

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

pub fn draw_session_dashboard(
    frame: &mut Frame,
    session: &SessionSnapshot,
    transcript: &SessionTranscriptSnapshot,
) {
    let areas = Layout::vertical([Constraint::Length(6), Constraint::Min(6)]).split(frame.area());

    frame.render_widget(
        Paragraph::new(format!(
            "session: {}\nstate: {}\nlast_event: {}",
            session.session_id, session.lifecycle_state, session.last_event_type
        ))
        .block(Block::default().title("Session").borders(Borders::ALL)),
        areas[0],
    );

    frame.render_widget(
        Paragraph::new(
            transcript
                .items
                .iter()
                .map(|item| format!("{}: {}", item.role, item.text))
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .block(Block::default().title("Transcript").borders(Borders::ALL)),
        areas[1],
    );
}

pub fn render_session_to_string(
    session: &SessionSnapshot,
    transcript: &SessionTranscriptSnapshot,
    width: u16,
    height: u16,
) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");

    terminal
        .draw(|frame| draw_session_dashboard(frame, session, transcript))
        .expect("draw session panel");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}
