use crate::client::SessionListItemSnapshot;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionSidebarState {
    visible: bool,
    items: Vec<SessionListItemSnapshot>,
    selected_index: usize,
    confirming_switch_session_id: Option<String>,
}

impl SessionSidebarState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn open(&mut self) {
        self.visible = true;
    }

    pub fn close(&mut self) {
        self.visible = false;
        self.confirming_switch_session_id = None;
    }

    pub fn toggle(&mut self) {
        if self.visible {
            self.close();
        } else {
            self.open();
        }
    }

    pub fn apply_items(&mut self, items: Vec<SessionListItemSnapshot>) {
        self.items = items;
        if self.items.is_empty() {
            self.selected_index = 0;
        } else {
            self.selected_index = self.selected_index.min(self.items.len() - 1);
        }
    }

    pub fn selected_session_id(&self) -> Option<&str> {
        self.items
            .get(self.selected_index)
            .map(|item| item.session_id.as_str())
    }

    pub fn move_selection(&mut self, delta: isize) {
        if self.items.is_empty() {
            self.selected_index = 0;
            return;
        }
        let max = self.items.len() - 1;
        self.selected_index = self.selected_index.saturating_add_signed(delta).min(max);
        self.confirming_switch_session_id = None;
    }

    pub fn request_confirm_switch(&mut self, session_id: String) {
        self.confirming_switch_session_id = Some(session_id);
    }

    pub fn confirming_switch_to(&self) -> Option<&str> {
        self.confirming_switch_session_id.as_deref()
    }
}

pub fn render_session_sidebar_lines(sidebar: &SessionSidebarState) -> Vec<String> {
    let mut lines = vec![
        "Session Sidebar".to_owned(),
        "keys: Up/Down select | Enter switch | n new | Esc close".to_owned(),
    ];
    if let Some(session_id) = sidebar.confirming_switch_to() {
        lines.push(format!(
            "confirm switch to {}: Enter confirm | Esc cancel",
            redact_sidebar_value(session_id)
        ));
    }
    if sidebar.items.is_empty() {
        lines.push("no sessions returned by service".to_owned());
        return lines;
    }
    for (idx, item) in sidebar.items.iter().enumerate().take(12) {
        let marker = if idx == sidebar.selected_index {
            ">"
        } else {
            " "
        };
        lines.push(format!(
            "{marker} {} {} events={} at={} {}",
            redact_sidebar_value(&item.session_id),
            redact_sidebar_value(&item.lifecycle_state),
            item.runtime_event_count,
            redact_sidebar_value(&item.last_activity_at),
            redact_sidebar_value(&item.title_summary)
        ));
    }
    lines.push("n new".to_owned());
    lines
}

fn redact_sidebar_value(value: &str) -> String {
    super::redact_dashboard_metadata(value)
}
