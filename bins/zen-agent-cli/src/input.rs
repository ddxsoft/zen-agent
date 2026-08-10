//! Process input captured once at the CLI root.

use std::io::{IsTerminal, Read};

use crate::args::{Cli, Command};
use crate::launch::TerminalFacts;
use crate::output::CliError;

const MAX_PIPED_STDIN_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvocationInput {
    pub terminal: TerminalFacts,
    pub piped_stdin: Option<String>,
}

impl InvocationInput {
    pub fn capture(cli: &crate::args::Cli) -> Result<Self, CliError> {
        let mut terminal = TerminalFacts {
            stdin_is_terminal: std::io::stdin().is_terminal(),
            stdout_is_terminal: std::io::stdout().is_terminal(),
            stdin_has_consumable_input: false,
        };
        let piped_stdin = if should_capture_piped_stdin(cli, terminal) {
            let mut bytes = Vec::new();
            std::io::stdin()
                .lock()
                .take(MAX_PIPED_STDIN_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(|error| {
                    CliError::protocol(
                        "STDIN_READ_FAILED",
                        format!("failed to read standard input: {error}"),
                    )
                })?;
            if bytes.len() as u64 > MAX_PIPED_STDIN_BYTES {
                return Err(CliError::usage(
                    "STDIN_TOO_LARGE",
                    "stdin exceeds the 16 MiB CLI input limit",
                ));
            }
            if bytes.is_empty() {
                None
            } else {
                Some(String::from_utf8(bytes).map_err(|_| {
                    CliError::usage("STDIN_NOT_UTF8", "standard input must be valid UTF-8")
                })?)
            }
        } else {
            None
        };
        terminal.stdin_has_consumable_input = piped_stdin.is_some();
        Ok(Self {
            terminal,
            piped_stdin,
        })
    }

    pub const fn for_test(terminal: TerminalFacts, piped_stdin: Option<String>) -> Self {
        let mut terminal = terminal;
        terminal.stdin_has_consumable_input = match &piped_stdin {
            Some(payload) => !payload.is_empty(),
            None => false,
        };
        Self {
            terminal,
            piped_stdin,
        }
    }
}

#[doc(hidden)]
pub fn should_capture_piped_stdin(cli: &Cli, terminal: TerminalFacts) -> bool {
    matches!(
        cli.command.as_ref(),
        Some(Command::Ask(args))
            if args.explicit_message().is_none() && !terminal.stdin_is_terminal
    )
}
