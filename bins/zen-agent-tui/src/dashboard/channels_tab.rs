use super::{DashboardState, DashboardTab, DashboardTabPanel, TabAction};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use std::time::{Duration, Instant};

const OPERATOR_ID: &str = "tui-dashboard";
const APPROVE_REASON: &str = "approved from tui dashboard";
const REJECT_REASON: &str = "rejected from tui dashboard";
const RESET_REASON: &str = "reset from tui dashboard";
const CHANNEL_RETRY_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelReviewSnapshot {
    pub bindings: crate::client::ChannelBindingsSnapshot,
    pub decisions: Vec<crate::client::ChannelBindingDecisionSnapshot>,
    pub diagnostics: Vec<crate::client::ChannelIngressDiagnosticSnapshot>,
    pub pairings: Vec<crate::client::ChannelPairingChallengeSnapshot>,
    pub traces: Vec<crate::client::ChannelTraceListItemSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelReviewRow {
    pub adapter_id: String,
    pub external_user_id: Option<String>,
    pub external_thread_id: Option<String>,
    pub workspace_id: Option<String>,
    pub session_id: Option<String>,
    pub state: String,
    pub identity_binding_id: Option<String>,
    pub thread_binding_id: Option<String>,
    pub latest_decision_kind: Option<String>,
}

impl ChannelReviewRow {
    pub fn can_review(&self) -> bool {
        !self.adapter_id.is_empty()
            && self
                .external_user_id
                .as_deref()
                .is_some_and(|value| !value.is_empty())
            && self
                .external_thread_id
                .as_deref()
                .is_some_and(|value| !value.is_empty())
            && self
                .workspace_id
                .as_deref()
                .is_some_and(|value| !value.is_empty())
    }

    fn reset_binding(&self) -> Option<(&'static str, &str)> {
        if self.external_user_id.is_some() {
            self.identity_binding_id
                .as_deref()
                .filter(|id| !id.is_empty())
                .map(|id| ("identity", id))
        } else {
            self.thread_binding_id
                .as_deref()
                .filter(|id| !id.is_empty())
                .map(|id| ("thread", id))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChannelIntent {
    Approve {
        adapter_id: String,
        external_user_id: String,
        external_thread_id: String,
        workspace_id: String,
        session_id: Option<String>,
        reason: String,
        operator_id: String,
    },
    Reject {
        adapter_id: String,
        external_user_id: String,
        external_thread_id: String,
        workspace_id: String,
        reason: String,
        operator_id: String,
    },
    Reset {
        binding_kind: String,
        binding_id: String,
        reason: String,
        operator_id: String,
    },
    Refresh,
}

impl ChannelIntent {
    pub fn adapter_id(&self) -> &str {
        match self {
            ChannelIntent::Approve { adapter_id, .. }
            | ChannelIntent::Reject { adapter_id, .. } => adapter_id,
            ChannelIntent::Reset { .. } | ChannelIntent::Refresh => "",
        }
    }

    pub fn external_user_id(&self) -> Option<&str> {
        match self {
            ChannelIntent::Approve {
                external_user_id, ..
            }
            | ChannelIntent::Reject {
                external_user_id, ..
            } => Some(external_user_id),
            ChannelIntent::Reset { .. } | ChannelIntent::Refresh => None,
        }
    }

    pub fn external_thread_id(&self) -> Option<&str> {
        match self {
            ChannelIntent::Approve {
                external_thread_id, ..
            }
            | ChannelIntent::Reject {
                external_thread_id, ..
            } => Some(external_thread_id),
            ChannelIntent::Reset { .. } | ChannelIntent::Refresh => None,
        }
    }

    pub fn workspace_id(&self) -> Option<&str> {
        match self {
            ChannelIntent::Approve { workspace_id, .. }
            | ChannelIntent::Reject { workspace_id, .. } => Some(workspace_id),
            ChannelIntent::Reset { .. } | ChannelIntent::Refresh => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ChannelsTab {
    snapshot: Option<ChannelReviewSnapshot>,
    rows: Vec<ChannelReviewRow>,
    selected_index: usize,
    detail_open: bool,
    focused: bool,
    snapshot_loaded: bool,
    last_refresh_attempt: Option<Instant>,
    filter_mode: bool,
    filter: String,
    confirm: Option<ConfirmAction>,
    pending_intent: Option<ChannelIntent>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConfirmAction {
    Approve,
    Reject,
    Reset,
}

impl ChannelsTab {
    pub fn new() -> Self {
        Self {
            snapshot: None,
            rows: Vec::new(),
            selected_index: 0,
            detail_open: false,
            focused: false,
            snapshot_loaded: false,
            last_refresh_attempt: None,
            filter_mode: false,
            filter: String::new(),
            confirm: None,
            pending_intent: None,
        }
    }

    pub fn set_snapshot(&mut self, snapshot: ChannelReviewSnapshot) {
        self.rows = compose_channel_review_rows(
            &snapshot.bindings,
            &snapshot.decisions,
            &snapshot.diagnostics,
        );
        self.snapshot = Some(snapshot);
        self.snapshot_loaded = true;
        self.last_refresh_attempt = None;
        self.selected_index = self
            .selected_index
            .min(self.filtered_indexes().len().saturating_sub(1));
    }

    pub fn take_pending_intent(&mut self) -> Option<ChannelIntent> {
        self.pending_intent.take()
    }

    pub fn refresh_requested(&self) -> bool {
        self.focused
            && !self.snapshot_loaded
            && self
                .last_refresh_attempt
                .map(|attempt| attempt.elapsed() >= CHANNEL_RETRY_INTERVAL)
                .unwrap_or(true)
    }

    pub fn mark_refresh_attempted(&mut self) {
        self.last_refresh_attempt = Some(Instant::now());
    }

    #[doc(hidden)]
    pub fn set_pending_intent_for_test(&mut self, intent: ChannelIntent) {
        self.pending_intent = Some(intent);
    }

    fn selected_row(&self) -> Option<&ChannelReviewRow> {
        self.filtered_indexes()
            .get(self.selected_index)
            .and_then(|index| self.rows.get(*index))
    }

    fn filtered_indexes(&self) -> Vec<usize> {
        let filter = self.filter.to_ascii_lowercase();
        self.rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                if filter.is_empty() || row_matches_filter(row, &filter) {
                    Some(index)
                } else {
                    None
                }
            })
            .collect()
    }

    fn move_selection(&mut self, delta: isize) -> TabAction {
        let count = self.filtered_indexes().len();
        if count == 0 {
            self.selected_index = 0;
            return TabAction::Status("no channel rows".to_owned());
        }
        let next =
            (self.selected_index as isize + delta).clamp(0, count.saturating_sub(1) as isize);
        self.selected_index = next as usize;
        let label = self
            .selected_row()
            .and_then(|row| row.external_user_id.as_deref())
            .or_else(|| {
                self.selected_row()
                    .and_then(|row| row.external_thread_id.as_deref())
            })
            .unwrap_or("channel row");
        TabAction::Status(format!(
            "selected channel {}",
            super::redact_dashboard_metadata(label)
        ))
    }

    fn confirm_review(&mut self, action: ConfirmAction) -> TabAction {
        let Some(row) = self.selected_row() else {
            return TabAction::Status("no channel row selected".to_owned());
        };
        if !row.can_review() {
            return TabAction::Status(
                "channel review unavailable without diagnostic user/thread pair".to_owned(),
            );
        }
        self.confirm = Some(action);
        match action {
            ConfirmAction::Approve => {
                TabAction::Status("confirm approve channel binding".to_owned())
            }
            ConfirmAction::Reject => TabAction::Status("confirm reject channel binding".to_owned()),
            ConfirmAction::Reset => TabAction::Status("confirm reset channel binding".to_owned()),
        }
    }

    fn queue_confirmed_review(&mut self, action: ConfirmAction) -> TabAction {
        if action == ConfirmAction::Reset {
            return self.queue_confirmed_reset();
        }
        let Some(row) = self.selected_row().cloned() else {
            self.confirm = None;
            return TabAction::Status("no channel row selected".to_owned());
        };
        if !row.can_review() {
            self.confirm = None;
            return TabAction::Status(
                "channel review unavailable without diagnostic user/thread pair".to_owned(),
            );
        }

        let adapter_id = row.adapter_id;
        let external_user_id = row.external_user_id.unwrap_or_default();
        let external_thread_id = row.external_thread_id.unwrap_or_default();
        let workspace_id = row.workspace_id.unwrap_or_default();
        self.pending_intent = Some(match action {
            ConfirmAction::Approve => ChannelIntent::Approve {
                adapter_id,
                external_user_id,
                external_thread_id,
                workspace_id,
                session_id: row.session_id,
                reason: APPROVE_REASON.to_owned(),
                operator_id: OPERATOR_ID.to_owned(),
            },
            ConfirmAction::Reject => ChannelIntent::Reject {
                adapter_id,
                external_user_id,
                external_thread_id,
                workspace_id,
                reason: REJECT_REASON.to_owned(),
                operator_id: OPERATOR_ID.to_owned(),
            },
            ConfirmAction::Reset => return self.queue_confirmed_reset(),
        });
        self.confirm = None;
        match action {
            ConfirmAction::Approve => TabAction::Status("queued channel approve".to_owned()),
            ConfirmAction::Reject => TabAction::Status("queued channel reject".to_owned()),
            ConfirmAction::Reset => self.queue_confirmed_reset(),
        }
    }

    fn confirm_reset(&mut self) -> TabAction {
        let Some(row) = self.selected_row() else {
            return TabAction::Status("no channel row selected".to_owned());
        };
        if row.reset_binding().is_none() {
            return TabAction::Status("channel reset unavailable for selected row".to_owned());
        };
        self.confirm = Some(ConfirmAction::Reset);
        TabAction::Status("confirm reset channel binding".to_owned())
    }

    fn queue_confirmed_reset(&mut self) -> TabAction {
        let Some(row) = self.selected_row() else {
            self.confirm = None;
            return TabAction::Status("no channel row selected".to_owned());
        };
        let Some((binding_kind, binding_id)) = row.reset_binding() else {
            self.confirm = None;
            return TabAction::Status("channel reset unavailable for selected row".to_owned());
        };
        self.pending_intent = Some(ChannelIntent::Reset {
            binding_kind: binding_kind.to_owned(),
            binding_id: binding_id.to_owned(),
            reason: RESET_REASON.to_owned(),
            operator_id: OPERATOR_ID.to_owned(),
        });
        self.confirm = None;
        TabAction::Status("queued channel reset".to_owned())
    }
}

impl Default for ChannelsTab {
    fn default() -> Self {
        Self::new()
    }
}

impl DashboardTabPanel for ChannelsTab {
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn tab(&self) -> DashboardTab {
        DashboardTab::Channels
    }

    fn draw_lines(&self, _state: &DashboardState) -> Vec<String> {
        render_channel_tab_lines(
            &self.rows,
            &self.filtered_indexes(),
            self.selected_index,
            self.detail_open,
            self.focused,
            &self.filter,
            self.filter_mode,
            self.snapshot
                .as_ref()
                .map(|value| value.pairings.len())
                .unwrap_or(0),
            self.snapshot
                .as_ref()
                .map(|value| value.traces.len())
                .unwrap_or(0),
        )
    }

    fn handle_key(&mut self, key: KeyEvent) -> TabAction {
        if key.kind != KeyEventKind::Press {
            return TabAction::None;
        }
        if self.filter_mode {
            match key.code {
                KeyCode::Esc | KeyCode::Enter => {
                    self.filter_mode = false;
                    return TabAction::Status("channel filter applied".to_owned());
                }
                KeyCode::Backspace => {
                    self.filter.pop();
                    self.selected_index = 0;
                    return TabAction::Status("channel filter changed".to_owned());
                }
                KeyCode::Char(value) => {
                    self.filter.push(value);
                    self.selected_index = 0;
                    return TabAction::Status("channel filter changed".to_owned());
                }
                _ => return TabAction::None,
            }
        }

        if let Some(action) = self.confirm {
            return match key.code {
                KeyCode::Enter => match action {
                    ConfirmAction::Approve | ConfirmAction::Reject => {
                        self.queue_confirmed_review(action)
                    }
                    ConfirmAction::Reset => self.queue_confirmed_reset(),
                },
                KeyCode::Esc => {
                    self.confirm = None;
                    TabAction::Status("channel review confirmation canceled".to_owned())
                }
                _ => TabAction::Status("press Enter to confirm or Esc to cancel".to_owned()),
            };
        }

        match key.code {
            KeyCode::Up => self.move_selection(-1),
            KeyCode::Down => self.move_selection(1),
            KeyCode::Enter => {
                self.detail_open = true;
                TabAction::Status("opened channel detail".to_owned())
            }
            KeyCode::Esc if self.detail_open => {
                self.detail_open = false;
                TabAction::Status("closed channel detail".to_owned())
            }
            KeyCode::Char('/') => {
                self.filter_mode = true;
                TabAction::Status("channel filter mode".to_owned())
            }
            KeyCode::Char('a') => self.confirm_review(ConfirmAction::Approve),
            KeyCode::Char('r') => self.confirm_review(ConfirmAction::Reject),
            KeyCode::Char('R') => self.confirm_reset(),
            _ => TabAction::None,
        }
    }

    fn on_focus(&mut self) {
        self.focused = true;
    }

    fn on_blur(&mut self) {
        self.focused = false;
        self.confirm = None;
        self.filter_mode = false;
    }
}

pub fn compose_channel_review_rows(
    bindings: &crate::client::ChannelBindingsSnapshot,
    decisions: &[crate::client::ChannelBindingDecisionSnapshot],
    diagnostics: &[crate::client::ChannelIngressDiagnosticSnapshot],
) -> Vec<ChannelReviewRow> {
    let mut rows = Vec::new();

    for identity in &bindings.identity_bindings {
        let paired_diagnostic = diagnostics.iter().rev().find(|diagnostic| {
            diagnostic.adapter_id == identity.adapter_id
                && diagnostic.external_user_id == identity.external_user_id
                && !diagnostic.external_thread_id.is_empty()
        });
        let paired_thread = paired_diagnostic.and_then(|diagnostic| {
            bindings.thread_bindings.iter().find(|thread| {
                thread.adapter_id == identity.adapter_id
                    && thread.external_thread_id == diagnostic.external_thread_id
            })
        });
        let external_thread_id =
            paired_diagnostic.map(|diagnostic| diagnostic.external_thread_id.clone());
        let latest_decision_kind = external_thread_id.as_deref().and_then(|thread_id| {
            decisions
                .iter()
                .rev()
                .find(|decision| {
                    decision.adapter_id == identity.adapter_id
                        && decision.external_user_id == identity.external_user_id
                        && decision.external_thread_id == thread_id
                })
                .map(|decision| decision.decision_kind.clone())
        });

        rows.push(ChannelReviewRow {
            adapter_id: identity.adapter_id.clone(),
            external_user_id: Some(identity.external_user_id.clone())
                .filter(|value| !value.is_empty()),
            external_thread_id,
            workspace_id: Some(identity.workspace_id.clone()).filter(|value| !value.is_empty()),
            session_id: paired_thread
                .map(|thread| thread.session_id.clone())
                .filter(|value| !value.is_empty()),
            state: identity.state.clone(),
            identity_binding_id: Some(identity.identity_binding_id.clone())
                .filter(|value| !value.is_empty()),
            thread_binding_id: paired_thread
                .map(|thread| thread.thread_binding_id.clone())
                .filter(|value| !value.is_empty()),
            latest_decision_kind,
        });
    }

    for thread in &bindings.thread_bindings {
        let already_paired = rows.iter().any(|row| {
            row.adapter_id == thread.adapter_id
                && row.external_thread_id.as_deref() == Some(thread.external_thread_id.as_str())
        });
        if !already_paired {
            rows.push(ChannelReviewRow {
                adapter_id: thread.adapter_id.clone(),
                external_user_id: None,
                external_thread_id: Some(thread.external_thread_id.clone())
                    .filter(|value| !value.is_empty()),
                workspace_id: None,
                session_id: Some(thread.session_id.clone()).filter(|value| !value.is_empty()),
                state: thread.state.clone(),
                identity_binding_id: None,
                thread_binding_id: Some(thread.thread_binding_id.clone())
                    .filter(|value| !value.is_empty()),
                latest_decision_kind: None,
            });
        }
    }

    rows
}

pub fn render_channel_tab_lines(
    rows: &[ChannelReviewRow],
    filtered_indexes: &[usize],
    selected_index: usize,
    detail_open: bool,
    focused: bool,
    filter: &str,
    filter_mode: bool,
    pairing_count: usize,
    trace_count: usize,
) -> Vec<String> {
    let mut lines = vec![
        "Active: Channels".to_owned(),
        format!("watch: {}", if focused { "focused" } else { "paused" }),
        format!(
            "pairings={} traces={} (service-owned summaries)",
            pairing_count, trace_count
        ),
        "keys: Up/Down select | Enter detail | a approve | r reject | R reset | / filter"
            .to_owned(),
        format!(
            "filter{}: {}",
            if filter_mode { "*" } else { "" },
            redact(filter)
        ),
    ];

    if rows.is_empty() {
        lines.push("no channel bindings reported by service".to_owned());
        return lines;
    }
    if filtered_indexes.is_empty() {
        lines.push("no channel bindings match filter".to_owned());
        return lines;
    }

    for (visible_index, row_index) in filtered_indexes.iter().enumerate().take(12) {
        let row = &rows[*row_index];
        let marker = if visible_index == selected_index {
            ">"
        } else {
            " "
        };
        lines.push(format!(
            "{marker} {} user={} thread={} workspace={} state={} decision={}",
            redact(&row.adapter_id),
            redact(row.external_user_id.as_deref().unwrap_or("")),
            redact(row.external_thread_id.as_deref().unwrap_or("")),
            redact(row.workspace_id.as_deref().unwrap_or("")),
            redact(&row.state),
            redact(row.latest_decision_kind.as_deref().unwrap_or(""))
        ));
    }

    if detail_open {
        if let Some(row) = filtered_indexes
            .get(selected_index)
            .and_then(|index| rows.get(*index))
        {
            lines.push("Channel Detail".to_owned());
            lines.push(format!("adapter_id: {}", redact(&row.adapter_id)));
            lines.push(format!(
                "external_user_id: {}",
                redact(row.external_user_id.as_deref().unwrap_or(""))
            ));
            lines.push(format!(
                "external_thread_id: {}",
                redact(row.external_thread_id.as_deref().unwrap_or(""))
            ));
            lines.push(format!(
                "workspace_id: {}",
                redact(row.workspace_id.as_deref().unwrap_or(""))
            ));
            lines.push(format!(
                "session_id: {}",
                redact(row.session_id.as_deref().unwrap_or(""))
            ));
            lines.push(format!(
                "review_ready: {}",
                if row.can_review() { "true" } else { "false" }
            ));
        }
    }

    lines
}

fn row_matches_filter(row: &ChannelReviewRow, filter: &str) -> bool {
    [
        Some(row.adapter_id.as_str()),
        row.external_user_id.as_deref(),
        row.external_thread_id.as_deref(),
        row.workspace_id.as_deref(),
        row.session_id.as_deref(),
        Some(row.state.as_str()),
        row.latest_decision_kind.as_deref(),
    ]
    .into_iter()
    .flatten()
    .any(|value| value.to_ascii_lowercase().contains(filter))
}

fn redact(value: &str) -> String {
    super::redact_dashboard_metadata(value)
}
