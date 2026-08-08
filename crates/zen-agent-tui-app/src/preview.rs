use std::io::{self, stdout};

use anyhow::{anyhow, Result};
use ratatui::backend::CrosstermBackend;
use ratatui::symbols::border;
use ratatui::text::{Line, Text};
use ratatui::widgets::{Block, Paragraph};
use ratatui::{Frame, Terminal};

use crate::terminal::{
    detect_terminal_capabilities, BorderSet, TerminalCapabilities, TerminalGuard,
};

const ASCII_BORDER: border::Set = border::Set {
    top_left: "+",
    top_right: "+",
    bottom_left: "+",
    bottom_right: "+",
    vertical_left: "|",
    vertical_right: "|",
    horizontal_top: "-",
    horizontal_bottom: "-",
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewEventMode {
    Stream,
    Poll,
}

impl PreviewEventMode {
    fn label(self) -> &'static str {
        match self {
            Self::Stream => "stream",
            Self::Poll => "poll",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewConfig {
    pub endpoint: String,
    pub session_id: Option<String>,
    pub skill_names: Vec<String>,
    pub event_mode: PreviewEventMode,
}

pub async fn run_preview(config: PreviewConfig) -> Result<()> {
    let capabilities = detect_terminal_capabilities();
    if !capabilities.stdout_is_terminal {
        return Err(anyhow!("tui.preview.tty_required"));
    }

    let guard = TerminalGuard::enter()?;
    let render_result = render_to_stdout(&config, capabilities);
    let restore_result = guard.restore();

    match (render_result, restore_result) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(render_error), Ok(())) => Err(render_error.into()),
        (Ok(()), Err(restore_error)) => Err(restore_error.into()),
        (Err(render_error), Err(restore_error)) => Err(anyhow!(
            "tui.preview.render_and_restore_failed: render={render_error}; restore={restore_error}"
        )),
    }
}

pub fn render_preview(
    frame: &mut Frame<'_>,
    config: &PreviewConfig,
    capabilities: TerminalCapabilities,
) {
    let border_set = match capabilities.border_set {
        BorderSet::Unicode => border::PLAIN,
        BorderSet::Ascii => ASCII_BORDER,
    };
    let session = config.session_id.as_deref().unwrap_or("not selected");
    let block = Block::bordered()
        .title(" Zen Agent Next Preview ")
        .border_set(border_set);
    let text = Text::from(vec![
        Line::from("Application core bootstrap"),
        Line::from(format!("session: {session}")),
        Line::from(format!("event mode: {}", config.event_mode.label())),
        Line::from("M1 static frame; returns after terminal restoration"),
    ]);
    frame.render_widget(Paragraph::new(text).block(block), frame.area());
}

fn render_to_stdout(config: &PreviewConfig, capabilities: TerminalCapabilities) -> io::Result<()> {
    let backend = CrosstermBackend::new(stdout());
    let mut terminal = Terminal::new(backend)?;
    terminal.draw(|frame| render_preview(frame, config, capabilities))?;
    Ok(())
}
