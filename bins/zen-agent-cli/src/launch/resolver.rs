#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchIntent {
    Root,
    ChatInteractive,
    ChatMessage,
    ChatPlain,
    Ask,
    EachLine,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchTarget {
    Tui,
    PlainRepl,
    OneShot,
    Batch,
    Dispatch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalFacts {
    pub stdin_is_terminal: bool,
    pub stdout_is_terminal: bool,
    pub stdin_has_consumable_input: bool,
}

impl TerminalFacts {
    pub const fn both_terminal() -> Self {
        Self {
            stdin_is_terminal: true,
            stdout_is_terminal: true,
            stdin_has_consumable_input: false,
        }
    }

    pub const fn non_terminal() -> Self {
        Self {
            stdin_is_terminal: false,
            stdout_is_terminal: false,
            stdin_has_consumable_input: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LaunchFacts {
    pub intent: LaunchIntent,
    pub message_is_explicit: bool,
    pub stdin_is_terminal: bool,
    pub stdout_is_terminal: bool,
    pub stdin_has_consumable_input: bool,
}

impl LaunchFacts {
    pub const fn root(terminal: TerminalFacts) -> Self {
        Self::from_terminal(LaunchIntent::Root, terminal)
    }

    pub const fn non_tty() -> Self {
        Self::from_terminal(LaunchIntent::Other, TerminalFacts::non_terminal())
    }

    pub const fn from_terminal(intent: LaunchIntent, terminal: TerminalFacts) -> Self {
        Self::from_terminal_with_message(intent, terminal, false)
    }

    pub const fn from_terminal_with_message(
        intent: LaunchIntent,
        terminal: TerminalFacts,
        message_is_explicit: bool,
    ) -> Self {
        Self {
            intent,
            message_is_explicit,
            stdin_is_terminal: terminal.stdin_is_terminal,
            stdout_is_terminal: terminal.stdout_is_terminal,
            stdin_has_consumable_input: terminal.stdin_has_consumable_input,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsageError {
    pub code: &'static str,
    pub message: &'static str,
}

impl UsageError {
    pub const fn terminal_required() -> Self {
        Self {
            code: "TERMINAL_REQUIRED",
            message: "interactive launch requires terminal stdin and stdout",
        }
    }

    pub const fn input_required() -> Self {
        Self {
            code: "INPUT_REQUIRED",
            message: "ask requires --message or non-empty piped stdin",
        }
    }

    pub const fn each_line_requires_pipe() -> Self {
        Self {
            code: "EACH_LINE_REQUIRES_PIPE",
            message: "--each-line requires piped stdin",
        }
    }

    pub const fn exit_code(self) -> u8 {
        2
    }

    pub fn into_cli_error(self) -> crate::output::CliError {
        crate::output::CliError::usage(self.code, self.message)
    }
}

pub fn resolve_launch(facts: LaunchFacts) -> Result<LaunchTarget, UsageError> {
    match facts.intent {
        LaunchIntent::Root | LaunchIntent::ChatInteractive
            if facts.stdin_is_terminal && facts.stdout_is_terminal =>
        {
            Ok(LaunchTarget::Tui)
        }
        LaunchIntent::ChatMessage => Ok(LaunchTarget::OneShot),
        LaunchIntent::Ask if facts.message_is_explicit || facts.stdin_has_consumable_input => {
            Ok(LaunchTarget::OneShot)
        }
        LaunchIntent::Ask => Err(UsageError::input_required()),
        LaunchIntent::EachLine if facts.stdin_has_consumable_input => Ok(LaunchTarget::Batch),
        LaunchIntent::EachLine => Err(UsageError::each_line_requires_pipe()),
        LaunchIntent::ChatPlain if facts.stdin_is_terminal => Ok(LaunchTarget::PlainRepl),
        LaunchIntent::ChatPlain => Err(UsageError::terminal_required()),
        LaunchIntent::Other => Ok(LaunchTarget::Dispatch),
        LaunchIntent::Root | LaunchIntent::ChatInteractive => Err(UsageError::terminal_required()),
    }
}
