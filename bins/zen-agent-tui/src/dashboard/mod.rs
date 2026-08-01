pub mod approval;
pub mod channels_tab;
pub mod chat_tab;
pub mod diagnostics_tab;
pub mod keys;
pub mod mcp_tab;
pub mod session_sidebar;
pub mod skills_tab;
pub mod status_tab;
pub mod tasks_tab;

pub use approval::is_already_resolved_approval_error;

use approval::{
    submit_approval_response, ApprovalResponder, ApprovalResponseRequest,
    ProductionApprovalResponder,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DashboardTab {
    Status,
    Tasks,
    Chat,
    Channels,
    Mcp,
    Diagnostics,
    Skills,
}

impl DashboardTab {
    pub const ALL: [DashboardTab; 7] = [
        DashboardTab::Status,
        DashboardTab::Tasks,
        DashboardTab::Chat,
        DashboardTab::Channels,
        DashboardTab::Mcp,
        DashboardTab::Diagnostics,
        DashboardTab::Skills,
    ];

    pub fn label(self) -> &'static str {
        match self {
            DashboardTab::Status => "F1 Status",
            DashboardTab::Tasks => "F2 Tasks",
            DashboardTab::Chat => "F3 Chat",
            DashboardTab::Channels => "F4 Channels",
            DashboardTab::Mcp => "F5 MCP",
            DashboardTab::Diagnostics => "F6 Diagnostics",
            DashboardTab::Skills => "F7 Skills",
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
            DashboardTab::Skills => "Skills",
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
    pub chat_event_mode: crate::client::ChatEventMode,
}

impl DashboardState {
    pub fn new(endpoint: String, active_tab: DashboardTab, session_id: Option<String>) -> Self {
        Self {
            active_tab,
            endpoint,
            session_id,
            help_overlay: false,
            status_line: "F1-F7 switch tabs | ? help | Ctrl+Q quit".to_owned(),
            chat_event_mode: crate::client::ChatEventMode::Stream,
        }
    }

    pub fn with_chat_event_mode(mut self, chat_event_mode: crate::client::ChatEventMode) -> Self {
        self.chat_event_mode = chat_event_mode;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TabAction {
    None,
    Status(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DashboardRenderContext {
    pub width: u16,
    pub height: u16,
}

impl DashboardRenderContext {
    pub const fn new(width: u16, height: u16) -> Self {
        Self { width, height }
    }
}

impl Default for DashboardRenderContext {
    fn default() -> Self {
        Self::new(120, 30)
    }
}

pub trait DashboardTabPanel {
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any;
    fn tab(&self) -> DashboardTab;
    fn draw_lines(&self, state: &DashboardState) -> Vec<String>;
    fn draw_lines_with_context(
        &self,
        state: &DashboardState,
        _context: DashboardRenderContext,
    ) -> Vec<String> {
        self.draw_lines(state)
    }
    fn handle_key(&mut self, _key: crossterm::event::KeyEvent) -> TabAction {
        TabAction::None
    }
    fn handle_key_with_context(
        &mut self,
        key: crossterm::event::KeyEvent,
        _context: DashboardRenderContext,
    ) -> TabAction {
        self.handle_key(key)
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

    pub fn operator_m2() -> Self {
        use std::time::Duration;

        Self::new(vec![
            Box::new(status_tab::StatusTab::new(Duration::from_secs(2))),
            Box::new(tasks_tab::TasksTab::new()),
            Box::new(StaticTabPanel::new(DashboardTab::Chat)),
            Box::new(StaticTabPanel::new(DashboardTab::Channels)),
            Box::new(StaticTabPanel::new(DashboardTab::Mcp)),
            Box::new(StaticTabPanel::new(DashboardTab::Diagnostics)),
            Box::new(skills_tab::SkillsTab::new()),
        ])
    }

    pub fn operator_m3(session_id: Option<String>) -> Self {
        use std::time::Duration;

        Self::new(vec![
            Box::new(status_tab::StatusTab::new(Duration::from_secs(2))),
            Box::new(tasks_tab::TasksTab::new()),
            Box::new(chat_tab::ChatTab::new(session_id)),
            Box::new(StaticTabPanel::new(DashboardTab::Channels)),
            Box::new(StaticTabPanel::new(DashboardTab::Mcp)),
            Box::new(StaticTabPanel::new(DashboardTab::Diagnostics)),
            Box::new(skills_tab::SkillsTab::new()),
        ])
    }

    pub fn operator_m4(session_id: Option<String>) -> Self {
        use std::time::Duration;

        Self::new(vec![
            Box::new(status_tab::StatusTab::new(Duration::from_secs(2))),
            Box::new(tasks_tab::TasksTab::new()),
            Box::new(chat_tab::ChatTab::new(session_id)),
            Box::new(channels_tab::ChannelsTab::new()),
            Box::new(mcp_tab::McpTab::new()),
            Box::new(StaticTabPanel::new(DashboardTab::Diagnostics)),
            Box::new(skills_tab::SkillsTab::new()),
        ])
    }

    pub fn operator_m5(session_id: Option<String>, skill_names: Vec<String>) -> Self {
        use std::time::Duration;

        Self::new(vec![
            Box::new(status_tab::StatusTab::new(Duration::from_secs(2))),
            Box::new(tasks_tab::TasksTab::new()),
            Box::new(chat_tab::ChatTab::new_with_skills(
                session_id.clone(),
                skill_names,
            )),
            Box::new(channels_tab::ChannelsTab::new()),
            Box::new(mcp_tab::McpTab::new()),
            Box::new(diagnostics_tab::DiagnosticsTab::new(
                session_id, None, None, 20,
            )),
            Box::new(skills_tab::SkillsTab::new()),
        ])
    }

    pub fn take_skills_intent(&mut self) -> Option<skills_tab::SkillsIntent> {
        self.panel_mut(DashboardTab::Skills)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<skills_tab::SkillsTab>())
            .and_then(skills_tab::SkillsTab::take_pending_intent)
    }

    pub fn set_skills_catalog(
        &mut self,
        snapshot: crate::client::SkillCatalogProjectionSnapshot,
    ) -> bool {
        self.panel_mut(DashboardTab::Skills)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<skills_tab::SkillsTab>())
            .map(|panel| panel.set_catalog(snapshot))
            .is_some()
    }

    pub fn set_skills_catalog_error(&mut self, message: String) -> bool {
        self.panel_mut(DashboardTab::Skills)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<skills_tab::SkillsTab>())
            .map(|panel| panel.set_catalog_error(message))
            .is_some()
    }

    pub fn set_skills_recommendation_plan(
        &mut self,
        snapshot: crate::client::SkillDailyPlanSnapshot,
    ) -> bool {
        self.panel_mut(DashboardTab::Skills)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<skills_tab::SkillsTab>())
            .map(|panel| panel.set_recommendation_plan(snapshot))
            .is_some()
    }

    pub fn set_skills_focus_plan(
        &mut self,
        skill_name: String,
        snapshot: crate::client::SkillDailyPlanSnapshot,
    ) -> bool {
        self.panel_mut(DashboardTab::Skills)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<skills_tab::SkillsTab>())
            .map(|panel| panel.set_focus_plan(skill_name, snapshot))
            .is_some()
    }

    pub fn set_skills_plan_error(&mut self, skill_name: Option<String>, message: String) -> bool {
        self.panel_mut(DashboardTab::Skills)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<skills_tab::SkillsTab>())
            .map(|panel| panel.set_plan_error(skill_name, message))
            .is_some()
    }

    pub fn set_skills_feedback_result(
        &mut self,
        skill_name: String,
        snapshot: crate::client::RecordExplicitSkillFeedbackSnapshot,
    ) -> bool {
        self.panel_mut(DashboardTab::Skills)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<skills_tab::SkillsTab>())
            .map(|panel| panel.set_feedback_result(skill_name, snapshot))
            .is_some()
    }

    pub fn set_skills_feedback_error(&mut self, message: String) -> bool {
        self.panel_mut(DashboardTab::Skills)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<skills_tab::SkillsTab>())
            .map(|panel| panel.set_feedback_error(message))
            .is_some()
    }

    #[doc(hidden)]
    pub fn sync_skills_chat_context(&mut self, session_id: Option<String>) -> bool {
        let (active_skills, recent_prompt) = self
            .panel_mut(DashboardTab::Chat)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<chat_tab::ChatTab>())
            .map(|chat| (chat.active_skill_names(), chat.recent_prompt_preview()))
            .unwrap_or_default();
        self.panel_mut(DashboardTab::Skills)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<skills_tab::SkillsTab>())
            .map(|skills| skills.sync_chat_context(session_id, active_skills, recent_prompt))
            .is_some()
    }

    pub fn confirm_skills_use(&mut self, skill_name: &str) -> Result<(), String> {
        if self
            .chat_active_skill_names_for_test()
            .iter()
            .any(|name| name == skill_name)
        {
            return Ok(());
        }
        let eligible = self
            .panel_mut(DashboardTab::Skills)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<skills_tab::SkillsTab>())
            .is_some_and(|skills| skills.can_use_skill(skill_name));
        if !eligible {
            return Err("skill is not directly usable in the current Chat".to_owned());
        }
        let chat = self
            .panel_mut(DashboardTab::Chat)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<chat_tab::ChatTab>())
            .ok_or_else(|| "Chat panel missing".to_owned())?;
        if chat.session_id().is_none() {
            return Err("Chat session required".to_owned());
        }
        chat.add_active_skill(skill_name);
        let session_id = chat.session_id().map(str::to_owned);
        self.sync_skills_chat_context(session_id);
        Ok(())
    }

    #[doc(hidden)]
    pub fn chat_active_skill_names_for_test(&mut self) -> Vec<String> {
        self.panel_mut(DashboardTab::Chat)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<chat_tab::ChatTab>())
            .map(|chat| chat.active_skill_names())
            .unwrap_or_default()
    }

    #[doc(hidden)]
    pub fn skills_confirmation_for_test(&mut self) -> String {
        self.panel_mut(DashboardTab::Skills)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<skills_tab::SkillsTab>())
            .and_then(|skills| skills.pending_confirmation())
            .unwrap_or_default()
            .to_owned()
    }

    #[doc(hidden)]
    pub fn skills_use_key_for_test(&mut self) {
        if let Some(panel) = self
            .panel_mut(DashboardTab::Skills)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<skills_tab::SkillsTab>())
        {
            panel.handle_key(crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Char('u'),
                crossterm::event::KeyModifiers::NONE,
            ));
        }
    }

    #[doc(hidden)]
    pub fn skills_refresh_key_for_test(&mut self) {
        if let Some(panel) = self
            .panel_mut(DashboardTab::Skills)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<skills_tab::SkillsTab>())
        {
            panel.handle_key(crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Char('r'),
                crossterm::event::KeyModifiers::NONE,
            ));
        }
    }
    pub fn set_status_snapshot(
        &mut self,
        snapshot: crate::client::ControlPlaneStatusSnapshot,
    ) -> bool {
        self.panel_mut(DashboardTab::Status)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<status_tab::StatusTab>())
            .map(|panel| {
                panel.set_snapshot(snapshot);
            })
            .is_some()
    }

    pub fn set_skill_catalog(
        &mut self,
        catalog: crate::client::SkillCatalogProjectionSnapshot,
    ) -> bool {
        self.panel_mut(DashboardTab::Status)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<status_tab::StatusTab>())
            .map(|panel| {
                panel.set_skill_catalog(catalog);
            })
            .is_some()
    }

    pub fn set_catalog_error(&mut self, message: String) -> bool {
        self.panel_mut(DashboardTab::Status)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<status_tab::StatusTab>())
            .map(|panel| {
                panel.set_catalog_error(message);
            })
            .is_some()
    }

    pub fn set_tasks(&mut self, tasks: Vec<crate::client::TaskSnapshot>) -> bool {
        self.panel_mut(DashboardTab::Tasks)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<tasks_tab::TasksTab>())
            .map(|panel| {
                panel.set_tasks(tasks);
            })
            .is_some()
    }

    pub fn status_refresh_requested(&mut self) -> bool {
        self.panel_mut(DashboardTab::Status)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<status_tab::StatusTab>())
            .map(|panel| panel.refresh_requested())
            .unwrap_or(false)
    }

    pub fn mark_status_refresh_attempted(&mut self) -> bool {
        self.panel_mut(DashboardTab::Status)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<status_tab::StatusTab>())
            .map(|panel| {
                panel.mark_refresh_attempted();
            })
            .is_some()
    }

    pub fn tasks_loaded(&mut self) -> bool {
        self.panel_mut(DashboardTab::Tasks)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<tasks_tab::TasksTab>())
            .map(|panel| panel.tasks_loaded())
            .unwrap_or(true)
    }

    pub fn tasks_refresh_requested(&mut self) -> bool {
        self.panel_mut(DashboardTab::Tasks)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<tasks_tab::TasksTab>())
            .map(|panel| panel.refresh_requested())
            .unwrap_or(false)
    }

    pub fn mark_tasks_refresh_attempted(&mut self) -> bool {
        self.panel_mut(DashboardTab::Tasks)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<tasks_tab::TasksTab>())
            .map(|panel| {
                panel.mark_refresh_attempted();
            })
            .is_some()
    }

    pub fn set_chat_snapshot(&mut self, snapshot: crate::client::ChatWorkflowSnapshot) -> bool {
        self.panel_mut(DashboardTab::Chat)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<chat_tab::ChatTab>())
            .map(|panel| {
                panel.apply_snapshot(&snapshot);
            })
            .is_some()
    }

    pub fn skills_session_state_request(&mut self) -> Option<String> {
        self.panel_mut(DashboardTab::Skills)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<skills_tab::SkillsTab>())
            .and_then(|panel| panel.session_skill_state_request())
    }

    pub fn apply_session_skill_state(
        &mut self,
        snapshot: crate::client::SessionSkillStateSnapshot,
    ) -> bool {
        let chat_applied = self
            .panel_mut(DashboardTab::Chat)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<chat_tab::ChatTab>())
            .map(|panel| panel.apply_session_skill_state(snapshot.clone()))
            .is_some();
        let skills_applied = self
            .panel_mut(DashboardTab::Skills)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<skills_tab::SkillsTab>())
            .map(|panel| panel.apply_session_skill_state(snapshot))
            .is_some();
        chat_applied || skills_applied
    }

    pub fn apply_session_skill_preview(
        &mut self,
        snapshot: crate::client::SkillPreviewSnapshot,
    ) -> bool {
        self.panel_mut(DashboardTab::Skills)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<skills_tab::SkillsTab>())
            .map(|panel| panel.apply_session_skill_preview(snapshot))
            .is_some()
    }

    pub fn apply_chat_skill_catalog(&mut self, names: Vec<String>) -> bool {
        self.panel_mut(DashboardTab::Chat)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<chat_tab::ChatTab>())
            .map(|panel| {
                panel.apply_attachable_skill_names(names);
            })
            .is_some()
    }

    pub fn apply_chat_runtime_events(
        &mut self,
        events: Vec<crate::client::RuntimeEventSnapshot>,
    ) -> bool {
        self.panel_mut(DashboardTab::Chat)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<chat_tab::ChatTab>())
            .map(|panel| {
                if let Some(state) = panel.state_mut() {
                    for event in &events {
                        state.apply_runtime_event(event);
                    }
                }
                panel.mark_watch_in_flight(false);
            })
            .is_some()
    }

    pub fn take_chat_intent(&mut self) -> Option<chat_tab::ChatIntent> {
        self.panel_mut(DashboardTab::Chat)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<chat_tab::ChatTab>())
            .and_then(chat_tab::ChatTab::take_pending_intent)
    }

    pub fn set_channels_snapshot(&mut self, snapshot: channels_tab::ChannelReviewSnapshot) -> bool {
        self.panel_mut(DashboardTab::Channels)
            .and_then(|panel| {
                panel
                    .as_any_mut()
                    .downcast_mut::<channels_tab::ChannelsTab>()
            })
            .map(|panel| {
                panel.set_snapshot(snapshot);
            })
            .is_some()
    }

    pub fn channels_refresh_requested(&mut self) -> bool {
        self.panel_mut(DashboardTab::Channels)
            .and_then(|panel| {
                panel
                    .as_any_mut()
                    .downcast_mut::<channels_tab::ChannelsTab>()
            })
            .map(|panel| panel.refresh_requested())
            .unwrap_or(false)
    }

    pub fn mark_channels_refresh_attempted(&mut self) -> bool {
        self.panel_mut(DashboardTab::Channels)
            .and_then(|panel| {
                panel
                    .as_any_mut()
                    .downcast_mut::<channels_tab::ChannelsTab>()
            })
            .map(|panel| {
                panel.mark_refresh_attempted();
            })
            .is_some()
    }

    pub fn take_channel_intent(&mut self) -> Option<channels_tab::ChannelIntent> {
        self.panel_mut(DashboardTab::Channels)
            .and_then(|panel| {
                panel
                    .as_any_mut()
                    .downcast_mut::<channels_tab::ChannelsTab>()
            })
            .and_then(channels_tab::ChannelsTab::take_pending_intent)
    }

    pub fn set_mcp_servers(
        &mut self,
        servers: Vec<crate::client::McpServerOperatorSnapshot>,
    ) -> bool {
        self.panel_mut(DashboardTab::Mcp)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<mcp_tab::McpTab>())
            .map(|panel| {
                panel.set_servers(servers);
            })
            .is_some()
    }

    pub fn set_mcp_authorization_status(
        &mut self,
        authorization: Option<crate::client::McpAuthorizationSnapshot>,
    ) -> bool {
        self.panel_mut(DashboardTab::Mcp)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<mcp_tab::McpTab>())
            .map(|panel| {
                panel.set_authorization_status(authorization);
            })
            .is_some()
    }

    pub fn mcp_refresh_requested(&mut self) -> bool {
        self.panel_mut(DashboardTab::Mcp)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<mcp_tab::McpTab>())
            .map(|panel| panel.refresh_requested())
            .unwrap_or(false)
    }

    pub fn mark_mcp_refresh_attempted(&mut self) -> bool {
        self.panel_mut(DashboardTab::Mcp)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<mcp_tab::McpTab>())
            .map(|panel| {
                panel.mark_refresh_attempted();
            })
            .is_some()
    }

    pub fn take_mcp_intent(&mut self) -> Option<mcp_tab::McpIntent> {
        self.panel_mut(DashboardTab::Mcp)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<mcp_tab::McpTab>())
            .and_then(mcp_tab::McpTab::take_pending_intent)
    }

    pub fn set_diagnostics_snapshot(
        &mut self,
        snapshot: crate::client::AggregatedDiagnosticsSnapshot,
    ) -> bool {
        self.panel_mut(DashboardTab::Diagnostics)
            .and_then(|panel| {
                panel
                    .as_any_mut()
                    .downcast_mut::<diagnostics_tab::DiagnosticsTab>()
            })
            .map(|panel| {
                panel.set_snapshot(snapshot);
            })
            .is_some()
    }

    pub fn diagnostics_refresh_requested(&mut self) -> bool {
        self.panel_mut(DashboardTab::Diagnostics)
            .and_then(|panel| {
                panel
                    .as_any_mut()
                    .downcast_mut::<diagnostics_tab::DiagnosticsTab>()
            })
            .map(|panel| panel.refresh_requested())
            .unwrap_or(false)
    }

    pub fn mark_diagnostics_refresh_attempted(&mut self) -> bool {
        self.panel_mut(DashboardTab::Diagnostics)
            .and_then(|panel| {
                panel
                    .as_any_mut()
                    .downcast_mut::<diagnostics_tab::DiagnosticsTab>()
            })
            .map(|panel| {
                panel.mark_refresh_attempted();
            })
            .is_some()
    }

    pub fn diagnostics_filters(&mut self) -> Option<diagnostics_tab::DiagnosticsFilters> {
        self.panel_mut(DashboardTab::Diagnostics)
            .and_then(|panel| {
                panel
                    .as_any_mut()
                    .downcast_mut::<diagnostics_tab::DiagnosticsTab>()
            })
            .map(|panel| panel.filters().clone())
    }

    pub fn chat_snapshot_requested(&mut self) -> bool {
        self.panel_mut(DashboardTab::Chat)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<chat_tab::ChatTab>())
            .map(|panel| panel.snapshot_requested())
            .unwrap_or(false)
    }

    pub fn chat_watch_requested(&mut self) -> bool {
        self.panel_mut(DashboardTab::Chat)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<chat_tab::ChatTab>())
            .map(|panel| panel.watch_requested())
            .unwrap_or(false)
    }

    pub fn mark_chat_watch_in_flight(&mut self, value: bool) -> bool {
        self.panel_mut(DashboardTab::Chat)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<chat_tab::ChatTab>())
            .map(|panel| {
                panel.mark_watch_in_flight(value);
            })
            .is_some()
    }

    pub fn mark_chat_snapshot_attempted(&mut self) -> bool {
        self.panel_mut(DashboardTab::Chat)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<chat_tab::ChatTab>())
            .map(|panel| {
                panel.mark_snapshot_attempted();
            })
            .is_some()
    }

    pub fn mark_chat_watch_attempted(&mut self) -> bool {
        self.panel_mut(DashboardTab::Chat)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<chat_tab::ChatTab>())
            .map(|panel| {
                panel.mark_watch_attempted();
            })
            .is_some()
    }

    pub fn mark_chat_watch_succeeded(&mut self) -> bool {
        self.panel_mut(DashboardTab::Chat)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<chat_tab::ChatTab>())
            .map(|panel| {
                panel.mark_watch_succeeded();
            })
            .is_some()
    }

    pub fn chat_latest_sequence_no(&mut self) -> Option<u64> {
        self.panel_mut(DashboardTab::Chat)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<chat_tab::ChatTab>())
            .and_then(|panel| panel.state().map(|state| state.latest_sequence_no))
    }

    pub fn chat_sidebar_refresh_requested(&mut self) -> bool {
        self.panel_mut(DashboardTab::Chat)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<chat_tab::ChatTab>())
            .map(|panel| panel.session_list_refresh_requested())
            .unwrap_or(false)
    }

    pub fn invalidate_chat_session_list(&mut self) -> bool {
        self.panel_mut(DashboardTab::Chat)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<chat_tab::ChatTab>())
            .map(|panel| {
                panel.invalidate_session_list();
            })
            .is_some()
    }

    pub fn apply_chat_session_list(
        &mut self,
        items: Vec<crate::client::SessionListItemSnapshot>,
    ) -> bool {
        self.panel_mut(DashboardTab::Chat)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<chat_tab::ChatTab>())
            .map(|panel| {
                panel.apply_session_list(items);
            })
            .is_some()
    }

    #[cfg(any(test, feature = "test-helpers"))]
    pub fn chat_session_id_for_test(&mut self) -> Option<String> {
        self.panel_mut(DashboardTab::Chat)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<chat_tab::ChatTab>())
            .and_then(|panel| panel.session_id().map(str::to_owned))
    }

    #[cfg(any(test, feature = "test-helpers"))]
    pub fn append_chat_composer_for_test(&mut self, text: &str) {
        if let Some(chat) = self
            .panel_mut(DashboardTab::Chat)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<chat_tab::ChatTab>())
        {
            if let Some(state) = chat.state_mut() {
                state.composer.insert_str(text);
            }
        }
    }

    pub fn paste_into_active_chat_composer(&mut self, text: &str) -> bool {
        self.panel_mut(DashboardTab::Chat)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<chat_tab::ChatTab>())
            .filter(|panel| panel.is_focused())
            .and_then(|panel| panel.state_mut())
            .map(|state| {
                state.composer.insert_str(text);
                true
            })
            .unwrap_or(false)
    }

    #[cfg(any(test, feature = "test-helpers"))]
    pub fn queue_chat_submit_for_test(&mut self) -> anyhow::Result<()> {
        let chat = self
            .panel_mut(DashboardTab::Chat)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<chat_tab::ChatTab>())
            .ok_or_else(|| anyhow::anyhow!("Dashboard Chat panel is not mounted"))?;
        let state = chat
            .state_mut()
            .ok_or_else(|| anyhow::anyhow!("Dashboard Chat state is not loaded"))?;
        let Some(prompt_text) = state.composer.take_submit_text() else {
            return Err(anyhow::anyhow!("Dashboard Chat composer is empty"));
        };
        state.begin_user_submit();
        let driver = crate::client::ChatSessionDriver::new("", state.session_id.clone())
            .with_active_skills(state.active_skills.to_vec());
        let command = driver.submit_command(prompt_text);
        chat.set_pending_intent_for_test(chat_tab::ChatIntent::SubmitPrompt {
            prompt_text: command.prompt_text,
            skill_names: command.skill_names,
        });
        Ok(())
    }

    #[cfg(any(test, feature = "test-helpers"))]
    pub fn queue_chat_approval_for_test(
        &mut self,
        decision: &str,
        note: String,
    ) -> anyhow::Result<()> {
        let chat = self
            .panel_mut(DashboardTab::Chat)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<chat_tab::ChatTab>())
            .ok_or_else(|| anyhow::anyhow!("Dashboard Chat panel is not mounted"))?;
        let approval_request_id = chat
            .state()
            .and_then(|state| state.latest_approval_request_id.clone())
            .ok_or_else(|| anyhow::anyhow!("Dashboard Chat has no pending approval"))?;
        let intent = match decision {
            "approve" => chat_tab::ChatIntent::Approve {
                approval_request_id,
                note,
            },
            "deny" => chat_tab::ChatIntent::Deny {
                approval_request_id,
                note,
            },
            other => return Err(anyhow::anyhow!("unsupported approval decision {other}")),
        };
        chat.set_pending_intent_for_test(intent);
        Ok(())
    }

    #[cfg(any(test, feature = "test-helpers"))]
    pub fn queue_chat_interrupt_for_test(&mut self) -> anyhow::Result<()> {
        self.set_chat_intent_for_test(chat_tab::ChatIntent::Interrupt)
    }

    #[cfg(any(test, feature = "test-helpers"))]
    pub fn queue_chat_resume_for_test(&mut self) -> anyhow::Result<()> {
        self.set_chat_intent_for_test(chat_tab::ChatIntent::Resume)
    }

    #[cfg(any(test, feature = "test-helpers"))]
    pub fn queue_chat_cancel_for_test(&mut self, note: String) -> anyhow::Result<()> {
        let chat = self
            .panel_mut(DashboardTab::Chat)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<chat_tab::ChatTab>())
            .ok_or_else(|| anyhow::anyhow!("Dashboard Chat panel is not mounted"))?;
        let state = chat
            .state()
            .ok_or_else(|| anyhow::anyhow!("Dashboard Chat state is not loaded"))?;
        if !chat_tab::is_terminal_task_state(state.latest_task_state.as_deref()) {
            if let Some(task_id) = state.latest_task_id.clone() {
                chat.set_pending_intent_for_test(chat_tab::ChatIntent::CancelLatestTask {
                    task_id,
                    note,
                });
            }
        }
        Ok(())
    }

    #[cfg(any(test, feature = "test-helpers"))]
    pub fn set_chat_intent_for_test(&mut self, intent: chat_tab::ChatIntent) -> anyhow::Result<()> {
        let chat = self
            .panel_mut(DashboardTab::Chat)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<chat_tab::ChatTab>())
            .ok_or_else(|| anyhow::anyhow!("Dashboard Chat panel is not mounted"))?;
        chat.set_pending_intent_for_test(intent);
        Ok(())
    }

    #[cfg(any(test, feature = "test-helpers"))]
    pub fn set_channel_intent_for_test(
        &mut self,
        intent: channels_tab::ChannelIntent,
    ) -> anyhow::Result<()> {
        let channels = self
            .panel_mut(DashboardTab::Channels)
            .and_then(|panel| {
                panel
                    .as_any_mut()
                    .downcast_mut::<channels_tab::ChannelsTab>()
            })
            .ok_or_else(|| anyhow::anyhow!("Dashboard Channels panel is not mounted"))?;
        channels.set_pending_intent_for_test(intent);
        Ok(())
    }

    #[cfg(any(test, feature = "test-helpers"))]
    pub fn set_mcp_intent_for_test(&mut self, intent: mcp_tab::McpIntent) -> anyhow::Result<()> {
        let mcp = self
            .panel_mut(DashboardTab::Mcp)
            .and_then(|panel| panel.as_any_mut().downcast_mut::<mcp_tab::McpTab>())
            .ok_or_else(|| anyhow::anyhow!("Dashboard MCP panel is not mounted"))?;
        mcp.set_pending_intent_for_test(intent);
        Ok(())
    }

    #[doc(hidden)]
    pub fn has_panel_for_test(&mut self, tab: DashboardTab) -> bool {
        self.panel_mut(tab).is_some()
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

    fn draw_active_lines(
        &self,
        state: &DashboardState,
        context: DashboardRenderContext,
    ) -> Vec<String> {
        self.panel(state.active_tab)
            .map(|panel| panel.draw_lines_with_context(state, context))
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
            DashboardTab::Skills => "v0.13.3-M4",
        }
    }
}

impl DashboardTabPanel for StaticTabPanel {
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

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
    let context = DashboardRenderContext::new(width, height);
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
    lines.extend(panels.draw_active_lines(state, context));
    lines.push(rule);
    lines.push(state.status_line.clone());

    if state.help_overlay {
        lines.push("Dashboard Help".to_owned());
        lines.push("F1-F7 switch tabs before tab-local keys".to_owned());
        lines.push("? toggles this help".to_owned());
        lines.push("Esc closes this help".to_owned());
        lines.push("Esc without overlay does not quit Dashboard".to_owned());
        lines.push("Ctrl+Q quits Dashboard".to_owned());
        lines.push("Chat Composer: Enter submit | Alt+Enter newline".to_owned());
        lines.push("Chat Composer: Up/Down history | Ctrl+U clear | Ctrl+S submit".to_owned());
        lines.push("Chat transcript scroll: PageUp/PageDown/Home/End".to_owned());
        lines.push("Chat session sidebar: Ctrl+E toggle | Up/Down select | Enter switch | n new | Esc close".to_owned());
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
    handle_dashboard_key_with_context(state, panels, key, DashboardRenderContext::default())
}

pub fn handle_dashboard_key_with_context(
    state: &mut DashboardState,
    panels: &mut DashboardPanels,
    key: crossterm::event::KeyEvent,
    context: DashboardRenderContext,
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
                if let TabAction::Status(status) = panel.handle_key_with_context(key, context) {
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

#[derive(Debug, Clone)]
pub struct ChatIntentOutcome {
    pub session_id: String,
    pub snapshot: crate::client::ChatWorkflowSnapshot,
    pub session_skill_state: crate::client::SessionSkillStateSnapshot,
}

pub enum DashboardDataEvent {
    Status(Result<crate::client::ControlPlaneStatusSnapshot, String>),
    SkillCatalog(Result<crate::client::SkillCatalogProjectionSnapshot, String>),
    SkillsCatalog(Result<crate::client::SkillCatalogProjectionSnapshot, String>),
    SkillsRecommendationPlan(Result<crate::client::SkillDailyPlanSnapshot, String>),
    SkillsFocusPlan {
        skill_name: String,
        result: Result<crate::client::SkillDailyPlanSnapshot, String>,
    },
    SkillsUse {
        skill_name: String,
        result: Result<(), String>,
    },
    SessionSkillState(Result<crate::client::SessionSkillStateSnapshot, String>),
    SessionSkillPreview(Result<crate::client::SkillPreviewSnapshot, String>),
    SkillsFeedback {
        skill_name: String,
        result: Result<crate::client::RecordExplicitSkillFeedbackSnapshot, String>,
    },
    Tasks(Result<Vec<crate::client::TaskSnapshot>, String>),
    ChatSnapshot(Result<crate::client::ChatWorkflowSnapshot, String>),
    ChatRuntimeBatch {
        session_id: String,
        result: Result<crate::client::ChatEventLoopBatch, String>,
    },
    ChatIntent(Result<ChatIntentOutcome, String>),
    ChatSessionList(Result<Vec<crate::client::SessionListItemSnapshot>, String>),
    ChatSkillCatalog(Result<Vec<String>, String>),
    ChannelsSnapshot(Result<channels_tab::ChannelReviewSnapshot, String>),
    ChannelIntent(Result<channels_tab::ChannelReviewSnapshot, String>),
    McpServers(Result<Vec<crate::client::McpServerOperatorSnapshot>, String>),
    McpAuthorization(Result<Option<crate::client::McpAuthorizationSnapshot>, String>),
    McpIntent(Result<Vec<crate::client::McpServerOperatorSnapshot>, String>),
    DiagnosticsSnapshot(Result<crate::client::AggregatedDiagnosticsSnapshot, String>),
}

#[derive(Debug, Default)]
pub struct DashboardRefreshState {
    status_in_flight: bool,
    skill_catalog_in_flight: bool,
    skills_catalog_in_flight: bool,
    skills_recommendation_in_flight: bool,
    skills_focus_in_flight_for: Option<String>,
    skills_feedback_in_flight: bool,
    session_skill_state_in_flight: bool,
    tasks_in_flight: bool,
    chat_snapshot_in_flight: bool,
    chat_watch_in_flight: bool,
    chat_watch_task: Option<tokio::task::JoinHandle<()>>,
    chat_watch_task_session_id: Option<String>,
    chat_watch_task_requested_mode: Option<crate::client::ChatEventMode>,
    last_chat_stream_fallback_session_id: Option<String>,
    chat_intent_in_flight: bool,
    chat_session_list_in_flight: bool,
    last_chat_session_list_attempt: Option<std::time::Instant>,
    chat_skill_catalog_in_flight: bool,
    chat_skill_catalog_loaded: bool,
    channels_in_flight: bool,
    channel_intent_in_flight: bool,
    mcp_servers_in_flight: bool,
    mcp_authorization_in_flight: bool,
    mcp_intent_in_flight: bool,
    diagnostics_in_flight: bool,
    last_catalog_fetch: Option<std::time::Instant>,
}

fn stop_chat_watch_task(refresh: &mut DashboardRefreshState) {
    if let Some(task) = refresh.chat_watch_task.take() {
        task.abort();
    }
    refresh.chat_watch_in_flight = false;
    refresh.chat_watch_task_session_id = None;
    refresh.chat_watch_task_requested_mode = None;
}

async fn fetch_channel_review_snapshot(
    endpoint: String,
) -> Result<channels_tab::ChannelReviewSnapshot, String> {
    let bindings = crate::client::fetch_channel_bindings(endpoint.clone(), None)
        .await
        .map_err(|err| redact_dashboard_metadata(&err.to_string()))?;
    let decisions = crate::client::fetch_channel_binding_decisions(endpoint.clone(), None, 24)
        .await
        .map_err(|err| redact_dashboard_metadata(&err.to_string()))?;
    let diagnostics = crate::client::fetch_channel_ingress_diagnostics(endpoint.clone(), None, 24)
        .await
        .map_err(|err| redact_dashboard_metadata(&err.to_string()))?;
    Ok(channels_tab::ChannelReviewSnapshot {
        bindings,
        decisions,
        diagnostics,
        pairings: crate::client::list_channel_pairing_challenges(endpoint.clone(), None, 24)
            .await
            .map_err(|err| redact_dashboard_metadata(&err.to_string()))?,
        traces: crate::client::list_channel_traces(endpoint, 24)
            .await
            .map_err(|err| redact_dashboard_metadata(&err.to_string()))?,
    })
}

async fn execute_channel_intent(
    endpoint: String,
    intent: channels_tab::ChannelIntent,
) -> Result<channels_tab::ChannelReviewSnapshot, String> {
    match intent {
        channels_tab::ChannelIntent::Approve {
            adapter_id,
            external_user_id,
            external_thread_id,
            workspace_id,
            session_id,
            reason,
            operator_id,
        } => {
            crate::client::approve_channel_binding(
                endpoint.clone(),
                adapter_id,
                external_user_id,
                external_thread_id,
                workspace_id,
                session_id,
                reason,
                operator_id,
            )
            .await
            .map_err(|err| redact_dashboard_metadata(&err.to_string()))?;
        }
        channels_tab::ChannelIntent::Reject {
            adapter_id,
            external_user_id,
            external_thread_id,
            workspace_id,
            reason,
            operator_id,
        } => {
            crate::client::reject_channel_binding(
                endpoint.clone(),
                adapter_id,
                external_user_id,
                external_thread_id,
                workspace_id,
                reason,
                operator_id,
            )
            .await
            .map_err(|err| redact_dashboard_metadata(&err.to_string()))?;
        }
        channels_tab::ChannelIntent::Reset {
            binding_kind,
            binding_id,
            reason,
            operator_id,
        } => {
            crate::client::reset_channel_binding(
                endpoint.clone(),
                binding_kind.to_ascii_uppercase(),
                binding_id,
                reason,
                operator_id,
            )
            .await
            .map_err(|err| redact_dashboard_metadata(&err.to_string()))?;
        }
        channels_tab::ChannelIntent::Refresh => {}
    }
    fetch_channel_review_snapshot(endpoint).await
}

async fn fetch_mcp_servers(
    endpoint: String,
) -> Result<Vec<crate::client::McpServerOperatorSnapshot>, String> {
    crate::client::list_mcp_servers(endpoint)
        .await
        .map_err(|err| redact_dashboard_metadata(&err.to_string()))
}

async fn fetch_mcp_authorization_status(
    endpoint: String,
    server_id: String,
) -> Result<Option<crate::client::McpAuthorizationSnapshot>, String> {
    crate::client::get_mcp_authorization_status(endpoint, server_id)
        .await
        .map_err(|err| redact_dashboard_metadata(&err.to_string()))
}

async fn execute_mcp_intent(
    endpoint: String,
    intent: mcp_tab::McpIntent,
) -> Result<Vec<crate::client::McpServerOperatorSnapshot>, String> {
    match intent {
        mcp_tab::McpIntent::Refresh => {}
        mcp_tab::McpIntent::InspectAuthorization { .. } => {}
        mcp_tab::McpIntent::SetEnabled {
            server_id,
            enabled,
            reason,
        } => {
            crate::client::set_mcp_server_enabled(endpoint.clone(), server_id, enabled, reason)
                .await
                .map_err(|err| redact_dashboard_metadata(&err.to_string()))?;
        }
    }
    fetch_mcp_servers(endpoint).await
}

async fn execute_approval_intent(
    intent: chat_tab::ChatIntent,
    responder: &dyn ApprovalResponder,
) -> Result<(), String> {
    let request = match intent {
        chat_tab::ChatIntent::Approve {
            approval_request_id,
            note,
        } => ApprovalResponseRequest {
            approval_request_id,
            decision: "approve".to_owned(),
            note,
        },
        chat_tab::ChatIntent::Deny {
            approval_request_id,
            note,
        } => ApprovalResponseRequest {
            approval_request_id,
            decision: "deny".to_owned(),
            note,
        },
        _ => return Err("approval dispatcher received a non-approval intent".to_owned()),
    };
    submit_approval_response(responder, request).await
}

async fn execute_existing_chat_session_intent(
    endpoint: String,
    session_id: String,
    intent: chat_tab::ChatIntent,
    approval_responder: &dyn ApprovalResponder,
) -> Result<(), String> {
    match intent {
        chat_tab::ChatIntent::SubmitPrompt {
            prompt_text,
            skill_names,
        } => {
            crate::client::ChatSessionDriver::new(endpoint.clone(), session_id.clone())
                .with_active_skills(skill_names)
                .submit_prompt(prompt_text)
                .await
                .map_err(|err| redact_dashboard_metadata(&err.to_string()))?;
        }
        chat_tab::ChatIntent::AttachDirect { skill_name } => {
            let current =
                crate::client::get_session_skill_state(endpoint.clone(), session_id.clone())
                    .await
                    .map_err(|error| redact_dashboard_metadata(&error.to_string()))?;
            crate::client::attach_session_skill(
                endpoint.clone(),
                crate::client::AttachSessionSkillRequest {
                    session_id: session_id.clone(),
                    skill_name,
                    expected_revision: current.revision,
                    operator_source: "operator_tui".to_owned(),
                },
            )
            .await
            .map_err(|error| redact_dashboard_metadata(&error.to_string()))?;
        }
        chat_tab::ChatIntent::Detach { skill_name } => {
            let current =
                crate::client::get_session_skill_state(endpoint.clone(), session_id.clone())
                    .await
                    .map_err(|error| redact_dashboard_metadata(&error.to_string()))?;
            crate::client::detach_session_skill(
                endpoint.clone(),
                crate::client::DetachSessionSkillRequest {
                    session_id: session_id.clone(),
                    skill_name,
                    expected_revision: current.revision,
                    operator_source: "operator_tui".to_owned(),
                },
            )
            .await
            .map_err(|error| redact_dashboard_metadata(&error.to_string()))?;
        }
        approval_intent @ (chat_tab::ChatIntent::Approve { .. }
        | chat_tab::ChatIntent::Deny { .. }) => {
            execute_approval_intent(approval_intent, approval_responder).await?;
        }
        chat_tab::ChatIntent::Interrupt => {
            crate::client::interrupt_session(endpoint.clone(), session_id.clone())
                .await
                .map_err(|err| redact_dashboard_metadata(&err.to_string()))?;
        }
        chat_tab::ChatIntent::Resume => {
            crate::client::resume_session(endpoint.clone(), session_id.clone())
                .await
                .map_err(|err| redact_dashboard_metadata(&err.to_string()))?;
        }
        chat_tab::ChatIntent::CancelLatestTask { task_id, note } => {
            crate::client::cancel_task(endpoint.clone(), task_id, note)
                .await
                .map_err(|err| redact_dashboard_metadata(&err.to_string()))?;
        }
        chat_tab::ChatIntent::RefreshSnapshot => {}
        chat_tab::ChatIntent::SwitchSession { .. } | chat_tab::ChatIntent::NewSession => {
            return Err("unsupported nested chat session intent".to_owned());
        }
    }

    Ok(())
}

async fn execute_chat_intent_with_responder(
    endpoint: String,
    current_session_id: Option<String>,
    intent: chat_tab::ChatIntent,
    approval_responder: &dyn ApprovalResponder,
) -> Result<ChatIntentOutcome, String> {
    let mut session_id = current_session_id;
    match intent {
        chat_tab::ChatIntent::SwitchSession {
            session_id: selected,
        } => {
            session_id = Some(selected);
        }
        chat_tab::ChatIntent::NewSession => {
            let started = crate::client::start_session(endpoint.clone())
                .await
                .map_err(|err| redact_dashboard_metadata(&err.to_string()))?;
            session_id = Some(started.session_id);
        }
        other => {
            let active_session_id = session_id
                .clone()
                .ok_or_else(|| "Chat session required".to_owned())?;
            execute_existing_chat_session_intent(
                endpoint.clone(),
                active_session_id.clone(),
                other,
                approval_responder,
            )
            .await?;
            session_id = Some(active_session_id);
        }
    }
    let session_id = session_id.ok_or_else(|| "Chat session required".to_owned())?;
    let snapshot =
        crate::client::fetch_chat_workflow_snapshot(endpoint.clone(), session_id.clone())
            .await
            .map_err(|err| redact_dashboard_metadata(&err.to_string()))?;
    let session_skill_state = crate::client::get_session_skill_state(endpoint, session_id.clone())
        .await
        .map_err(|err| redact_dashboard_metadata(&err.to_string()))?;
    Ok(ChatIntentOutcome {
        session_id,
        snapshot,
        session_skill_state,
    })
}

async fn execute_chat_intent(
    endpoint: String,
    current_session_id: Option<String>,
    intent: chat_tab::ChatIntent,
) -> Result<ChatIntentOutcome, String> {
    let responder = ProductionApprovalResponder::new(endpoint.clone());
    execute_chat_intent_with_responder(endpoint, current_session_id, intent, &responder).await
}

#[cfg(any(test, feature = "test-helpers"))]
pub async fn dispatch_pending_approval_with_responder_for_test(
    panels: &mut DashboardPanels,
    responder: &dyn ApprovalResponder,
) -> Result<(), String> {
    let Some(intent) = panels.take_chat_intent() else {
        return Ok(());
    };
    execute_approval_intent(intent, responder).await
}
#[cfg(any(test, feature = "test-helpers"))]
pub async fn dispatch_pending_chat_intent_for_test(
    endpoint: String,
    state: &mut DashboardState,
    panels: &mut DashboardPanels,
) -> anyhow::Result<()> {
    let Some(intent) = panels.take_chat_intent() else {
        return Ok(());
    };
    let outcome = execute_chat_intent(endpoint, state.session_id.clone(), intent)
        .await
        .map_err(|message| anyhow::anyhow!(message))?;
    let _ = panels.invalidate_chat_session_list();
    state.session_id = Some(outcome.session_id.clone());
    if panels.set_chat_snapshot(outcome.snapshot) {
        state.status_line = format!(
            "Chat session active: {}",
            redact_dashboard_metadata(&outcome.session_id)
        );
    }
    Ok(())
}

#[cfg(any(test, feature = "test-helpers"))]
pub async fn fetch_channel_review_snapshot_for_test(
    endpoint: String,
) -> anyhow::Result<channels_tab::ChannelReviewSnapshot> {
    fetch_channel_review_snapshot(endpoint)
        .await
        .map_err(|message| anyhow::anyhow!(message))
}

#[cfg(any(test, feature = "test-helpers"))]
pub async fn fetch_mcp_servers_for_test(
    endpoint: String,
) -> anyhow::Result<Vec<crate::client::McpServerOperatorSnapshot>> {
    fetch_mcp_servers(endpoint)
        .await
        .map_err(|message| anyhow::anyhow!(message))
}

#[cfg(any(test, feature = "test-helpers"))]
pub async fn dispatch_pending_channel_intent_for_test(
    endpoint: String,
    state: &mut DashboardState,
    panels: &mut DashboardPanels,
) -> anyhow::Result<()> {
    let Some(intent) = panels.take_channel_intent() else {
        return Ok(());
    };
    let snapshot = execute_channel_intent(endpoint, intent)
        .await
        .map_err(|message| anyhow::anyhow!(message))?;
    panels.set_channels_snapshot(snapshot);
    state.status_line = "Channel intent applied".to_owned();
    Ok(())
}

#[cfg(any(test, feature = "test-helpers"))]
pub async fn dispatch_pending_mcp_intent_for_test(
    endpoint: String,
    state: &mut DashboardState,
    panels: &mut DashboardPanels,
) -> anyhow::Result<()> {
    let Some(intent) = panels.take_mcp_intent() else {
        return Ok(());
    };

    if let mcp_tab::McpIntent::InspectAuthorization { server_id } = &intent {
        let authorization = fetch_mcp_authorization_status(endpoint.clone(), server_id.clone())
            .await
            .map_err(|message| anyhow::anyhow!(message))?;
        panels.set_mcp_authorization_status(authorization);
    }

    let servers = execute_mcp_intent(endpoint, intent)
        .await
        .map_err(|message| anyhow::anyhow!(message))?;
    panels.set_mcp_servers(servers);
    state.status_line = "MCP intent applied".to_owned();
    Ok(())
}

#[cfg(any(test, feature = "test-helpers"))]
pub async fn watch_chat_until_event_for_test(
    endpoint: String,
    session_id: String,
    mut after_sequence_no: u64,
    event_type: String,
    state: &mut DashboardState,
    panels: &mut DashboardPanels,
) -> anyhow::Result<u64> {
    for _ in 0..80 {
        let batch = crate::client::watch_chat_runtime_events(
            endpoint.clone(),
            session_id.clone(),
            after_sequence_no,
            64,
            16,
        )
        .await?;
        let saw_event = batch.iter().any(|event| event.event_type == event_type);
        let saw_terminal = batch.iter().any(|event| {
            matches!(
                event.event_type.as_str(),
                "AssistantTurnCompleted" | "ApprovalRequired"
            ) || (event.event_type == "TaskStateChanged"
                && event.payload_json.contains("\"to_state\":\"COMPLETED\""))
                || event.payload_json.contains("\"to_state\":\"FAILED\"")
                || event.payload_json.contains("\"to_state\":\"CANCELED\"")
        });
        after_sequence_no = batch
            .last()
            .map(|event| event.sequence_no)
            .unwrap_or(after_sequence_no);
        panels.apply_chat_runtime_events(batch);
        if saw_terminal {
            let snapshot =
                crate::client::fetch_chat_workflow_snapshot(endpoint.clone(), session_id.clone())
                    .await?;
            after_sequence_no = after_sequence_no.max(snapshot.session.runtime_event_count);
            panels.set_chat_snapshot(snapshot);
        }
        if saw_event {
            state.status_line = format!("observed event: {event_type}");
            return Ok(after_sequence_no);
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    Err(anyhow::anyhow!(
        "timed out waiting for Dashboard Chat event {event_type}"
    ))
}

fn schedule_dashboard_data_refresh(
    state: &DashboardState,
    panels: &mut DashboardPanels,
    refresh: &mut DashboardRefreshState,
    tx: &tokio::sync::mpsc::UnboundedSender<DashboardDataEvent>,
) {
    if state.active_tab != DashboardTab::Chat && refresh.chat_watch_task.is_some() {
        stop_chat_watch_task(refresh);
        let _ = panels.mark_chat_watch_in_flight(false);
    }

    const CATALOG_TTL: std::time::Duration = std::time::Duration::from_secs(30);

    if state.active_tab == DashboardTab::Status
        && panels.status_refresh_requested()
        && !refresh.status_in_flight
    {
        refresh.status_in_flight = true;
        let _ = panels.mark_status_refresh_attempted();
        let endpoint = state.endpoint.clone();
        let status_tx = tx.clone();
        tokio::spawn(async move {
            let result = crate::client::fetch_status_snapshot(endpoint)
                .await
                .map_err(|err| redact_dashboard_metadata(&err.to_string()));
            let _ = status_tx.send(DashboardDataEvent::Status(result));
        });
        // Reset TTL so catalog is re-fetched on next scheduled or manual refresh cycle
        refresh.last_catalog_fetch = None;
    }

    let catalog_ttl_expired = refresh
        .last_catalog_fetch
        .map_or(true, |t| t.elapsed() >= CATALOG_TTL);
    if state.active_tab == DashboardTab::Status
        && catalog_ttl_expired
        && !refresh.skill_catalog_in_flight
    {
        refresh.skill_catalog_in_flight = true;
        let endpoint = state.endpoint.clone();
        let catalog_tx = tx.clone();
        tokio::spawn(async move {
            let result = crate::client::list_skill_catalog(endpoint, false)
                .await
                .map_err(|err| redact_dashboard_metadata(&err.to_string()));
            let _ = catalog_tx.send(DashboardDataEvent::SkillCatalog(result));
        });
    }

    if state.active_tab == DashboardTab::Tasks
        && panels.tasks_refresh_requested()
        && !refresh.tasks_in_flight
    {
        refresh.tasks_in_flight = true;
        let _ = panels.mark_tasks_refresh_attempted();
        let endpoint = state.endpoint.clone();
        let tx = tx.clone();
        tokio::spawn(async move {
            let result = crate::client::fetch_tasks_snapshot(endpoint)
                .await
                .map_err(|err| redact_dashboard_metadata(&err.to_string()));
            let _ = tx.send(DashboardDataEvent::Tasks(result));
        });
    }

    if state.active_tab == DashboardTab::Chat {
        if !refresh.chat_skill_catalog_loaded && !refresh.chat_skill_catalog_in_flight {
            refresh.chat_skill_catalog_in_flight = true;
            let endpoint = state.endpoint.clone();
            let tx = tx.clone();
            tokio::spawn(async move {
                let result = crate::client::list_skill_packages(endpoint)
                    .await
                    .map(|packages| {
                        packages
                            .into_iter()
                            .filter(|package| package.is_attachable)
                            .map(|package| package.name)
                            .collect::<Vec<_>>()
                    })
                    .map_err(|err| redact_dashboard_metadata(&err.to_string()));
                let _ = tx.send(DashboardDataEvent::ChatSkillCatalog(result));
            });
        }

        let chat_sidebar_needs_list = panels.chat_sidebar_refresh_requested()
            && !refresh.chat_session_list_in_flight
            && refresh
                .last_chat_session_list_attempt
                .map(|attempt| attempt.elapsed() >= std::time::Duration::from_secs(2))
                .unwrap_or(true);
        if chat_sidebar_needs_list {
            refresh.chat_session_list_in_flight = true;
            refresh.last_chat_session_list_attempt = Some(std::time::Instant::now());
            let endpoint = state.endpoint.clone();
            let tx = tx.clone();
            tokio::spawn(async move {
                let result = crate::client::list_sessions(endpoint, 50, None)
                    .await
                    .map(|snapshot| snapshot.items)
                    .map_err(|err| redact_dashboard_metadata(&err.to_string()));
                let _ = tx.send(DashboardDataEvent::ChatSessionList(result));
            });
        }

        if !refresh.chat_intent_in_flight {
            if let Some(intent) = panels.take_chat_intent() {
                refresh.chat_intent_in_flight = true;
                let endpoint = state.endpoint.clone();
                let current_session_id = state.session_id.clone();
                let tx = tx.clone();
                tokio::spawn(async move {
                    let result = execute_chat_intent(endpoint, current_session_id, intent).await;
                    let _ = tx.send(DashboardDataEvent::ChatIntent(result));
                });
                return;
            }
        }

        if let Some(session_id) = state.session_id.clone() {
            if !refresh.chat_snapshot_in_flight && panels.chat_snapshot_requested() {
                refresh.chat_snapshot_in_flight = true;
                let _ = panels.mark_chat_snapshot_attempted();
                let endpoint = state.endpoint.clone();
                let tx = tx.clone();
                let session_id = session_id.clone();
                tokio::spawn(async move {
                    let result = crate::client::fetch_chat_workflow_snapshot(endpoint, session_id)
                        .await
                        .map_err(|err| redact_dashboard_metadata(&err.to_string()));
                    let _ = tx.send(DashboardDataEvent::ChatSnapshot(result));
                });
            }

            let requested_mode = state.chat_event_mode;
            let needs_new_watch_task = panels.chat_watch_requested()
                && (refresh.chat_watch_task.is_none()
                    || refresh.chat_watch_task_session_id.as_deref() != Some(session_id.as_str())
                    || refresh.chat_watch_task_requested_mode != Some(requested_mode));

            if needs_new_watch_task {
                stop_chat_watch_task(refresh);
                refresh.chat_watch_in_flight = true;
                refresh.chat_watch_task_session_id = Some(session_id.clone());
                refresh.chat_watch_task_requested_mode = Some(requested_mode);
                let _ = panels.mark_chat_watch_in_flight(true);
                let _ = panels.mark_chat_watch_attempted();
                let endpoint = state.endpoint.clone();
                let after_sequence_no = panels.chat_latest_sequence_no().unwrap_or(0);
                let tx = tx.clone();
                refresh.chat_watch_task = Some(tokio::spawn(async move {
                    let watched_session_id = session_id.clone();
                    let mut watcher = match crate::client::chat_event_watcher(
                        endpoint,
                        session_id,
                        after_sequence_no,
                        crate::client::ChatEventLoopConfig {
                            event_mode: requested_mode,
                            replay_limit: 64,
                            batch_limit: 16,
                            ..Default::default()
                        },
                    )
                    .await
                    {
                        Ok(watcher) => watcher,
                        Err(err) => {
                            let _ = tx.send(DashboardDataEvent::ChatRuntimeBatch {
                                session_id: watched_session_id,
                                result: Err(redact_dashboard_metadata(&err.to_string())),
                            });
                            return;
                        }
                    };

                    loop {
                        let result = watcher
                            .next_batch()
                            .await
                            .map_err(|err| redact_dashboard_metadata(&err.to_string()));
                        let should_continue = result.is_ok();
                        if tx
                            .send(DashboardDataEvent::ChatRuntimeBatch {
                                session_id: watched_session_id.clone(),
                                result,
                            })
                            .is_err()
                        {
                            break;
                        }
                        if !should_continue {
                            break;
                        }
                    }
                }));
            }
        }
    }

    if state.active_tab == DashboardTab::Skills {
        let _ = panels.sync_skills_chat_context(state.session_id.clone());
        if !refresh.session_skill_state_in_flight {
            if let Some(session_id) = panels.skills_session_state_request() {
                refresh.session_skill_state_in_flight = true;
                let endpoint = state.endpoint.clone();
                let tx = tx.clone();
                tokio::spawn(async move {
                    let result = crate::client::get_session_skill_state(endpoint, session_id)
                        .await
                        .map_err(|error| redact_dashboard_metadata(&error.to_string()));
                    let _ = tx.send(DashboardDataEvent::SessionSkillState(result));
                });
            }
        }
        if let Some(intent) = panels.take_skills_intent() {
            match intent {
                skills_tab::SkillsIntent::RefreshCatalog {
                    refresh: force_refresh,
                } if !refresh.skills_catalog_in_flight => {
                    refresh.skills_catalog_in_flight = true;
                    let endpoint = state.endpoint.clone();
                    let tx = tx.clone();
                    tokio::spawn(async move {
                        let result = crate::client::list_skill_catalog(endpoint, force_refresh)
                            .await
                            .map_err(|err| redact_dashboard_metadata(&err.to_string()));
                        let _ = tx.send(DashboardDataEvent::SkillsCatalog(result));
                    });
                }
                skills_tab::SkillsIntent::PreviewRecommendation {
                    workspace_id,
                    prompt_preview,
                    active_skill_names,
                } if !refresh.skills_recommendation_in_flight => {
                    refresh.skills_recommendation_in_flight = true;
                    let endpoint = state.endpoint.clone();
                    let tx = tx.clone();
                    tokio::spawn(async move {
                        let request = crate::client::PreviewSkillDailyPlanRequest {
                            workspace_id,
                            focus_skill_name: None,
                            prompt_preview: Some(prompt_preview),
                            active_skill_names,
                            limit: 20,
                        };
                        let result = crate::client::preview_skill_daily_plan(endpoint, request)
                            .await
                            .map_err(|err| redact_dashboard_metadata(&err.to_string()));
                        let _ = tx.send(DashboardDataEvent::SkillsRecommendationPlan(result));
                    });
                }
                skills_tab::SkillsIntent::PreviewFocus {
                    workspace_id,
                    skill_name,
                    active_skill_names,
                } if refresh.skills_focus_in_flight_for.is_none() => {
                    refresh.skills_focus_in_flight_for = Some(skill_name.clone());
                    let endpoint = state.endpoint.clone();
                    let tx = tx.clone();
                    tokio::spawn(async move {
                        let request = crate::client::PreviewSkillDailyPlanRequest {
                            workspace_id,
                            focus_skill_name: Some(skill_name.clone()),
                            prompt_preview: None,
                            active_skill_names,
                            limit: 1,
                        };
                        let result = crate::client::preview_skill_daily_plan(endpoint, request)
                            .await
                            .map_err(|err| redact_dashboard_metadata(&err.to_string()));
                        let _ = tx.send(DashboardDataEvent::SkillsFocusPlan { skill_name, result });
                    });
                }
                skills_tab::SkillsIntent::AttachDirect {
                    session_id,
                    skill_name,
                } => {
                    refresh.session_skill_state_in_flight = true;
                    let endpoint = state.endpoint.clone();
                    let tx = tx.clone();
                    tokio::spawn(async move {
                        let result = async {
                            let current = crate::client::get_session_skill_state(
                                endpoint.clone(),
                                session_id.clone(),
                            )
                            .await?;
                            let mutation = crate::client::attach_session_skill(
                                endpoint,
                                crate::client::AttachSessionSkillRequest {
                                    session_id,
                                    skill_name,
                                    expected_revision: current.revision,
                                    operator_source: "operator_tui".to_owned(),
                                },
                            )
                            .await?;
                            Ok::<_, zen_agent_client::ClientError>(mutation.state)
                        }
                        .await
                        .map_err(|error| redact_dashboard_metadata(&error.to_string()));
                        let _ = tx.send(DashboardDataEvent::SessionSkillState(result));
                    });
                }
                skills_tab::SkillsIntent::Preview {
                    session_id,
                    skill_name,
                } => {
                    refresh.session_skill_state_in_flight = true;
                    let endpoint = state.endpoint.clone();
                    let tx = tx.clone();
                    tokio::spawn(async move {
                        let result = crate::client::preview_skill_for_session(
                            endpoint,
                            crate::client::PreviewSkillForSessionRequest {
                                session_id,
                                skill_name,
                                intent_summary: None,
                            },
                        )
                        .await
                        .map_err(|error| redact_dashboard_metadata(&error.to_string()));
                        let _ = tx.send(DashboardDataEvent::SessionSkillPreview(result));
                    });
                }
                skills_tab::SkillsIntent::ResolveProposal {
                    session_id,
                    proposal_id,
                    accept,
                } => {
                    refresh.session_skill_state_in_flight = true;
                    let endpoint = state.endpoint.clone();
                    let tx = tx.clone();
                    tokio::spawn(async move {
                        let result = async {
                            let current = crate::client::get_session_skill_state(
                                endpoint.clone(),
                                session_id.clone(),
                            )
                            .await?;
                            let mutation = crate::client::resolve_skill_attachment_proposal(
                                endpoint,
                                crate::client::ResolveSkillAttachmentProposalRequest {
                                    session_id,
                                    proposal_id,
                                    decision: if accept { "accept" } else { "reject" }.to_owned(),
                                    expected_revision: current.revision,
                                    operator_source: "operator_tui".to_owned(),
                                },
                            )
                            .await?;
                            Ok::<_, zen_agent_client::ClientError>(mutation.state)
                        }
                        .await
                        .map_err(|error| redact_dashboard_metadata(&error.to_string()));
                        let _ = tx.send(DashboardDataEvent::SessionSkillState(result));
                    });
                }
                skills_tab::SkillsIntent::Detach {
                    session_id,
                    skill_name,
                } => {
                    refresh.session_skill_state_in_flight = true;
                    let endpoint = state.endpoint.clone();
                    let tx = tx.clone();
                    tokio::spawn(async move {
                        let result = async {
                            let current = crate::client::get_session_skill_state(
                                endpoint.clone(),
                                session_id.clone(),
                            )
                            .await?;
                            let mutation = crate::client::detach_session_skill(
                                endpoint,
                                crate::client::DetachSessionSkillRequest {
                                    session_id,
                                    skill_name,
                                    expected_revision: current.revision,
                                    operator_source: "operator_tui".to_owned(),
                                },
                            )
                            .await?;
                            Ok::<_, zen_agent_client::ClientError>(mutation.state)
                        }
                        .await
                        .map_err(|error| redact_dashboard_metadata(&error.to_string()));
                        let _ = tx.send(DashboardDataEvent::SessionSkillState(result));
                    });
                }
                skills_tab::SkillsIntent::RecordFeedback(feedback)
                    if !refresh.skills_feedback_in_flight =>
                {
                    refresh.skills_feedback_in_flight = true;
                    let endpoint = state.endpoint.clone();
                    let tx = tx.clone();
                    tokio::spawn(async move {
                        let skill_name = feedback.stable_skill_name.clone();
                        let occurred_at = time::OffsetDateTime::now_utc()
                            .format(&time::format_description::well_known::Rfc3339)
                            .map_err(|err| err.to_string());
                        let result = match occurred_at {
                            Ok(occurred_at) => crate::client::record_explicit_skill_feedback(
                                endpoint,
                                crate::client::RecordExplicitSkillFeedbackRequest {
                                    workspace_id: feedback.workspace_id,
                                    request_id: format!("skill-feedback:{}", uuid::Uuid::new_v4()),
                                    stable_skill_name: feedback.stable_skill_name,
                                    lifecycle_version_id: feedback.lifecycle_version_id,
                                    session_id: None,
                                    task_id: None,
                                    choice: feedback.choice,
                                    occurred_at,
                                },
                            )
                            .await
                            .map_err(|err| redact_dashboard_metadata(&err.to_string())),
                            Err(message) => Err(message),
                        };
                        let _ = tx.send(DashboardDataEvent::SkillsFeedback { skill_name, result });
                    });
                }
                _ => {}
            }
        }
    }
    if state.active_tab == DashboardTab::Channels {
        if !refresh.channel_intent_in_flight {
            if let Some(intent) = panels.take_channel_intent() {
                refresh.channel_intent_in_flight = true;
                let endpoint = state.endpoint.clone();
                let tx = tx.clone();
                tokio::spawn(async move {
                    let result = execute_channel_intent(endpoint, intent).await;
                    let _ = tx.send(DashboardDataEvent::ChannelIntent(result));
                });
                return;
            }
        }

        if panels.channels_refresh_requested() && !refresh.channels_in_flight {
            refresh.channels_in_flight = true;
            let _ = panels.mark_channels_refresh_attempted();
            let endpoint = state.endpoint.clone();
            let tx = tx.clone();
            tokio::spawn(async move {
                let result = fetch_channel_review_snapshot(endpoint).await;
                let _ = tx.send(DashboardDataEvent::ChannelsSnapshot(result));
            });
        }
    }

    if state.active_tab == DashboardTab::Mcp {
        if !refresh.mcp_intent_in_flight && !refresh.mcp_authorization_in_flight {
            if let Some(intent) = panels.take_mcp_intent() {
                let endpoint = state.endpoint.clone();
                let tx = tx.clone();
                match intent {
                    mcp_tab::McpIntent::InspectAuthorization { server_id } => {
                        refresh.mcp_authorization_in_flight = true;
                        tokio::spawn(async move {
                            let result = fetch_mcp_authorization_status(endpoint, server_id).await;
                            let _ = tx.send(DashboardDataEvent::McpAuthorization(result));
                        });
                    }
                    other => {
                        refresh.mcp_intent_in_flight = true;
                        tokio::spawn(async move {
                            let result = execute_mcp_intent(endpoint, other).await;
                            let _ = tx.send(DashboardDataEvent::McpIntent(result));
                        });
                    }
                }
                return;
            }
        }

        if panels.mcp_refresh_requested() && !refresh.mcp_servers_in_flight {
            refresh.mcp_servers_in_flight = true;
            let _ = panels.mark_mcp_refresh_attempted();
            let endpoint = state.endpoint.clone();
            let tx = tx.clone();
            tokio::spawn(async move {
                let result = fetch_mcp_servers(endpoint).await;
                let _ = tx.send(DashboardDataEvent::McpServers(result));
            });
        }
    }

    if state.active_tab == DashboardTab::Diagnostics
        && panels.diagnostics_refresh_requested()
        && !refresh.diagnostics_in_flight
    {
        let Some(filters) = panels.diagnostics_filters() else {
            return;
        };
        refresh.diagnostics_in_flight = true;
        let _ = panels.mark_diagnostics_refresh_attempted();
        let endpoint = state.endpoint.clone();
        let tx = tx.clone();
        let session_id = filters.session_id.or_else(|| state.session_id.clone());
        tokio::spawn(async move {
            let result = crate::client::fetch_aggregated_diagnostics(
                endpoint,
                session_id,
                filters.goal_id,
                filters.channel_adapter_id,
                filters.limit,
            )
            .await
            .map_err(|err| redact_dashboard_metadata(&err.to_string()));
            let _ = tx.send(DashboardDataEvent::DiagnosticsSnapshot(result));
        });
    }
}

pub fn drain_dashboard_data_events(
    state: &mut DashboardState,
    panels: &mut DashboardPanels,
    refresh: &mut DashboardRefreshState,
    rx: &mut tokio::sync::mpsc::UnboundedReceiver<DashboardDataEvent>,
) {
    while let Ok(event) = rx.try_recv() {
        match event {
            DashboardDataEvent::Status(Ok(snapshot)) => {
                refresh.status_in_flight = false;
                if panels.set_status_snapshot(snapshot) {
                    state.status_line = "Status refreshed".to_owned();
                }
            }
            DashboardDataEvent::Status(Err(message)) => {
                refresh.status_in_flight = false;
                state.status_line = format!("Status refresh failed: {message}");
            }
            DashboardDataEvent::SkillCatalog(Ok(catalog)) => {
                refresh.skill_catalog_in_flight = false;
                refresh.last_catalog_fetch = Some(std::time::Instant::now());
                let skill_count = catalog.entries.len();
                if panels.set_skill_catalog(catalog) {
                    state.status_line = format!("Skill catalog loaded: {skill_count}");
                }
            }
            DashboardDataEvent::SkillCatalog(Err(message)) => {
                refresh.skill_catalog_in_flight = false;
                panels.set_catalog_error(message.clone());
                state.status_line = format!("Skill catalog load failed: {message}");
            }
            DashboardDataEvent::SkillsCatalog(Ok(catalog)) => {
                refresh.skills_catalog_in_flight = false;
                let count = catalog.entries.len();
                panels.set_skills_catalog(catalog);
                state.status_line = format!("Skills catalog loaded: {count}");
            }
            DashboardDataEvent::SkillsCatalog(Err(message)) => {
                refresh.skills_catalog_in_flight = false;
                panels.set_skills_catalog_error(message.clone());
                state.status_line = format!("Skills catalog failed: {message}");
            }
            DashboardDataEvent::SkillsRecommendationPlan(Ok(plan)) => {
                refresh.skills_recommendation_in_flight = false;
                panels.set_skills_recommendation_plan(plan);
                state.status_line = "Skills recommendations loaded".to_owned();
            }
            DashboardDataEvent::SkillsRecommendationPlan(Err(message)) => {
                refresh.skills_recommendation_in_flight = false;
                panels.set_skills_plan_error(None, message.clone());
                state.status_line = format!("Skills recommendation failed: {message}");
            }
            DashboardDataEvent::SkillsFocusPlan {
                skill_name,
                result: Ok(plan),
            } => {
                refresh.skills_focus_in_flight_for = None;
                panels.set_skills_focus_plan(skill_name, plan);
                state.status_line = "Skill detail loaded".to_owned();
            }
            DashboardDataEvent::SkillsFocusPlan {
                skill_name,
                result: Err(message),
            } => {
                refresh.skills_focus_in_flight_for = None;
                panels.set_skills_plan_error(Some(skill_name), message.clone());
                state.status_line = format!("Skill detail failed: {message}");
            }
            DashboardDataEvent::SkillsUse {
                skill_name,
                result: Ok(()),
            } => {
                let _ = panels.sync_skills_chat_context(state.session_id.clone());
                state.status_line = format!(
                    "Skill active in current Chat: {}",
                    redact_dashboard_metadata(&skill_name)
                );
            }
            DashboardDataEvent::SkillsUse {
                skill_name: _,
                result: Err(message),
            } => {
                state.status_line = format!("Skill use failed: {message}");
            }
            DashboardDataEvent::SessionSkillState(Ok(snapshot)) => {
                refresh.session_skill_state_in_flight = false;
                let revision = snapshot.revision;
                panels.apply_session_skill_state(snapshot);
                let _ = panels.sync_skills_chat_context(state.session_id.clone());
                state.status_line = format!("Session skills refreshed at revision {revision}");
            }
            DashboardDataEvent::SessionSkillState(Err(message)) => {
                refresh.session_skill_state_in_flight = false;
                state.status_line = format!("Session skills failed: {message}");
            }
            DashboardDataEvent::SessionSkillPreview(Ok(snapshot)) => {
                refresh.session_skill_state_in_flight = false;
                let summary = snapshot.human_summary.clone();
                panels.apply_session_skill_preview(snapshot);
                state.status_line = redact_dashboard_metadata(&summary);
            }
            DashboardDataEvent::SessionSkillPreview(Err(message)) => {
                refresh.session_skill_state_in_flight = false;
                state.status_line = format!("Skill preview failed: {message}");
            }
            DashboardDataEvent::SkillsFeedback {
                skill_name,
                result: Ok(snapshot),
            } => {
                refresh.skills_feedback_in_flight = false;
                panels.set_skills_feedback_result(skill_name.clone(), snapshot);
                state.status_line = format!(
                    "Skill feedback recorded: {}",
                    redact_dashboard_metadata(&skill_name)
                );
            }
            DashboardDataEvent::SkillsFeedback {
                skill_name: _,
                result: Err(message),
            } => {
                refresh.skills_feedback_in_flight = false;
                panels.set_skills_feedback_error(message.clone());
                state.status_line = format!("Skill feedback failed: {message}");
            }
            DashboardDataEvent::Tasks(Ok(tasks)) => {
                refresh.tasks_in_flight = false;
                let task_count = tasks.len();
                if panels.set_tasks(tasks) {
                    state.status_line = format!("Tasks loaded: {task_count}");
                }
            }
            DashboardDataEvent::Tasks(Err(message)) => {
                refresh.tasks_in_flight = false;
                state.status_line = format!("Tasks load failed: {message}");
            }
            DashboardDataEvent::ChatSnapshot(Ok(snapshot)) => {
                refresh.chat_snapshot_in_flight = false;
                if panels.set_chat_snapshot(snapshot) {
                    state.status_line = "Chat snapshot loaded".to_owned();
                }
            }
            DashboardDataEvent::ChatSnapshot(Err(message)) => {
                refresh.chat_snapshot_in_flight = false;
                state.status_line = format!("Chat snapshot failed: {message}");
            }
            DashboardDataEvent::ChatRuntimeBatch {
                session_id,
                result: Ok(batch),
            } => {
                let event_count = batch.events.len();
                let notice = batch.notice.clone();
                if state.session_id.as_deref() != Some(session_id.as_str()) {
                    let _ = panels.mark_chat_watch_in_flight(false);
                    continue;
                }
                let _ = panels.apply_chat_runtime_events(batch.events);
                if let Some(notice) = notice {
                    if refresh.last_chat_stream_fallback_session_id.as_deref()
                        != Some(session_id.as_str())
                    {
                        refresh.last_chat_stream_fallback_session_id = Some(session_id.clone());
                        state.status_line = format!(
                            "Chat stream fallback: {}",
                            redact_dashboard_metadata(&notice.message)
                        );
                    }
                }
                if event_count > 0 {
                    let _ = panels.mark_chat_watch_succeeded();
                }
            }
            DashboardDataEvent::ChatRuntimeBatch {
                session_id,
                result: Err(message),
            } => {
                stop_chat_watch_task(refresh);
                let _ = panels.mark_chat_watch_in_flight(false);
                if state.session_id.as_deref() == Some(session_id.as_str()) {
                    state.status_line = format!("Chat watch failed: {message}");
                }
            }
            DashboardDataEvent::ChatIntent(Ok(outcome)) => {
                refresh.chat_intent_in_flight = false;
                let _ = panels.invalidate_chat_session_list();
                let previous_session_id = state.session_id.clone();
                state.session_id = Some(outcome.session_id.clone());
                panels.apply_session_skill_state(outcome.session_skill_state.clone());
                if previous_session_id.as_deref() != Some(outcome.session_id.as_str()) {
                    stop_chat_watch_task(refresh);
                    refresh.last_chat_stream_fallback_session_id = None;
                    let _ = panels.mark_chat_watch_in_flight(false);
                }
                if panels.set_chat_snapshot(outcome.snapshot) {
                    let _ = panels.sync_skills_chat_context(state.session_id.clone());
                    state.status_line = format!(
                        "Chat session active: {}",
                        redact_dashboard_metadata(&outcome.session_id)
                    );
                }
            }
            DashboardDataEvent::ChatIntent(Err(message)) => {
                refresh.chat_intent_in_flight = false;
                state.status_line = format!("Chat intent failed: {message}");
            }
            DashboardDataEvent::ChatSessionList(Ok(items)) => {
                refresh.chat_session_list_in_flight = false;
                if panels.apply_chat_session_list(items) {
                    state.status_line = "Chat sessions loaded".to_owned();
                }
            }
            DashboardDataEvent::ChatSessionList(Err(message)) => {
                refresh.chat_session_list_in_flight = false;
                state.status_line = format!("Chat sessions load failed: {message}");
            }
            DashboardDataEvent::ChatSkillCatalog(Ok(names)) => {
                refresh.chat_skill_catalog_in_flight = false;
                refresh.chat_skill_catalog_loaded = true;
                if panels.apply_chat_skill_catalog(names) {
                    state.status_line = "Chat skill catalog loaded".to_owned();
                }
            }
            DashboardDataEvent::ChatSkillCatalog(Err(message)) => {
                refresh.chat_skill_catalog_in_flight = false;
                refresh.chat_skill_catalog_loaded = true;
                state.status_line = format!("Chat skill catalog unavailable: {message}");
            }
            DashboardDataEvent::ChannelsSnapshot(Ok(snapshot)) => {
                refresh.channels_in_flight = false;
                if panels.set_channels_snapshot(snapshot) {
                    state.status_line = "Channels snapshot loaded".to_owned();
                }
            }
            DashboardDataEvent::ChannelsSnapshot(Err(message)) => {
                refresh.channels_in_flight = false;
                state.status_line = format!("Channels snapshot failed: {message}");
            }
            DashboardDataEvent::ChannelIntent(Ok(snapshot)) => {
                refresh.channel_intent_in_flight = false;
                if panels.set_channels_snapshot(snapshot) {
                    state.status_line = "Channel intent applied".to_owned();
                }
            }
            DashboardDataEvent::ChannelIntent(Err(message)) => {
                refresh.channel_intent_in_flight = false;
                state.status_line = format!("Channel intent failed: {message}");
            }
            DashboardDataEvent::McpServers(Ok(servers)) => {
                refresh.mcp_servers_in_flight = false;
                let server_count = servers.len();
                if panels.set_mcp_servers(servers) {
                    state.status_line = format!("MCP servers loaded: {server_count}");
                }
            }
            DashboardDataEvent::McpServers(Err(message)) => {
                refresh.mcp_servers_in_flight = false;
                state.status_line = format!("MCP servers load failed: {message}");
            }
            DashboardDataEvent::McpAuthorization(Ok(authorization)) => {
                refresh.mcp_authorization_in_flight = false;
                if panels.set_mcp_authorization_status(authorization) {
                    state.status_line = "MCP authorization loaded".to_owned();
                }
            }
            DashboardDataEvent::McpAuthorization(Err(message)) => {
                refresh.mcp_authorization_in_flight = false;
                state.status_line = format!("MCP authorization failed: {message}");
            }
            DashboardDataEvent::McpIntent(Ok(servers)) => {
                refresh.mcp_intent_in_flight = false;
                if panels.set_mcp_servers(servers) {
                    state.status_line = "MCP intent applied".to_owned();
                }
            }
            DashboardDataEvent::McpIntent(Err(message)) => {
                refresh.mcp_intent_in_flight = false;
                state.status_line = format!("MCP intent failed: {message}");
            }
            DashboardDataEvent::DiagnosticsSnapshot(Ok(snapshot)) => {
                refresh.diagnostics_in_flight = false;
                if panels.set_diagnostics_snapshot(snapshot) {
                    state.status_line = "Diagnostics snapshot loaded".to_owned();
                }
            }
            DashboardDataEvent::DiagnosticsSnapshot(Err(message)) => {
                refresh.diagnostics_in_flight = false;
                state.status_line = format!("Diagnostics load failed: {message}");
            }
        }
    }
}

pub async fn run_dashboard(
    endpoint: String,
    initial_tab: DashboardTab,
    session_id: Option<String>,
    skill_names: Vec<String>,
    chat_event_mode: crate::client::ChatEventMode,
) -> anyhow::Result<()> {
    use crossterm::event::{self, DisableBracketedPaste, EnableBracketedPaste, Event};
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
        bracketed_paste_enabled: bool,
    }

    impl TerminalGuard {
        fn new() -> Self {
            Self {
                raw_enabled: false,
                alternate_entered: false,
                bracketed_paste_enabled: false,
            }
        }
    }

    impl Drop for TerminalGuard {
        fn drop(&mut self) {
            let mut stdout = stdout();
            if self.bracketed_paste_enabled {
                let _ = execute!(stdout, DisableBracketedPaste);
            }
            if self.alternate_entered {
                let _ = execute!(stdout, LeaveAlternateScreen);
            }
            if self.raw_enabled {
                let _ = disable_raw_mode();
            }
        }
    }

    let session_id = resolve_dashboard_session_id(endpoint.clone(), session_id).await;
    let mut state = DashboardState::new(endpoint, initial_tab, session_id.clone())
        .with_chat_event_mode(chat_event_mode);
    let mut panels = DashboardPanels::operator_m5(session_id.clone(), skill_names);
    let (data_tx, mut data_rx) = tokio::sync::mpsc::unbounded_channel();
    let mut refresh = DashboardRefreshState::default();
    if let Some(panel) = panels.panel_mut(state.active_tab) {
        panel.on_focus();
    }
    let mut guard = TerminalGuard::new();

    enable_raw_mode()?;
    guard.raw_enabled = true;
    let mut stdout = stdout();
    execute!(stdout, EnterAlternateScreen)?;
    guard.alternate_entered = true;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;
    guard.bracketed_paste_enabled = execute!(terminal.backend_mut(), EnableBracketedPaste).is_ok();

    let result: anyhow::Result<()> = async {
        loop {
            drain_dashboard_data_events(&mut state, &mut panels, &mut refresh, &mut data_rx);
            schedule_dashboard_data_refresh(&state, &mut panels, &mut refresh, &data_tx);

            let terminal_size = terminal.size()?;
            let render_context =
                DashboardRenderContext::new(terminal_size.width, terminal_size.height);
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
                match event::read()? {
                    Event::Key(key) => match handle_dashboard_key_with_context(
                        &mut state,
                        &mut panels,
                        key,
                        render_context,
                    ) {
                        DashboardAction::Quit => break,
                        DashboardAction::None
                        | DashboardAction::SwitchTab(_)
                        | DashboardAction::ToggleHelp
                        | DashboardAction::CloseHelp => {}
                    },
                    Event::Paste(text) => {
                        if state.active_tab == DashboardTab::Chat {
                            let _ = panels.paste_into_active_chat_composer(&text);
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }
    .await;

    if guard.bracketed_paste_enabled {
        let _ = execute!(terminal.backend_mut(), DisableBracketedPaste);
        guard.bracketed_paste_enabled = false;
    }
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
    Skills,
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
            DashboardTabArg::Skills => DashboardTab::Skills,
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

async fn resolve_dashboard_session_id(
    endpoint: String,
    explicit_session_id: Option<String>,
) -> Option<String> {
    if let Some(session_id) = explicit_session_id.filter(|value| !value.trim().is_empty()) {
        return Some(session_id);
    }
    match crate::client::list_sessions(endpoint, 1, None).await {
        Ok(listed) => listed.items.into_iter().next().map(|item| item.session_id),
        Err(_) => None,
    }
}
