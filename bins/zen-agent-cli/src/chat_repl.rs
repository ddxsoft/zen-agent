use std::io::{self, IsTerminal};

use clap::ValueEnum;
use zen_agent_client::chat_session::ChatEventMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ChatEventModeArg {
    Stream,
    Poll,
}

impl Default for ChatEventModeArg {
    fn default() -> Self {
        Self::Stream
    }
}

impl From<ChatEventModeArg> for ChatEventMode {
    fn from(value: ChatEventModeArg) -> Self {
        match value {
            ChatEventModeArg::Stream => ChatEventMode::Stream,
            ChatEventModeArg::Poll => ChatEventMode::Poll,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChatCommandArgs {
    pub session_id: Option<String>,
    pub skill_names: Vec<String>,
    pub event_mode: ChatEventModeArg,
    pub message: Option<String>,
    pub positional_message: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChatTerminalState {
    pub stdin_is_terminal: bool,
    pub stdout_is_terminal: bool,
}

impl ChatTerminalState {
    pub fn detect() -> Self {
        Self {
            stdin_is_terminal: io::stdin().is_terminal(),
            stdout_is_terminal: io::stdout().is_terminal(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChatIoMode {
    Repl,
    OneShot(String),
    StdinLine,
    FallbackError,
}

pub fn resolve_chat_io_mode(args: &ChatCommandArgs, terminal: ChatTerminalState) -> ChatIoMode {
    if let Some(message) = args.message.as_deref().filter(|value| !value.trim().is_empty()) {
        return ChatIoMode::OneShot(message.to_string());
    }

    if let Some(message) = args
        .positional_message
        .as_deref()
        .filter(|value| !value.trim().is_empty())
    {
        return ChatIoMode::OneShot(message.to_string());
    }

    if terminal.stdin_is_terminal && terminal.stdout_is_terminal {
        return ChatIoMode::Repl;
    }

    if !terminal.stdin_is_terminal {
        return ChatIoMode::StdinLine;
    }

    ChatIoMode::FallbackError
}

pub async fn run_chat_command(endpoint: String, args: ChatCommandArgs) -> anyhow::Result<()> {
    let _ = (endpoint, args);
    Ok(())
}
