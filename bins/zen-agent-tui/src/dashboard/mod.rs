pub mod keys;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DashboardTab {
    Status,
    Tasks,
    Chat,
    Channels,
    Mcp,
    Diagnostics,
}

impl DashboardTab {
    pub const ALL: [DashboardTab; 6] = [
        DashboardTab::Status,
        DashboardTab::Tasks,
        DashboardTab::Chat,
        DashboardTab::Channels,
        DashboardTab::Mcp,
        DashboardTab::Diagnostics,
    ];

    pub fn label(self) -> &'static str {
        match self {
            DashboardTab::Status => "F1 Status",
            DashboardTab::Tasks => "F2 Tasks",
            DashboardTab::Chat => "F3 Chat",
            DashboardTab::Channels => "F4 Channels",
            DashboardTab::Mcp => "F5 MCP",
            DashboardTab::Diagnostics => "F6 Diagnostics",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            DashboardTab::Status => "Status",
            DashboardTab::Tasks => "Tasks",
            DashboardTab::Chat => "Chat",
            DashboardTab::Channels => "Channels",
            DashboardTab::Mcp => "MCP",
            DashboardTab::Diagnostics => "Diagnostics",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DashboardAction {
    None,
    SwitchTab(DashboardTab),
    ToggleHelp,
    CloseHelp,
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DashboardState {
    pub active_tab: DashboardTab,
    pub endpoint: String,
    pub session_id: Option<String>,
    pub help_overlay: bool,
    pub status_line: String,
}

impl DashboardState {
    pub fn new(endpoint: String, active_tab: DashboardTab, session_id: Option<String>) -> Self {
        Self {
            active_tab,
            endpoint,
            session_id,
            help_overlay: false,
            status_line: "F1-F6 switch tabs | ? help | Ctrl+Q quit".to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TabAction {
    None,
    Status(String),
}

pub trait DashboardTabPanel {
    fn tab(&self) -> DashboardTab;
    fn draw_lines(&self, state: &DashboardState) -> Vec<String>;
    fn handle_key(&mut self, _key: crossterm::event::KeyEvent) -> TabAction {
        TabAction::None
    }
    fn on_focus(&mut self) {}
    fn on_blur(&mut self) {}
    fn poll_updates(&mut self) -> TabAction {
        TabAction::None
    }
}

pub struct DashboardPanels {
    panels: Vec<Box<dyn DashboardTabPanel>>,
}

impl DashboardPanels {
    pub fn new(panels: Vec<Box<dyn DashboardTabPanel>>) -> Self {
        Self { panels }
    }

    pub fn static_skeleton() -> Self {
        Self::new(
            DashboardTab::ALL
                .iter()
                .map(|tab| Box::new(StaticTabPanel::new(*tab)) as Box<dyn DashboardTabPanel>)
                .collect(),
        )
    }

    fn panel_mut(&mut self, tab: DashboardTab) -> Option<&mut (dyn DashboardTabPanel + '_)> {
        for panel in &mut self.panels {
            if panel.tab() == tab {
                return Some(panel.as_mut());
            }
        }
        None
    }

    fn panel(&self, tab: DashboardTab) -> Option<&(dyn DashboardTabPanel + '_)> {
        for panel in &self.panels {
            if panel.tab() == tab {
                return Some(panel.as_ref());
            }
        }
        None
    }

    fn draw_active_lines(&self, state: &DashboardState) -> Vec<String> {
        self.panel(state.active_tab)
            .map(|panel| panel.draw_lines(state))
            .unwrap_or_else(|| vec![format!("Active: {}", state.active_tab.title())])
    }
}

#[derive(Debug, Clone, Copy)]
pub struct StaticTabPanel {
    tab: DashboardTab,
}

impl StaticTabPanel {
    pub fn new(tab: DashboardTab) -> Self {
        Self { tab }
    }

    fn milestone(self) -> &'static str {
        match self.tab {
            DashboardTab::Status | DashboardTab::Tasks => "V0.12.1-M2",
            DashboardTab::Chat => "V0.12.1-M3",
            DashboardTab::Channels | DashboardTab::Mcp => "V0.12.1-M4",
            DashboardTab::Diagnostics => "V0.12.1-M5",
        }
    }
}

impl DashboardTabPanel for StaticTabPanel {
    fn tab(&self) -> DashboardTab {
        self.tab
    }

    fn draw_lines(&self, state: &DashboardState) -> Vec<String> {
        let endpoint = redact_dashboard_metadata(&state.endpoint);
        let session = state
            .session_id
            .as_deref()
            .map(redact_dashboard_metadata)
            .unwrap_or_else(|| "no session selected".to_owned());
        vec![
            format!("Active: {}", self.tab.title()),
            format!(
                "{} panel will be implemented in {}",
                self.tab.title(),
                self.milestone()
            ),
            format!("endpoint: {endpoint}"),
            format!("session: {session}"),
        ]
    }
}

pub fn render_dashboard_to_string(state: &DashboardState, width: u16, height: u16) -> String {
    let panels = DashboardPanels::static_skeleton();
    render_dashboard_with_panels_to_string(state, &panels, width, height)
}

pub fn render_dashboard_with_panels_to_string(
    state: &DashboardState,
    panels: &DashboardPanels,
    width: u16,
    height: u16,
) -> String {
    let rule = "-".repeat(width.clamp(1, 120) as usize);
    let mut lines = Vec::new();
    lines.push("Zen Agent Dashboard".to_owned());
    lines.push(
        DashboardTab::ALL
            .iter()
            .map(|tab| {
                if *tab == state.active_tab {
                    format!("[{}]", tab.label())
                } else {
                    tab.label().to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join(" | "),
    );
    lines.push(rule.clone());
    lines.extend(panels.draw_active_lines(state));
    lines.push(rule);
    lines.push(state.status_line.clone());

    if state.help_overlay {
        lines.push("Dashboard Help".to_owned());
        lines.push("F1-F6 switch tabs before tab-local keys".to_owned());
        lines.push("? toggles this help".to_owned());
        lines.push("Esc closes this help".to_owned());
        lines.push("Esc without overlay does not quit Dashboard".to_owned());
        lines.push("Ctrl+Q quits Dashboard".to_owned());
    }

    lines
        .into_iter()
        .take(height.max(1) as usize)
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn handle_dashboard_key(
    state: &mut DashboardState,
    panels: &mut DashboardPanels,
    key: crossterm::event::KeyEvent,
) -> DashboardAction {
    let previous_tab = state.active_tab;
    let action = keys::handle_global_key(state, key);
    match action {
        DashboardAction::SwitchTab(tab) => {
            if previous_tab != tab {
                if let Some(panel) = panels.panel_mut(previous_tab) {
                    panel.on_blur();
                }
                if let Some(panel) = panels.panel_mut(tab) {
                    panel.on_focus();
                }
            }
            action
        }
        DashboardAction::None => {
            if let Some(panel) = panels.panel_mut(state.active_tab) {
                if let TabAction::Status(status) = panel.handle_key(key) {
                    state.status_line = status;
                }
            }
            DashboardAction::None
        }
        DashboardAction::ToggleHelp | DashboardAction::CloseHelp | DashboardAction::Quit => action,
    }
}

fn redact_dashboard_metadata(value: &str) -> String {
    let lower = value.to_ascii_lowercase();
    let sensitive_markers = [
        "tenant_access_token",
        "app_secret",
        "verification_token",
        "encrypt_key",
        "bearer ",
        "access_token",
        "api_key",
        "password",
        "secret",
    ];
    let has_url_credentials = value
        .split_once("://")
        .and_then(|(_, rest)| rest.split('/').next())
        .is_some_and(|authority| authority.contains('@'));

    if has_url_credentials
        || sensitive_markers
            .iter()
            .any(|marker| lower.contains(marker))
    {
        "REDACTED".to_owned()
    } else {
        value.to_owned()
    }
}

pub async fn run_dashboard(
    endpoint: String,
    initial_tab: DashboardTab,
    session_id: Option<String>,
) -> anyhow::Result<()> {
    use crossterm::event::{self, Event};
    use crossterm::{
        execute,
        terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
    };
    use ratatui::{backend::CrosstermBackend, Terminal};
    use std::io::stdout;
    use tokio::time::Duration;

    struct TerminalGuard {
        raw_enabled: bool,
        alternate_entered: bool,
    }

    impl TerminalGuard {
        fn new() -> Self {
            Self {
                raw_enabled: false,
                alternate_entered: false,
            }
        }
    }

    impl Drop for TerminalGuard {
        fn drop(&mut self) {
            if self.alternate_entered {
                let mut stdout = stdout();
                let _ = execute!(stdout, LeaveAlternateScreen);
            }
            if self.raw_enabled {
                let _ = disable_raw_mode();
            }
        }
    }

    let mut state = DashboardState::new(endpoint, initial_tab, session_id);
    let mut panels = DashboardPanels::static_skeleton();
    let mut guard = TerminalGuard::new();

    enable_raw_mode()?;
    guard.raw_enabled = true;
    let mut stdout = stdout();
    execute!(stdout, EnterAlternateScreen)?;
    guard.alternate_entered = true;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let result: anyhow::Result<()> = async {
        loop {
            terminal.draw(|frame| {
                let area = frame.area();
                let rendered = render_dashboard_with_panels_to_string(
                    &state,
                    &panels,
                    area.width,
                    area.height,
                );
                let paragraph = ratatui::widgets::Paragraph::new(rendered)
                    .wrap(ratatui::widgets::Wrap { trim: false });
                frame.render_widget(paragraph, area);
            })?;

            if event::poll(Duration::from_millis(50))? {
                if let Event::Key(key) = event::read()? {
                    match handle_dashboard_key(&mut state, &mut panels, key) {
                        DashboardAction::Quit => break,
                        DashboardAction::None
                        | DashboardAction::SwitchTab(_)
                        | DashboardAction::ToggleHelp
                        | DashboardAction::CloseHelp => {}
                    }
                }
            }
        }
        Ok(())
    }
    .await;

    let leave_result = execute!(terminal.backend_mut(), LeaveAlternateScreen);
    if leave_result.is_ok() {
        guard.alternate_entered = false;
    }
    let raw_result = disable_raw_mode();
    if raw_result.is_ok() {
        guard.raw_enabled = false;
    }

    result?;
    leave_result?;
    raw_result?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum DashboardTabArg {
    Status,
    Tasks,
    Chat,
    Channels,
    Mcp,
    Diagnostics,
}

impl From<DashboardTabArg> for DashboardTab {
    fn from(value: DashboardTabArg) -> Self {
        match value {
            DashboardTabArg::Status => DashboardTab::Status,
            DashboardTabArg::Tasks => DashboardTab::Tasks,
            DashboardTabArg::Chat => DashboardTab::Chat,
            DashboardTabArg::Channels => DashboardTab::Channels,
            DashboardTabArg::Mcp => DashboardTab::Mcp,
            DashboardTabArg::Diagnostics => DashboardTab::Diagnostics,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DashboardView {
    Status,
    Tasks,
    Session,
    Task,
    Chat,
    ChannelReview,
    AggregatedDiagnostics,
    MemoryEvidence,
    McpAuthorization,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchMode {
    Dashboard(DashboardTab),
    Legacy(DashboardView),
}

pub fn resolve_launch_mode(
    view: Option<DashboardView>,
    tab: Option<DashboardTabArg>,
) -> LaunchMode {
    match view {
        Some(view) => LaunchMode::Legacy(view),
        None => LaunchMode::Dashboard(tab.map(Into::into).unwrap_or(DashboardTab::Status)),
    }
}
