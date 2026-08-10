#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefaultUiPolicy {
    Legacy,
    Next,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExplicitUi {
    Legacy,
}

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
    LegacyTui,
    NextTui,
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
    pub explicit_ui: Option<ExplicitUi>,
    pub message_is_explicit: bool,
    pub stdin_is_terminal: bool,
    pub stdout_is_terminal: bool,
    pub stdin_has_consumable_input: bool,
}

impl LaunchFacts {
    pub const fn root(terminal: TerminalFacts) -> Self {
        Self::from_terminal(LaunchIntent::Root, None, terminal)
    }

    pub const fn chat_legacy(terminal: TerminalFacts) -> Self {
        Self::from_terminal(
            LaunchIntent::ChatInteractive,
            Some(ExplicitUi::Legacy),
            terminal,
        )
    }

    pub const fn non_tty() -> Self {
        Self::from_terminal(LaunchIntent::Other, None, TerminalFacts::non_terminal())
    }

    pub const fn from_terminal(
        intent: LaunchIntent,
        explicit_ui: Option<ExplicitUi>,
        terminal: TerminalFacts,
    ) -> Self {
        Self::from_terminal_with_message(intent, explicit_ui, terminal, false)
    }

    pub const fn from_terminal_with_message(
        intent: LaunchIntent,
        explicit_ui: Option<ExplicitUi>,
        terminal: TerminalFacts,
        message_is_explicit: bool,
    ) -> Self {
        Self {
            intent,
            explicit_ui,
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

    pub const fn invalid_ui_combination() -> Self {
        Self {
            code: "INVALID_UI_COMBINATION",
            message: "--ui legacy is not valid for this command mode",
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

pub fn resolve_launch(
    facts: LaunchFacts,
    policy: DefaultUiPolicy,
) -> Result<LaunchTarget, UsageError> {
    if facts.explicit_ui == Some(ExplicitUi::Legacy) {
        return match facts.intent {
            LaunchIntent::Root | LaunchIntent::ChatInteractive
                if facts.stdin_is_terminal && facts.stdout_is_terminal =>
            {
                Ok(LaunchTarget::LegacyTui)
            }
            LaunchIntent::Root | LaunchIntent::ChatInteractive => {
                Err(UsageError::terminal_required())
            }
            _ => Err(UsageError::invalid_ui_combination()),
        };
    }
    match facts.intent {
        LaunchIntent::Root | LaunchIntent::ChatInteractive
            if facts.stdin_is_terminal && facts.stdout_is_terminal =>
        {
            Ok(match policy {
                DefaultUiPolicy::Legacy => LaunchTarget::LegacyTui,
                DefaultUiPolicy::Next => LaunchTarget::NextTui,
            })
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
