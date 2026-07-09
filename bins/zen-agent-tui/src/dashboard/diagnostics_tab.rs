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
    snapshot: Option<crate::client::AggregatedDiagnosticsSnapshot>,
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
            snapshot: None,
            refresh_requested: true,
            pending_intent: Some(DiagnosticsIntent::Refresh),
            expanded: false,
        }
    }

    pub fn filters(&self) -> &DiagnosticsFilters {
        &self.filters
    }

    pub fn set_snapshot(&mut self, snapshot: crate::client::AggregatedDiagnosticsSnapshot) {
        self.snapshot = Some(snapshot);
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

    fn snapshot_lines(&self) -> Vec<String> {
        let Some(snapshot) = &self.snapshot else {
            return vec![
                "Diagnostics loading...".to_owned(),
                "Press r to refresh. Memory Evidence: use --view memory-evidence --once."
                    .to_owned(),
            ];
        };
        let degraded = if snapshot.degraded_sections.is_empty() {
            "none".to_owned()
        } else {
            snapshot.degraded_sections.join(",")
        };
        let mut lines = vec![
            format!("scope={}", redact(&snapshot.scope_kind)),
            format!(
                "active_goal={} latest_task={}",
                redact(snapshot.active_goal_id.as_deref().unwrap_or("none")),
                redact(snapshot.latest_task_id.as_deref().unwrap_or("none"))
            ),
            format!(
                "channel={} thread={} message={} delivery={}",
                redact(
                    snapshot
                        .latest_channel_adapter_id
                        .as_deref()
                        .unwrap_or("none")
                ),
                redact(
                    snapshot
                        .latest_channel_thread_id
                        .as_deref()
                        .unwrap_or("none")
                ),
                redact(
                    snapshot
                        .latest_channel_message_id
                        .as_deref()
                        .unwrap_or("none")
                ),
                redact(
                    snapshot
                        .latest_channel_delivery_state
                        .as_deref()
                        .unwrap_or("none")
                )
            ),
            format!(
                "follow_ups={} ready={} triggers={} memory_links={}",
                snapshot.follow_up_count,
                snapshot.ready_follow_up_count,
                snapshot.watch_trigger_count,
                snapshot.goal_memory_link_count
            ),
            format!(
                "memory_evidence={} pending={} latest={} lifecycle={}",
                snapshot.memory_evidence_chunk_count,
                snapshot.memory_evidence_pending_review_count,
                redact(
                    snapshot
                        .latest_memory_evidence_chunk_id
                        .as_deref()
                        .unwrap_or("none")
                ),
                redact(
                    snapshot
                        .latest_memory_evidence_lifecycle_state
                        .as_deref()
                        .unwrap_or("none")
                )
            ),
            format!(
                "learning_intents={} pending={} latest={}/{}",
                snapshot.learning_intent_count,
                snapshot.pending_learning_intent_count,
                redact(
                    snapshot
                        .latest_learning_intent_kind
                        .as_deref()
                        .unwrap_or("none")
                ),
                redact(
                    snapshot
                        .latest_learning_intent_state
                        .as_deref()
                        .unwrap_or("none")
                )
            ),
            format!(
                "tools={} visible={} conflicts={} toolsets={}",
                snapshot.tool_registered_count,
                snapshot.tool_visible_count,
                snapshot.tool_conflict_count,
                redact(&snapshot.toolsets.join(","))
            ),
            format!(
                "schedule_intents={} pending={} recurring={} due={}",
                snapshot.schedule_intent_count,
                snapshot.pending_schedule_intent_count,
                snapshot.recurring_trigger_count,
                snapshot.due_recurring_trigger_count
            ),
            format!(
                "scheduled_automation={} latest={} state={}",
                snapshot.scheduled_automation_run_count,
                redact(
                    snapshot
                        .latest_scheduled_automation_run_id
                        .as_deref()
                        .unwrap_or("none")
                ),
                redact(
                    snapshot
                        .latest_scheduled_automation_state
                        .as_deref()
                        .unwrap_or("none")
                )
            ),
            format!("degraded={degraded}"),
            "Memory Evidence: use --view memory-evidence --once".to_owned(),
        ];
        if self.expanded {
            lines.extend(snapshot.goal_memory_links.iter().map(|link| {
                format!(
                    "memory_link {} {} {}",
                    redact(&link.kind),
                    redact(&link.source_id),
                    redact(&link.source_description)
                )
            }));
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
        lines.extend(self.snapshot_lines());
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
