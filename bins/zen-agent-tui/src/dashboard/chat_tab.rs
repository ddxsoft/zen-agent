use super::{DashboardState, DashboardTab, DashboardTabPanel, TabAction};
use crate::{handle_interactive_key_event, ui, InteractiveKeyAction};
use crossterm::event::KeyEvent;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatIntent {
    SubmitPrompt {
        prompt_text: String,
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
}

pub fn is_terminal_task_state(state: Option<&str>) -> bool {
    matches!(state, Some("COMPLETED" | "FAILED" | "CANCELED"))
}

#[derive(Debug, Clone)]
pub struct ChatTab {
    session_id: Option<String>,
    state: Option<ui::InteractiveChatState>,
    focused: bool,
    pending_intent: Option<ChatIntent>,
    snapshot_loaded: bool,
    watch_in_flight: bool,
}

impl ChatTab {
    pub fn new(session_id: Option<String>) -> Self {
        Self {
            session_id,
            state: None,
            focused: false,
            pending_intent: None,
            snapshot_loaded: false,
            watch_in_flight: false,
        }
    }

    pub fn with_state(state: ui::InteractiveChatState) -> Self {
        Self {
            session_id: Some(state.session_id.clone()),
            state: Some(state),
            focused: false,
            pending_intent: None,
            snapshot_loaded: true,
            watch_in_flight: false,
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

    pub fn set_state(&mut self, state: ui::InteractiveChatState) {
        self.session_id = Some(state.session_id.clone());
        self.state = Some(state);
        self.snapshot_loaded = true;
    }

    pub fn take_pending_intent(&mut self) -> Option<ChatIntent> {
        self.pending_intent.take()
    }

    #[doc(hidden)]
    pub fn set_pending_intent_for_test(&mut self, intent: ChatIntent) {
        self.pending_intent = Some(intent);
    }

    pub fn snapshot_requested(&self) -> bool {
        self.focused && self.session_id.is_some() && !self.snapshot_loaded
    }

    pub fn watch_requested(&self) -> bool {
        self.focused && self.session_id.is_some() && self.snapshot_loaded && !self.watch_in_flight
    }

    pub fn mark_watch_in_flight(&mut self, value: bool) {
        self.watch_in_flight = value;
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
        render_chat_tab_lines(
            self.state.as_ref(),
            self.session_id.as_deref(),
            self.focused,
        )
    }

    fn handle_key(&mut self, key: KeyEvent) -> TabAction {
        let Some(state) = self.state.as_mut() else {
            return TabAction::Status(
                "Chat requires --session-id before local keys are active".to_owned(),
            );
        };

        match handle_interactive_key_event(state, key) {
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
            InteractiveKeyAction::SubmitComposer => {
                if state.composer_text.is_empty() {
                    return TabAction::Status("Chat composer is empty".to_owned());
                }
                let prompt_text = std::mem::take(&mut state.composer_text);
                self.pending_intent = Some(ChatIntent::SubmitPrompt { prompt_text });
                TabAction::Status("Chat submit requested".to_owned())
            }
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
                self.state = Some(ui::InteractiveChatState::for_session(session_id));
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
) -> Vec<String> {
    let mut lines = vec![
        "Active: Chat".to_owned(),
        format!("watch: {}", if focused { "focused" } else { "paused" }),
    ];

    let Some(state) = state else {
        lines.push(format!(
            "no session selected; launch with --session-id to enable Chat tab ({})",
            session_id.unwrap_or("session_id missing")
        ));
        lines.push("F1-F6 remain available while Chat waits for a session".to_owned());
        return lines;
    };

    lines.push(format!(
        "Header: session={} latest_sequence={}",
        redact_chat_frame_value(&state.session_id),
        state.latest_sequence_no
    ));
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
    lines.extend(
        state
            .transcript_lines
            .iter()
            .rev()
            .take(12)
            .map(|line| redact_chat_frame_value(line))
            .collect::<Vec<_>>()
            .into_iter()
            .rev(),
    );
    if !state.assistant_stream_text.is_empty() {
        lines.push(format!(
            "assistant(stream): {}",
            redact_chat_frame_value(&state.assistant_stream_text)
        ));
    }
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
    lines.push(format!(
        "composer: {}",
        redact_chat_frame_value(&state.composer_text)
    ));
    lines.push(format!(
        "status: {}",
        redact_chat_frame_value(&state.status_line)
    ));
    lines
}

fn redact_chat_frame_value(value: &str) -> String {
    super::redact_dashboard_metadata(value)
}
