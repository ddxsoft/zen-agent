use super::{DashboardState, DashboardTab, DashboardTabPanel, TabAction};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use std::time::{Duration, Instant};

const MCP_RETRY_INTERVAL: Duration = Duration::from_secs(2);
const ENABLE_REASON: &str = "enabled from tui dashboard";
const DISABLE_REASON: &str = "disabled from tui dashboard";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpIntent {
    Refresh,
    InspectAuthorization {
        server_id: String,
    },
    SetEnabled {
        server_id: String,
        enabled: bool,
        reason: String,
    },
}

#[derive(Debug, Clone)]
pub struct McpTab {
    servers: Vec<crate::client::McpServerOperatorSnapshot>,
    selected_index: usize,
    detail_open: bool,
    authorization: Option<crate::client::McpAuthorizationSnapshot>,
    loaded: bool,
    focused: bool,
    last_refresh_attempt: Option<Instant>,
    pending_intent: Option<McpIntent>,
}

impl McpTab {
    pub fn new() -> Self {
        Self {
            servers: Vec::new(),
            selected_index: 0,
            detail_open: false,
            authorization: None,
            loaded: false,
            focused: false,
            last_refresh_attempt: None,
            pending_intent: None,
        }
    }

    pub fn set_servers(&mut self, servers: Vec<crate::client::McpServerOperatorSnapshot>) {
        self.servers = servers;
        self.selected_index = self
            .selected_index
            .min(self.servers.len().saturating_sub(1));
        self.loaded = true;
        self.last_refresh_attempt = None;
    }

    pub fn set_authorization_status(
        &mut self,
        authorization: Option<crate::client::McpAuthorizationSnapshot>,
    ) {
        self.authorization = authorization;
    }

    pub fn take_pending_intent(&mut self) -> Option<McpIntent> {
        self.pending_intent.take()
    }

    pub fn refresh_requested(&self) -> bool {
        self.focused
            && !self.loaded
            && self
                .last_refresh_attempt
                .map(|attempt| attempt.elapsed() >= MCP_RETRY_INTERVAL)
                .unwrap_or(true)
    }

    pub fn mark_refresh_attempted(&mut self) {
        self.last_refresh_attempt = Some(Instant::now());
    }

    #[doc(hidden)]
    pub fn set_pending_intent_for_test(&mut self, intent: McpIntent) {
        self.pending_intent = Some(intent);
    }

    fn selected_server(&self) -> Option<&crate::client::McpServerOperatorSnapshot> {
        self.servers.get(self.selected_index)
    }

    fn move_selection(&mut self, delta: isize) -> TabAction {
        if self.servers.is_empty() {
            self.selected_index = 0;
            return TabAction::Status("no MCP servers".to_owned());
        }
        let next = (self.selected_index as isize + delta)
            .clamp(0, self.servers.len().saturating_sub(1) as isize);
        self.selected_index = next as usize;
        let server_id = self
            .selected_server()
            .map(|server| server.server_id.as_str())
            .unwrap_or("MCP server");
        TabAction::Status(format!("selected MCP server {}", redact(server_id)))
    }

    fn queue_set_enabled(&mut self, enabled: bool) -> TabAction {
        let Some(server) = self.selected_server() else {
            return TabAction::Status("no MCP server selected".to_owned());
        };
        let server_id = server.server_id.clone();
        self.pending_intent = Some(McpIntent::SetEnabled {
            server_id: server_id.clone(),
            enabled,
            reason: if enabled {
                ENABLE_REASON.to_owned()
            } else {
                DISABLE_REASON.to_owned()
            },
        });
        TabAction::Status(format!(
            "queued {} MCP server {}",
            if enabled { "enable" } else { "disable" },
            redact(&server_id)
        ))
    }
}

impl Default for McpTab {
    fn default() -> Self {
        Self::new()
    }
}

impl DashboardTabPanel for McpTab {
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn tab(&self) -> DashboardTab {
        DashboardTab::Mcp
    }

    fn draw_lines(&self, _state: &DashboardState) -> Vec<String> {
        projected_mcp_lines(self, self.focused)
    }

    fn handle_key(&mut self, key: KeyEvent) -> TabAction {
        if key.kind != KeyEventKind::Press {
            return TabAction::None;
        }
        match key.code {
            KeyCode::Up => self.move_selection(-1),
            KeyCode::Down => self.move_selection(1),
            KeyCode::Char('r') => {
                self.pending_intent = Some(McpIntent::Refresh);
                TabAction::Status("queued MCP refresh".to_owned())
            }
            KeyCode::Char('e') => self.queue_set_enabled(true),
            KeyCode::Char('d') => self.queue_set_enabled(false),
            KeyCode::Enter => {
                let Some(server) = self.selected_server() else {
                    return TabAction::Status("no MCP server selected".to_owned());
                };
                let server_id = server.server_id.clone();
                self.detail_open = true;
                self.pending_intent = Some(McpIntent::InspectAuthorization {
                    server_id: server_id.clone(),
                });
                TabAction::Status(format!(
                    "requested MCP authorization {}",
                    redact(&server_id)
                ))
            }
            KeyCode::Esc if self.detail_open => {
                self.detail_open = false;
                TabAction::Status("closed MCP detail".to_owned())
            }
            _ => TabAction::None,
        }
    }

    fn on_focus(&mut self) {
        self.focused = true;
    }

    fn on_blur(&mut self) {
        self.focused = false;
    }
}

pub fn projected_mcp_lines(tab: &McpTab, focused: bool) -> Vec<String> {
    let mut lines = vec![
        "Active: MCP".to_owned(),
        format!("watch: {}", if focused { "focused" } else { "paused" }),
        "keys: Up/Down select | Enter auth detail | e enable | d disable | r refresh".to_owned(),
    ];

    if tab.servers.is_empty() {
        lines.push("no MCP servers reported by service".to_owned());
        return lines;
    }

    let authorizations = tab
        .authorization
        .as_ref()
        .map(std::slice::from_ref)
        .unwrap_or(&[]);
    let mut projection = zen_agent_presentation::ProjectionSession::new("legacy:operator:mcp");
    let document =
        zen_agent_presentation::project_operator_mcp(&tab.servers, authorizations, &mut projection);
    for (index, block) in document.blocks.into_iter().enumerate().take(12) {
        let zen_agent_presentation::PresentationBlock::Status(block) = block else {
            continue;
        };
        let marker = if index == tab.selected_index {
            ">"
        } else {
            " "
        };
        lines.push(format!(
            "{marker} {} enabled={} transport={} runtime={} auth={} marker={}",
            redact(&block.summary),
            block.state == "enabled",
            block
                .fields
                .iter()
                .find(|field| field.key == "transport")
                .map(|field| field.value.as_str())
                .unwrap_or(""),
            block
                .fields
                .iter()
                .find(|field| field.key == "runtime_state")
                .map(|field| field.value.as_str())
                .unwrap_or(""),
            block
                .fields
                .iter()
                .find(|field| field.key == "authorization_state")
                .map(|field| field.value.as_str())
                .unwrap_or(""),
            block
                .fields
                .iter()
                .find(|field| field.key == "authorization_server_marker")
                .map(|field| field.value.as_str())
                .unwrap_or("")
        ));
    }

    if let Some(authorization) = &tab.authorization {
        lines.push("MCP Authorization".to_owned());
        lines.push(format!("server_id: {}", redact(&authorization.server_id)));
        lines.push(format!("state: {}", redact(&authorization.state)));
        lines.push(format!(
            "reason_code: {}",
            redact(&authorization.reason_code)
        ));
        lines.push(format!("job_state: {}", redact(&authorization.job_state)));
        lines.push(format!(
            "next_action: {}",
            redact(&authorization.next_action)
        ));
        lines.push(format!(
            "redaction_marker: {}",
            redact(&authorization.redaction_marker)
        ));
        lines.push(format!("grant_type: {}", redact(&authorization.grant_type)));
        lines.push(format!(
            "binding_digest: {}",
            redact(&authorization.binding_digest)
        ));
    }

    if tab.detail_open {
        if let Some(server) = tab.selected_server() {
            lines.push("MCP Detail".to_owned());
            lines.push(format!("server_id: {}", redact(&server.server_id)));
            lines.push(format!("display_name: {}", redact(&server.display_name)));
            lines.push(format!("enabled: {}", server.enabled));
            lines.push(format!("trust_state: {}", redact(&server.trust_state)));
            lines.push(format!("reason_code: {}", redact(&server.reason_code)));
            lines.push(format!(
                "credential_refs: {}",
                redact(&server.credential_refs.join(","))
            ));
            lines.push(format!("next_action: {}", redact(&server.next_action)));
        }
    }

    lines
}

fn redact(value: &str) -> String {
    super::redact_dashboard_metadata(value)
}
