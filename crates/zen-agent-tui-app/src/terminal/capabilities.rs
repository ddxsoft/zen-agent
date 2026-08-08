use std::env;
use std::io::{self, IsTerminal};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BorderSet {
    Unicode,
    Ascii,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityInputs {
    pub stdout_is_terminal: bool,
    pub term: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalCapabilities {
    pub stdout_is_terminal: bool,
    pub unicode: bool,
    pub border_set: BorderSet,
}

pub fn detect_terminal_capabilities() -> TerminalCapabilities {
    detect_terminal_capabilities_from(CapabilityInputs {
        stdout_is_terminal: io::stdout().is_terminal(),
        term: env::var("TERM").ok(),
    })
}

pub fn detect_terminal_capabilities_from(inputs: CapabilityInputs) -> TerminalCapabilities {
    let terminal_is_dumb = inputs
        .term
        .as_deref()
        .is_some_and(|term| term.eq_ignore_ascii_case("dumb"));
    let unicode = inputs.stdout_is_terminal && !terminal_is_dumb;
    TerminalCapabilities {
        stdout_is_terminal: inputs.stdout_is_terminal,
        unicode,
        border_set: if unicode {
            BorderSet::Unicode
        } else {
            BorderSet::Ascii
        },
    }
}
