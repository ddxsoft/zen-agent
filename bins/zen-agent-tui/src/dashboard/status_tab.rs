use super::{DashboardState, DashboardTab, DashboardTabPanel, TabAction};
use crate::client::{ControlPlaneStatusSnapshot, SkillCatalogProjectionSnapshot};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct StatusRefreshClock {
    interval: Duration,
    focused: bool,
    last_refresh: Option<Instant>,
    last_attempt: Option<Instant>,
}

impl StatusRefreshClock {
    pub fn new(interval: Duration) -> Self {
        Self {
            interval,
            focused: false,
            last_refresh: None,
            last_attempt: None,
        }
    }

    pub fn is_focused(&self) -> bool {
        self.focused
    }

    pub fn on_focus(&mut self) {
        self.focused = true;
    }

    pub fn on_blur(&mut self) {
        self.focused = false;
    }

    pub fn mark_refreshed(&mut self) {
        let now = Instant::now();
        self.last_refresh = Some(now);
        self.last_attempt = Some(now);
    }

    pub fn mark_attempted(&mut self) {
        self.last_attempt = Some(Instant::now());
    }

    pub fn should_refresh(&self) -> bool {
        if !self.focused {
            return false;
        }
        self.last_attempt
            .or(self.last_refresh)
            .map(|last| last.elapsed() >= self.interval)
            .unwrap_or(true)
    }
}

#[derive(Debug, Clone)]
pub struct StatusTab {
    snapshot: Option<ControlPlaneStatusSnapshot>,
    skill_catalog: Option<SkillCatalogProjectionSnapshot>,
    catalog_error: Option<(String, std::time::Instant)>,
    refresh: StatusRefreshClock,
    refresh_requested: bool,
}

impl StatusTab {
    pub fn new(refresh_interval: Duration) -> Self {
        Self {
            snapshot: None,
            skill_catalog: None,
            catalog_error: None,
            refresh: StatusRefreshClock::new(refresh_interval),
            refresh_requested: false,
        }
    }

    pub fn with_snapshot(snapshot: ControlPlaneStatusSnapshot) -> Self {
        let mut refresh = StatusRefreshClock::new(Duration::from_secs(2));
        refresh.mark_refreshed();
        Self {
            snapshot: Some(snapshot),
            skill_catalog: None,
            catalog_error: None,
            refresh,
            refresh_requested: false,
        }
    }

    pub fn set_snapshot(&mut self, snapshot: ControlPlaneStatusSnapshot) {
        self.snapshot = Some(snapshot);
        self.refresh.mark_refreshed();
        self.refresh_requested = false;
    }

    pub fn set_skill_catalog(&mut self, catalog: SkillCatalogProjectionSnapshot) {
        self.skill_catalog = Some(catalog);
        self.catalog_error = None;
    }

    pub fn set_catalog_error(&mut self, message: String) {
        self.catalog_error = Some((message, std::time::Instant::now()));
    }

    pub fn refresh_requested(&self) -> bool {
        self.refresh_requested || self.refresh.should_refresh()
    }

    pub fn mark_refresh_attempted(&mut self) {
        self.refresh.mark_attempted();
        self.refresh_requested = false;
    }
}

impl DashboardTabPanel for StatusTab {
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn tab(&self) -> DashboardTab {
        DashboardTab::Status
    }

    fn draw_lines(&self, _state: &DashboardState) -> Vec<String> {
        render_status_tab_lines(
            self.snapshot.as_ref(),
            self.skill_catalog.as_ref(),
            self.refresh.is_focused(),
            self.catalog_error.as_ref(),
        )
    }

    fn handle_key(&mut self, key: KeyEvent) -> TabAction {
        if key.kind == KeyEventKind::Press && matches!(key.code, KeyCode::Char('r')) {
            self.refresh_requested = true;
            return TabAction::Status("Status refresh requested".to_owned());
        }
        TabAction::None
    }

    fn on_focus(&mut self) {
        self.refresh.on_focus();
    }

    fn on_blur(&mut self) {
        self.refresh.on_blur();
    }
}

pub fn render_status_tab_lines(
    snapshot: Option<&ControlPlaneStatusSnapshot>,
    skill_catalog: Option<&SkillCatalogProjectionSnapshot>,
    focused: bool,
    catalog_error: Option<&(String, std::time::Instant)>,
) -> Vec<String> {
    let mut lines = vec![
        "Active: Status".to_owned(),
        format!(
            "refresh: {} | r: refresh",
            if focused { "focused" } else { "paused" }
        ),
    ];

    if let Some(snapshot) = snapshot {
        let mut projection_session =
            zen_agent_presentation::ProjectionSession::new("tui:status-tab");
        let document =
            zen_agent_presentation::project_control_plane_status(snapshot, &mut projection_session);
        lines.extend(
            crate::presentation::status_tab_lines(&document)
                .expect("status projector must emit a status block"),
        );
    } else {
        lines.push("status snapshot has not been loaded".to_owned());
    }

    lines.push("Unified Skills".to_owned());
    if let Some(catalog) = skill_catalog {
        let mut projection_session =
            zen_agent_presentation::ProjectionSession::new("tui:status-tab:skill-catalog");
        let document =
            zen_agent_presentation::project_skill_catalog_status(catalog, &mut projection_session);
        let mut projected = crate::presentation::status_blocks_lines(&document);
        if projected
            .first()
            .is_some_and(|line| line == "Unified Skills")
        {
            projected.remove(0);
        }
        lines.extend(projected);
    } else if catalog_error.is_some() {
        lines.push("skill catalog error: operator_fetch_failed".to_owned());
    } else {
        lines.push("skill catalog has not been loaded".to_owned());
    }
    lines
}
