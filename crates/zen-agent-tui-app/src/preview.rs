use std::io::{self, stdout};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use crossterm::event::{self, Event, MouseButton, MouseEvent, MouseEventKind};
use ratatui::backend::CrosstermBackend;
use ratatui::{Frame, Terminal};
use zen_agent_client::{ChatEventLoopConfig, ChatEventMode};

use crate::app::{
    Action, AppState, ComposerAction, PointerAction, Route, SessionAction, TerminalAction,
    WatchMode,
};
use crate::effect::{EffectExecutor, EffectRuntime, TypedClientEffectHandler};
use crate::input::{map_key_event, map_paste, ActionRegistry};
use crate::layout::{ChatLayout, LayoutContext, WorkLayout};
use crate::runtime::{
    EffectDispatcher, RuntimeDriver, RuntimeIngress, RuntimeInput, RuntimeRenderer, RuntimeStats,
    TimerEvent,
};
use crate::terminal::{detect_terminal_capabilities, TerminalCapabilities, TerminalGuard};
use crate::theme::Theme;
use crate::widgets::{
    render_shell_regions, render_work_shell_regions, safe_endpoint_label, RenderContext,
};
const PRODUCER_POLL_INTERVAL: Duration = Duration::from_millis(50);
static ACTION_REGISTRY: ActionRegistry = ActionRegistry;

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

pub fn map_terminal_event(event: Event) -> Option<RuntimeInput> {
    map_terminal_event_with_registry(&ACTION_REGISTRY, event)
}

fn map_terminal_event_with_registry(
    registry: &ActionRegistry,
    event: Event,
) -> Option<RuntimeInput> {
    match event {
        Event::Resize(width, height) => Some(RuntimeInput::Terminal(TerminalAction::Resized {
            width,
            height,
        })),
        Event::Key(key) => map_key_event(registry, key),
        Event::Paste(text) => map_paste(text),
        Event::Mouse(mouse) => map_primary_click(mouse),
        _ => None,
    }
}

fn map_primary_click(mouse: MouseEvent) -> Option<RuntimeInput> {
    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => Some(RuntimeInput::Action(Action::Pointer(
            PointerAction::PrimaryClick {
                column: mouse.column,
                row: mouse.row,
            },
        ))),
        _ => None,
    }
}

pub fn render_runtime_preview(
    frame: &mut Frame<'_>,
    state: &AppState,
    capabilities: TerminalCapabilities,
    endpoint_label: &str,
) {
    let layout_context = LayoutContext {
        overlay: state.overlay.map(|overlay| overlay.kind),
    };
    let render_context = RenderContext {
        capabilities,
        theme: Theme::default_dark(),
        registry: &ACTION_REGISTRY,
        workspace_label: "current",
        endpoint_label,
    };
    match state.route {
        Route::Chat => {
            let layout = ChatLayout::compute(frame.area(), &layout_context);
            render_shell_regions(frame, state, &layout, &render_context);
        }
        Route::WorkView(_) => {
            let layout = WorkLayout::compute(frame.area(), &layout_context);
            render_work_shell_regions(frame, state, &layout, &render_context);
        }
    }
}

async fn run_preview_runtime(
    config: PreviewConfig,
    capabilities: TerminalCapabilities,
) -> Result<RuntimeStats> {
    let backend = CrosstermBackend::new(stdout());
    let terminal = Terminal::new(backend)?;
    let initial_size = terminal.size()?;
    let endpoint_label = safe_endpoint_label(&config.endpoint);
    let renderer = PreviewRuntimeRenderer {
        terminal,
        capabilities,
        endpoint_label,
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
    driver.dispatch_action(Action::Terminal(TerminalAction::RenderProfileChanged {
        theme_id: Theme::default_dark().id().0,
        color_depth: capabilities.color_depth.cache_code(),
    }));
    driver.dispatch_action(Action::Terminal(TerminalAction::Resized {
        width: initial_size.width,
        height: initial_size.height,
    }));

    let stopped = Arc::new(AtomicBool::new(false));
    let terminal_task =
        start_terminal_producer(ingress.clone(), &ACTION_REGISTRY, Arc::clone(&stopped));
    let timer_task = start_timer_producer(ingress, Arc::clone(&stopped));
    let result = driver.run_until_exit().await.map_err(Into::into);
    stopped.store(true, Ordering::Release);
    let _ = terminal_task.await;
    let _ = timer_task.await;
    result
}

fn start_terminal_producer(
    ingress: RuntimeIngress,
    registry: &'static ActionRegistry,
    stopped: Arc<AtomicBool>,
) -> tokio::task::JoinHandle<io::Result<()>> {
    tokio::task::spawn_blocking(move || {
        while !stopped.load(Ordering::Acquire) {
            if !event::poll(PRODUCER_POLL_INTERVAL)? {
                continue;
            }
            let Some(input) = map_terminal_event_with_registry(registry, event::read()?) else {
                continue;
            };
            let is_quit = input == RuntimeInput::Terminal(TerminalAction::QuitRequested);
            let sent = match input {
                RuntimeInput::Terminal(action) => tokio::runtime::Handle::current()
                    .block_on(ingress.send_terminal(action))
                    .map_err(|_| ()),
                RuntimeInput::Action(action) => tokio::runtime::Handle::current()
                    .block_on(ingress.send_action(action))
                    .map_err(|_| ()),
            };
            sent.map_err(|()| io::Error::new(io::ErrorKind::BrokenPipe, "runtime stopped"))?;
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
    endpoint_label: String,
}

impl RuntimeRenderer for PreviewRuntimeRenderer {
    type Error = io::Error;

    fn draw(&mut self, state: &AppState) -> Result<(), Self::Error> {
        self.terminal.draw(|frame| {
            render_runtime_preview(frame, state, self.capabilities, &self.endpoint_label)
        })?;
        Ok(())
    }
}
