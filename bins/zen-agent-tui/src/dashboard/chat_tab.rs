use super::session_sidebar::{render_session_sidebar_lines, SessionSidebarState};
use super::{DashboardRenderContext, DashboardState, DashboardTab, DashboardTabPanel, TabAction};
use crate::{handle_interactive_key_event, ui, InteractiveKeyAction};
use crossterm::event::KeyEvent;
use std::time::{Duration, Instant};

const CHAT_RETRY_INTERVAL: Duration = Duration::from_secs(2);
pub(crate) const CHAT_TAB_TRANSCRIPT_VISIBLE_LINES: usize = 12;
fn bounded_prompt_preview(prompt: &str) -> Option<String> {
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut output = String::new();
    for ch in trimmed.chars().take(4096) {
        if output.len() + ch.len_utf8() > 4096 {
            break;
        }
        output.push(ch);
    }
    (!output.is_empty()).then_some(output)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatIntent {
    SubmitPrompt {
        prompt_text: String,
        skill_names: Vec<String>,
    },
    AttachDirect {
        skill_name: String,
    },
    Detach {
        skill_name: String,
    },
    Approve {
        approval_request_id: String,
        note: String,
    },
    Deny {
        approval_request_id: String,
        note: String,
    },
    Interrupt,
    Resume,
    CancelLatestTask {
        task_id: String,
        note: String,
    },
    RefreshSnapshot,
    SwitchSession {
        session_id: String,
    },
    NewSession,
}

pub fn is_terminal_task_state(state: Option<&str>) -> bool {
    matches!(state, Some("COMPLETED" | "FAILED" | "CANCELED"))
}

#[derive(Debug, Clone)]
pub struct ChatTab {
    session_id: Option<String>,
    initial_skills: Vec<String>,
    confirmed_skill_state: Option<crate::client::SessionSkillStateSnapshot>,
    attachable_skill_names: Option<Vec<String>>,
    state: Option<ui::InteractiveChatState>,
    focused: bool,
    pending_intent: Option<ChatIntent>,
    recent_prompt_preview: Option<String>,
    snapshot_loaded: bool,
    watch_in_flight: bool,
    last_snapshot_attempt: Option<Instant>,
    last_watch_attempt: Option<Instant>,
    session_sidebar: SessionSidebarState,
    session_list_refresh_requested: bool,
}

impl ChatTab {
    pub fn new(session_id: Option<String>) -> Self {
        Self::new_with_skills(session_id, Vec::<String>::new())
    }

    pub fn new_with_skills(session_id: Option<String>, skill_names: Vec<String>) -> Self {
        let initial_skills = crate::client::ActiveSkillSet::from_names(skill_names).to_vec();
        Self {
            session_id,
            initial_skills,
            confirmed_skill_state: None,
            attachable_skill_names: None,
            state: None,
            focused: false,
            pending_intent: None,
            recent_prompt_preview: None,
            snapshot_loaded: false,
            watch_in_flight: false,
            last_snapshot_attempt: None,
            last_watch_attempt: None,
            session_sidebar: SessionSidebarState::new(),
            session_list_refresh_requested: false,
        }
    }

    pub fn with_state(state: ui::InteractiveChatState) -> Self {
        let initial_skills = state.active_skills.to_vec();
        Self {
            session_id: Some(state.session_id.clone()),
            initial_skills,
            confirmed_skill_state: None,
            attachable_skill_names: None,
            state: Some(state),
            focused: false,
            pending_intent: None,
            recent_prompt_preview: None,
            snapshot_loaded: true,
            watch_in_flight: false,
            last_snapshot_attempt: None,
            last_watch_attempt: None,
            session_sidebar: SessionSidebarState::new(),
            session_list_refresh_requested: false,
        }
    }

    pub fn state_mut_for_test(&mut self) -> &mut ui::InteractiveChatState {
        self.state
            .as_mut()
            .expect("ChatTab test state should exist")
    }

    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    pub fn state(&self) -> Option<&ui::InteractiveChatState> {
        self.state.as_ref()
    }

    pub fn state_mut(&mut self) -> Option<&mut ui::InteractiveChatState> {
        self.state.as_mut()
    }

    pub fn active_skill_names(&self) -> Vec<String> {
        self.confirmed_skill_state
            .as_ref()
            .map(|state| {
                state
                    .active
                    .iter()
                    .map(|attachment| attachment.stable_skill_name.clone())
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn apply_session_skill_state(&mut self, state: crate::client::SessionSkillStateSnapshot) {
        if self.session_id.as_deref() == Some(state.session_id.as_str()) {
            self.confirmed_skill_state = Some(state);
        }
    }

    pub fn apply_session_skill_mutation(
        &mut self,
        mutation: crate::client::SessionSkillMutationSnapshot,
    ) -> String {
        if mutation.posture.as_str() == "revision_conflict" {
            return "Session skill state changed; refresh and retry.".to_owned();
        }
        self.apply_session_skill_state(mutation.state);
        "Session skill state refreshed.".to_owned()
    }

    pub fn session_skill_state(&self) -> Option<&crate::client::SessionSkillStateSnapshot> {
        self.confirmed_skill_state.as_ref()
    }

    pub fn recent_prompt_preview(&self) -> Option<String> {
        self.recent_prompt_preview.clone()
    }

    pub fn add_active_skill(&mut self, skill_name: &str) -> crate::client::SkillDirectiveOutcome {
        let directive = crate::client::SkillDirective {
            action: crate::client::SkillDirectiveAction::Add,
            name: Some(skill_name.to_owned()),
        };
        if let Some(state) = self.state.as_mut() {
            let outcome = state.active_skills.apply_directive(directive);
            state.refresh_skill_status();
            self.initial_skills = state.active_skills.to_vec();
            outcome
        } else {
            let mut skills = crate::client::ActiveSkillSet::from_names(self.initial_skills.clone());
            let outcome = skills.apply_directive(directive);
            self.initial_skills = skills.to_vec();
            outcome
        }
    }
    pub fn is_focused(&self) -> bool {
        self.focused
    }

    pub fn set_state(&mut self, state: ui::InteractiveChatState) {
        if self.session_id.as_deref() != Some(state.session_id.as_str()) {
            self.confirmed_skill_state = None;
        }
        self.session_id = Some(state.session_id.clone());
        self.initial_skills = state.active_skills.to_vec();
        self.state = Some(state);
        self.refresh_skill_warning();
        self.snapshot_loaded = true;
        self.last_snapshot_attempt = None;
    }

    pub fn apply_snapshot(&mut self, snapshot: &crate::client::ChatWorkflowSnapshot) {
        if self.session_id.as_deref() != Some(snapshot.session.session_id.as_str()) {
            self.confirmed_skill_state = None;
        }
        self.session_id = Some(snapshot.session.session_id.clone());
        if let Some(state) = self.state.as_mut() {
            state.apply_chat_snapshot(snapshot);
        } else {
            let mut state = ui::InteractiveChatState::for_session_with_skills(
                snapshot.session.session_id.clone(),
                self.initial_skills.clone(),
            );
            state.apply_chat_snapshot(snapshot);
            self.state = Some(state);
        }
        self.refresh_skill_warning();
        self.snapshot_loaded = true;
        self.last_snapshot_attempt = None;
    }

    pub fn take_pending_intent(&mut self) -> Option<ChatIntent> {
        self.pending_intent.take()
    }

    #[doc(hidden)]
    pub fn set_pending_intent_for_test(&mut self, intent: ChatIntent) {
        self.pending_intent = Some(intent);
    }

    pub fn snapshot_requested(&self) -> bool {
        self.focused
            && self.session_id.is_some()
            && !self.snapshot_loaded
            && self
                .last_snapshot_attempt
                .map(|attempt| attempt.elapsed() >= CHAT_RETRY_INTERVAL)
                .unwrap_or(true)
    }

    pub fn watch_requested(&self) -> bool {
        self.focused
            && self.session_id.is_some()
            && self.snapshot_loaded
            && !self.watch_in_flight
            && self
                .last_watch_attempt
                .map(|attempt| attempt.elapsed() >= CHAT_RETRY_INTERVAL)
                .unwrap_or(true)
    }

    pub fn mark_watch_in_flight(&mut self, value: bool) {
        self.watch_in_flight = value;
    }

    pub fn mark_snapshot_attempted(&mut self) {
        self.last_snapshot_attempt = Some(Instant::now());
    }

    pub fn mark_watch_attempted(&mut self) {
        self.last_watch_attempt = Some(Instant::now());
    }

    pub fn mark_watch_succeeded(&mut self) {
        self.last_watch_attempt = None;
        self.watch_in_flight = false;
    }

    pub fn apply_attachable_skill_names(&mut self, attachable_names: Vec<String>) {
        self.attachable_skill_names = Some(attachable_names);
        self.refresh_skill_warning();
    }

    pub fn apply_session_list(&mut self, items: Vec<crate::client::SessionListItemSnapshot>) {
        self.session_sidebar.apply_items(items);
        self.session_list_refresh_requested = false;
    }

    pub fn session_list_refresh_requested(&self) -> bool {
        self.session_sidebar.is_visible() && self.session_list_refresh_requested
    }

    pub fn invalidate_session_list(&mut self) {
        self.session_list_refresh_requested = true;
    }

    #[doc(hidden)]
    pub fn sidebar_visible_for_test(&self) -> bool {
        self.session_sidebar.is_visible()
    }

    #[doc(hidden)]
    pub fn set_attachable_skill_names_for_test(&mut self, names: Vec<String>) {
        self.apply_attachable_skill_names(names);
    }

    fn refresh_skill_warning(&mut self) {
        let Some(state) = self.state.as_mut() else {
            return;
        };
        let Some(attachable_names) = self.attachable_skill_names.as_ref() else {
            state.skill_warning_line = None;
            return;
        };
        let missing: Vec<String> = state
            .active_skills
            .as_slice()
            .iter()
            .filter(|name| !attachable_names.iter().any(|candidate| candidate == *name))
            .cloned()
            .collect();
        state.skill_warning_line = if missing.is_empty() {
            None
        } else {
            Some(format!("unknown skills: {}", missing.join(",")))
        };
    }
}

impl DashboardTabPanel for ChatTab {
    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }

    fn tab(&self) -> DashboardTab {
        DashboardTab::Chat
    }

    fn draw_lines(&self, _state: &DashboardState) -> Vec<String> {
        self.draw_lines_with_context(_state, DashboardRenderContext::default())
    }

    fn draw_lines_with_context(
        &self,
        _state: &DashboardState,
        context: DashboardRenderContext,
    ) -> Vec<String> {
        render_chat_tab_lines_with_context(
            self.state.as_ref(),
            self.session_id.as_deref(),
            self.focused,
            Some(&self.session_sidebar),
            context,
        )
    }

    fn handle_key(&mut self, key: KeyEvent) -> TabAction {
        self.handle_key_with_context(key, DashboardRenderContext::default())
    }

    fn handle_key_with_context(
        &mut self,
        key: KeyEvent,
        context: DashboardRenderContext,
    ) -> TabAction {
        if key.code == crossterm::event::KeyCode::Char('e')
            && key
                .modifiers
                .contains(crossterm::event::KeyModifiers::CONTROL)
        {
            self.session_sidebar.toggle();
            if self.session_sidebar.is_visible() {
                self.session_list_refresh_requested = true;
            }
            return TabAction::Status(if self.session_sidebar.is_visible() {
                "Session sidebar opened".to_owned()
            } else {
                "Session sidebar closed".to_owned()
            });
        }

        if self.session_sidebar.is_visible() {
            return match key.code {
                crossterm::event::KeyCode::Esc => {
                    self.session_sidebar.close();
                    TabAction::Status("Session sidebar closed".to_owned())
                }
                crossterm::event::KeyCode::Up => {
                    self.session_sidebar.move_selection(-1);
                    TabAction::Status("Session selection moved".to_owned())
                }
                crossterm::event::KeyCode::Down => {
                    self.session_sidebar.move_selection(1);
                    TabAction::Status("Session selection moved".to_owned())
                }
                crossterm::event::KeyCode::Char('n') => {
                    self.pending_intent = Some(ChatIntent::NewSession);
                    self.session_sidebar.close();
                    TabAction::Status("New session requested".to_owned())
                }
                crossterm::event::KeyCode::Enter => {
                    if let Some(selected) = self
                        .session_sidebar
                        .selected_session_id()
                        .map(str::to_owned)
                    {
                        let has_pending_approval = self
                            .state
                            .as_ref()
                            .and_then(|state| state.latest_approval_state.as_deref())
                            .is_some_and(|state| state == "PENDING");
                        if has_pending_approval
                            && self.session_sidebar.confirming_switch_to()
                                != Some(selected.as_str())
                        {
                            self.session_sidebar.request_confirm_switch(selected);
                            return TabAction::Status(
                                "confirm switch with pending approval: Enter confirm | Esc cancel"
                                    .to_owned(),
                            );
                        }
                        self.pending_intent = Some(ChatIntent::SwitchSession {
                            session_id: selected,
                        });
                        self.session_sidebar.close();
                        TabAction::Status("Session switch requested".to_owned())
                    } else {
                        TabAction::Status("No session selected".to_owned())
                    }
                }
                _ => TabAction::None,
            };
        }

        let Some(state) = self.state.as_mut() else {
            return TabAction::Status(
                "Chat requires --session-id before local keys are active".to_owned(),
            );
        };

        let transcript_max_scroll = dashboard_chat_transcript_max_scroll(state, context.width);
        match handle_interactive_key_event(state, key, transcript_max_scroll) {
            InteractiveKeyAction::Noop => TabAction::None,
            InteractiveKeyAction::Exit => {
                TabAction::Status("Dashboard Chat ignores Esc; use Ctrl+Q to quit".to_owned())
            }
            InteractiveKeyAction::TranscriptTop => {
                state.scroll_transcript_top();
                TabAction::Status("Chat transcript top".to_owned())
            }
            InteractiveKeyAction::TranscriptBottom => {
                state.scroll_transcript_bottom();
                TabAction::Status("Chat transcript bottom".to_owned())
            }
            InteractiveKeyAction::SubmitComposer => match state.composer.take_submit_text() {
                Some(prompt_text) => {
                    match crate::client::parse_skill_directive(&prompt_text) {
                        crate::client::SkillDirectiveParseResult::Directive(directive) => {
                            let Some(skill_name) = directive.name else {
                                return TabAction::Status("Session skill name required".to_owned());
                            };
                            self.pending_intent = Some(match directive.action {
                                crate::client::SkillDirectiveAction::Add => {
                                    ChatIntent::AttachDirect { skill_name }
                                }
                                crate::client::SkillDirectiveAction::Remove => {
                                    ChatIntent::Detach { skill_name }
                                }
                                crate::client::SkillDirectiveAction::List => {
                                    return TabAction::Status(
                                        "Session skill state shown in Skills tab".to_owned(),
                                    );
                                }
                            });
                            return TabAction::Status(
                                "Session skill mutation requested".to_owned(),
                            );
                        }
                        crate::client::SkillDirectiveParseResult::InvalidUsage(message) => {
                            state.skill_status_line = message.clone();
                            self.refresh_skill_warning();
                            return TabAction::Status(message);
                        }
                        crate::client::SkillDirectiveParseResult::NotADirective => {}
                    }
                    self.recent_prompt_preview = bounded_prompt_preview(&prompt_text);
                    state.begin_user_submit();
                    let driver =
                        crate::client::ChatSessionDriver::new("", state.session_id.clone())
                            .with_active_skills(state.active_skills.to_vec());
                    let command = driver.submit_command(prompt_text);
                    self.pending_intent = Some(ChatIntent::SubmitPrompt {
                        prompt_text: command.prompt_text,
                        skill_names: command.skill_names,
                    });
                    TabAction::Status("Chat submit requested".to_owned())
                }
                None => TabAction::Status("Chat composer is empty".to_owned()),
            },
            InteractiveKeyAction::Approve => {
                if let Some(approval_request_id) = state.latest_approval_request_id.clone() {
                    self.pending_intent = Some(ChatIntent::Approve {
                        approval_request_id,
                        note: "approved from tui dashboard".to_owned(),
                    });
                    TabAction::Status("Chat approve requested".to_owned())
                } else {
                    TabAction::Status("no pending approval".to_owned())
                }
            }
            InteractiveKeyAction::Deny => {
                if let Some(approval_request_id) = state.latest_approval_request_id.clone() {
                    self.pending_intent = Some(ChatIntent::Deny {
                        approval_request_id,
                        note: "denied from tui dashboard".to_owned(),
                    });
                    TabAction::Status("Chat deny requested".to_owned())
                } else {
                    TabAction::Status("no pending approval".to_owned())
                }
            }
            InteractiveKeyAction::Interrupt => {
                self.pending_intent = Some(ChatIntent::Interrupt);
                TabAction::Status("Chat interrupt requested".to_owned())
            }
            InteractiveKeyAction::Resume => {
                self.pending_intent = Some(ChatIntent::Resume);
                TabAction::Status("Chat resume requested".to_owned())
            }
            InteractiveKeyAction::CancelLatestTask => {
                if is_terminal_task_state(state.latest_task_state.as_deref()) {
                    TabAction::Status("latest task already terminal".to_owned())
                } else if let Some(task_id) = state.latest_task_id.clone() {
                    self.pending_intent = Some(ChatIntent::CancelLatestTask {
                        task_id,
                        note: "canceled from tui dashboard".to_owned(),
                    });
                    TabAction::Status("Chat cancel requested".to_owned())
                } else {
                    TabAction::Status("no latest task".to_owned())
                }
            }
        }
    }

    fn on_focus(&mut self) {
        self.focused = true;
        if self.state.is_none() {
            if let Some(session_id) = self.session_id.clone() {
                self.state = Some(ui::InteractiveChatState::for_session_with_skills(
                    session_id,
                    self.initial_skills.clone(),
                ));
                self.refresh_skill_warning();
            }
        }
    }

    fn on_blur(&mut self) {
        self.focused = false;
        self.watch_in_flight = false;
    }
}

pub fn render_chat_tab_lines(
    state: Option<&ui::InteractiveChatState>,
    session_id: Option<&str>,
    focused: bool,
    sidebar: Option<&SessionSidebarState>,
) -> Vec<String> {
    render_chat_tab_lines_with_context(
        state,
        session_id,
        focused,
        sidebar,
        DashboardRenderContext::default(),
    )
}

pub fn render_chat_tab_lines_with_context(
    state: Option<&ui::InteractiveChatState>,
    session_id: Option<&str>,
    focused: bool,
    sidebar: Option<&SessionSidebarState>,
    context: DashboardRenderContext,
) -> Vec<String> {
    let mut lines = vec![
        "Active: Chat".to_owned(),
        format!("watch: {}", if focused { "focused" } else { "paused" }),
    ];

    if let Some(sidebar) = sidebar.filter(|sidebar| sidebar.is_visible()) {
        lines.extend(render_session_sidebar_lines(sidebar));
    }

    let Some(state) = state else {
        lines.push(format!(
            "no session selected; launch with --session-id to enable Chat tab ({})",
            session_id.unwrap_or("session_id missing")
        ));
        lines.push("F1-F7 remain available while Chat waits for a session".to_owned());
        return lines;
    };

    lines.push(format!(
        "Header: session={} latest_sequence={}",
        redact_chat_frame_value(&state.session_id),
        state.latest_sequence_no
    ));
    lines.push(redact_chat_frame_value(&state.skill_status_line));
    if let Some(warning) = state.skill_warning_line.as_deref() {
        lines.push(format!(
            "skill warning: {}",
            redact_chat_frame_value(warning)
        ));
    }
    lines.push(format!(
        "task={} {} | approval={} {}",
        state
            .latest_task_id
            .as_deref()
            .map(redact_chat_frame_value)
            .unwrap_or_default(),
        state
            .latest_task_state
            .as_deref()
            .map(redact_chat_frame_value)
            .unwrap_or_default(),
        state
            .latest_approval_request_id
            .as_deref()
            .map(redact_chat_frame_value)
            .unwrap_or_default(),
        state
            .latest_approval_state
            .as_deref()
            .map(redact_chat_frame_value)
            .unwrap_or_default()
    ));
    lines.push("Transcript".to_owned());
    lines.extend(transcript_window(state, context.width));
    lines.push("Activity".to_owned());
    lines.extend(
        state
            .latest_tool_activity
            .iter()
            .rev()
            .take(5)
            .map(|line| redact_chat_frame_value(line))
            .collect::<Vec<_>>()
            .into_iter()
            .rev(),
    );
    lines.push("Composer".to_owned());
    for (idx, line) in state.composer.lines.iter().enumerate() {
        let prefix = if idx == 0 { "composer: " } else { "          " };
        lines.push(format!("{prefix}{}", redact_chat_frame_value(line)));
    }
    lines.push(
        "keys: Enter submit | Alt+Enter newline | Up/Down history | PageUp/PageDown/Home/End scroll | Ctrl+U clear | Ctrl+A approve | Ctrl+D deny"
            .to_owned(),
    );
    lines.push(format!(
        "status: {}",
        redact_chat_frame_value(&state.status_line)
    ));
    lines
}

fn redact_chat_frame_value(value: &str) -> String {
    super::redact_dashboard_metadata(value)
}

fn dashboard_transcript_rows(state: &ui::InteractiveChatState, width: u16) -> Vec<String> {
    let mut transcript = state
        .transcript_lines
        .iter()
        .map(|line| redact_chat_frame_value(line))
        .collect::<Vec<_>>();
    if !state.assistant_stream_text.is_empty() {
        transcript.push(format!(
            "assistant(stream): {}",
            redact_chat_frame_value(&state.assistant_stream_text)
        ));
    }
    ui::visual_rows(&transcript.join("\n"), width.max(1) as usize)
}

pub fn dashboard_chat_transcript_max_scroll(state: &ui::InteractiveChatState, width: u16) -> u16 {
    dashboard_transcript_rows(state, width)
        .len()
        .saturating_sub(CHAT_TAB_TRANSCRIPT_VISIBLE_LINES)
        .min(u16::MAX as usize) as u16
}

fn transcript_window(state: &ui::InteractiveChatState, width: u16) -> Vec<String> {
    let transcript_rows = dashboard_transcript_rows(state, width);
    if transcript_rows.is_empty() {
        return Vec::new();
    }
    let max_scroll = transcript_rows
        .len()
        .saturating_sub(CHAT_TAB_TRANSCRIPT_VISIBLE_LINES)
        .min(u16::MAX as usize) as u16;
    let start = state.current_transcript_scroll(max_scroll) as usize;
    transcript_rows
        .into_iter()
        .skip(start)
        .take(CHAT_TAB_TRANSCRIPT_VISIBLE_LINES)
        .collect()
}
