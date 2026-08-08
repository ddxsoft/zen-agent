use std::io::{self, stdout};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use crossterm::event::{self, Event};
use ratatui::backend::CrosstermBackend;
use ratatui::symbols::border;
use ratatui::text::{Line, Text};
use ratatui::widgets::{Block, Paragraph};
use ratatui::{Frame, Terminal};
use zen_agent_client::{ChatEventLoopConfig, ChatEventMode};

use crate::app::{
    Action, AppState, ComposerAction, ConnectionState, RecoveryState, SessionAction,
    TerminalAction, WatchMode,
};
use crate::effect::{EffectExecutor, EffectRuntime, TypedClientEffectHandler};
use crate::input::{map_key_event, ActionRegistry};
use crate::runtime::{
    EffectDispatcher, RuntimeDriver, RuntimeIngress, RuntimeInput, RuntimeRenderer, RuntimeStats,
    TimerEvent,
};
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
const PRODUCER_POLL_INTERVAL: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewEventMode {
    Stream,
    Poll,
}

impl PreviewEventMode {
    const fn watch_mode(self) -> WatchMode {
        match self {
            Self::Stream => WatchMode::Stream,
            Self::Poll => WatchMode::Poll,
        }
    }

    const fn client_mode(self) -> ChatEventMode {
        match self {
            Self::Stream => ChatEventMode::Stream,
            Self::Poll => ChatEventMode::Poll,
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
    let render_result = run_preview_runtime(config, capabilities).await;
    let restore_result = guard.restore();

    match (render_result, restore_result) {
        (Ok(_), Ok(())) => Ok(()),
        (Err(render_error), Ok(())) => Err(render_error),
        (Ok(_), Err(restore_error)) => Err(restore_error.into()),
        (Err(render_error), Err(restore_error)) => Err(anyhow!(
            "tui.preview.render_and_restore_failed: render={render_error}; restore={restore_error}"
        )),
    }
}

pub fn dispatch_preview_bootstrap<D, R>(driver: &mut RuntimeDriver<D, R>, config: &PreviewConfig)
where
    D: EffectDispatcher,
    R: RuntimeRenderer,
{
    driver.dispatch_action(Action::Bootstrap {
        watch_mode: config.event_mode.watch_mode(),
    });
    driver.dispatch_action(Action::Composer(ComposerAction::ConfigureSkills(
        config.skill_names.clone(),
    )));
    if let Some(session_id) = &config.session_id {
        driver.dispatch_action(Action::Session(SessionAction::Select(session_id.clone())));
    }
}

pub fn map_terminal_event(event: Event) -> Option<TerminalAction> {
    match event {
        Event::Resize(width, height) => Some(TerminalAction::Resized { width, height }),
        Event::Key(key) => match map_key_event(&ActionRegistry, key) {
            Some(RuntimeInput::Terminal(action)) => Some(action),
            Some(RuntimeInput::Action(_)) | None => None,
        },
        _ => None,
    }
}

pub fn render_runtime_preview(
    frame: &mut Frame<'_>,
    state: &AppState,
    capabilities: TerminalCapabilities,
) {
    let border_set = match capabilities.border_set {
        BorderSet::Unicode => border::PLAIN,
        BorderSet::Ascii => ASCII_BORDER,
    };
    let session = state
        .session
        .selected_session_id
        .as_deref()
        .unwrap_or("not selected");
    let block = Block::bordered()
        .title(" Zen Agent Next Preview ")
        .border_set(border_set);
    let text = Text::from(vec![
        Line::from(format!(
            "connection: {}",
            connection_label(&state.connection)
        )),
        Line::from(format!("session: {session}")),
        Line::from(format!(
            "watch mode: {}",
            watch_label(state.session.watch_mode)
        )),
        Line::from(format!(
            "recovery: {}",
            recovery_label(state.session.recovery)
        )),
        Line::from(format!(
            "applied sequence: {}",
            state.conversation.applied_sequence
        )),
        Line::from("Ctrl+Q quits; M4 owns the final shell"),
    ]);
    frame.render_widget(Paragraph::new(text).block(block), frame.area());
}

async fn run_preview_runtime(
    config: PreviewConfig,
    capabilities: TerminalCapabilities,
) -> Result<RuntimeStats> {
    let backend = CrosstermBackend::new(stdout());
    let terminal = Terminal::new(backend)?;
    let renderer = PreviewRuntimeRenderer {
        terminal,
        capabilities,
    };
    let (executor, completion_rx) = EffectExecutor::new();
    let (ingress, queues) = RuntimeIngress::new(completion_rx);
    let watch_config = ChatEventLoopConfig {
        event_mode: config.event_mode.client_mode(),
        ..Default::default()
    };
    let handler =
        TypedClientEffectHandler::new(config.endpoint.clone()).with_watch_config(watch_config);
    let runtime = EffectRuntime::new(handler, executor, ingress.service_sender());
    let mut driver = RuntimeDriver::new(AppState::default(), queues, runtime, renderer);
    dispatch_preview_bootstrap(&mut driver, &config);

    let stopped = Arc::new(AtomicBool::new(false));
    let terminal_task = start_terminal_producer(ingress.clone(), Arc::clone(&stopped));
    let timer_task = start_timer_producer(ingress, Arc::clone(&stopped));
    let result = driver.run_until_exit().await.map_err(Into::into);
    stopped.store(true, Ordering::Release);
    let _ = terminal_task.await;
    let _ = timer_task.await;
    result
}

fn start_terminal_producer(
    ingress: RuntimeIngress,
    stopped: Arc<AtomicBool>,
) -> tokio::task::JoinHandle<io::Result<()>> {
    tokio::task::spawn_blocking(move || {
        while !stopped.load(Ordering::Acquire) {
            if !event::poll(PRODUCER_POLL_INTERVAL)? {
                continue;
            }
            let Some(action) = map_terminal_event(event::read()?) else {
                continue;
            };
            let is_quit = action == TerminalAction::QuitRequested;
            tokio::runtime::Handle::current()
                .block_on(ingress.send_terminal(action))
                .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "runtime stopped"))?;
            if is_quit {
                break;
            }
        }
        Ok(())
    })
}

fn start_timer_producer(
    ingress: RuntimeIngress,
    stopped: Arc<AtomicBool>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(250));
        while !stopped.load(Ordering::Acquire) {
            interval.tick().await;
            ingress.publish_timer(TimerEvent::Tick(Instant::now()));
        }
    })
}

struct PreviewRuntimeRenderer {
    terminal: Terminal<CrosstermBackend<io::Stdout>>,
    capabilities: TerminalCapabilities,
}

impl RuntimeRenderer for PreviewRuntimeRenderer {
    type Error = io::Error;

    fn draw(&mut self, state: &AppState) -> Result<(), Self::Error> {
        self.terminal
            .draw(|frame| render_runtime_preview(frame, state, self.capabilities))?;
        Ok(())
    }
}

const fn connection_label(connection: &ConnectionState) -> &'static str {
    match connection {
        ConnectionState::Disconnected => "disconnected",
        ConnectionState::Connecting => "connecting",
        ConnectionState::Connected => "connected",
        ConnectionState::Degraded => "degraded",
        ConnectionState::Reconnecting { .. } => "reconnecting",
    }
}

const fn watch_label(mode: WatchMode) -> &'static str {
    match mode {
        WatchMode::Stream => "stream",
        WatchMode::Poll => "poll",
    }
}

const fn recovery_label(recovery: RecoveryState) -> &'static str {
    match recovery {
        RecoveryState::Watching => "watching",
        RecoveryState::Resyncing => "resyncing",
    }
}
