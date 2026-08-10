use serde::Serialize;
use serde_json::Value;

pub type CommandResult = Result<CommandOutcome, crate::output::CliError>;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CommandPayload {
    pub data: Value,
    #[serde(skip)]
    pub human: String,
    #[serde(skip)]
    pub plain: String,
}

impl CommandPayload {
    pub fn text(data: Value, rendered: String) -> Self {
        Self {
            data,
            human: rendered.clone(),
            plain: rendered,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionKind {
    Success,
    Duplicate,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CommandEvent {
    pub event_type: &'static str,
    pub session_id: Option<String>,
    pub data: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CommandOutcome {
    pub completion: CompletionKind,
    pub payload: CommandPayload,
    pub events: Vec<CommandEvent>,
}

impl CommandOutcome {
    pub fn success(payload: CommandPayload) -> Self {
        Self {
            completion: CompletionKind::Success,
            payload,
            events: Vec::new(),
        }
    }

    pub fn duplicate(payload: CommandPayload) -> Self {
        Self {
            completion: CompletionKind::Duplicate,
            payload,
            events: Vec::new(),
        }
    }

    pub fn with_events(mut self, events: Vec<CommandEvent>) -> Self {
        self.events = events;
        self
    }

    pub const fn exit_code(&self) -> u8 {
        0
    }
}
