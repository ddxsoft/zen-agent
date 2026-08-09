use crossterm::event::{KeyCode, KeyEvent};

use super::{DashboardState, DashboardTab, DashboardTabPanel, TabAction};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticsFilters {
    pub session_id: Option<String>,
    pub goal_id: Option<String>,
    pub channel_adapter_id: Option<String>,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiagnosticsIntent {
    Refresh,
}

#[derive(Debug, Clone)]
pub struct DiagnosticsTab {
    filters: DiagnosticsFilters,
    projected: Vec<zen_agent_presentation::DiagnosticsBlock>,
    refresh_requested: bool,
    pending_intent: Option<DiagnosticsIntent>,
    expanded: bool,
}

impl DiagnosticsTab {
    pub fn new(
        session_id: Option<String>,
        goal_id: Option<String>,
        channel_adapter_id: Option<String>,
        limit: usize,
    ) -> Self {
        Self {
            filters: DiagnosticsFilters {
                session_id,
                goal_id,
                channel_adapter_id,
                limit: limit.max(1),
            },
            projected: Vec::new(),
            refresh_requested: true,
            pending_intent: Some(DiagnosticsIntent::Refresh),
            expanded: false,
        }
    }

    pub fn filters(&self) -> &DiagnosticsFilters {
        &self.filters
    }

    pub fn set_snapshot(&mut self, snapshot: crate::client::AggregatedDiagnosticsSnapshot) {
        let mut session = zen_agent_presentation::ProjectionSession::new("legacy:diagnostics");
        self.projected =
            zen_agent_presentation::project_safe_aggregated_diagnostics(&snapshot, &mut session)
                .blocks
                .into_iter()
                .filter_map(|block| match block {
                    zen_agent_presentation::PresentationBlock::Diagnostics(block) => Some(block),
                    _ => None,
                })
                .collect();
        self.refresh_requested = false;
    }

    pub fn refresh_requested(&self) -> bool {
        self.refresh_requested
    }

    pub fn mark_refresh_attempted(&mut self) {
        self.refresh_requested = false;
    }

    pub fn take_pending_intent(&mut self) -> Option<DiagnosticsIntent> {
        self.pending_intent.take()
    }

    fn request_refresh(&mut self) {
        self.refresh_requested = true;
        self.pending_intent = Some(DiagnosticsIntent::Refresh);
    }

    fn filter_line(&self, state: &DashboardState) -> String {
        let session = self
            .filters
            .session_id
            .as_deref()
            .or(state.session_id.as_deref())
            .unwrap_or("all");
        format!(
            "filters: session={} goal={} channel={} limit={}",
            redact(session),
            redact(self.filters.goal_id.as_deref().unwrap_or("all")),
            redact(self.filters.channel_adapter_id.as_deref().unwrap_or("all")),
            self.filters.limit
        )
    }

    fn projected_lines(&self) -> Vec<String> {
        if self.projected.is_empty() {
            return vec![
                "Diagnostics loading...".to_owned(),
                "Press r to refresh. Memory Evidence: use --view memory-evidence --once."
                    .to_owned(),
            ];
        }
        let mut lines = vec!["Memory Evidence: use --view memory-evidence --once".to_owned()];
        for block in &self.projected {
            lines.extend(block.codes.iter().map(|code| format!("code: {code}")));
            lines.extend(
                block
                    .fields
                    .iter()
                    .map(|field| format!("{}: {}", field.key, field.value)),
            );
        }
        lines
    }
}

impl DashboardTabPanel for DiagnosticsTab {
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn tab(&self) -> DashboardTab {
        DashboardTab::Diagnostics
    }

    fn draw_lines(&self, state: &DashboardState) -> Vec<String> {
        let mut lines = vec![
            "Diagnostics".to_owned(),
            self.filter_line(state),
            "r refresh | Enter expand/collapse | read-only".to_owned(),
        ];
        lines.extend(self.projected_lines());
        lines
    }

    fn handle_key(&mut self, key: KeyEvent) -> TabAction {
        match key.code {
            KeyCode::Char('r') => {
                self.request_refresh();
                TabAction::Status("Diagnostics refresh requested".to_owned())
            }
            KeyCode::Enter => {
                self.expanded = !self.expanded;
                TabAction::Status(if self.expanded {
                    "Diagnostics detail expanded".to_owned()
                } else {
                    "Diagnostics detail collapsed".to_owned()
                })
            }
            _ => TabAction::None,
        }
    }
}

fn redact(value: &str) -> String {
    super::redact_dashboard_metadata(value)
}
