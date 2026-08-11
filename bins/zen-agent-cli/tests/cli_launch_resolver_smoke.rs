use zen_agent_cli::launch::{
    resolve_launch, LaunchFacts, LaunchIntent, LaunchTarget, TerminalFacts,
};

#[test]
fn root_and_interactive_chat_resolve_to_the_single_tui_target() {
    assert_eq!(
        resolve_launch(LaunchFacts::root(TerminalFacts::both_terminal())),
        Ok(LaunchTarget::Tui)
    );
    assert_eq!(
        resolve_launch(LaunchFacts::from_terminal(
            LaunchIntent::ChatInteractive,
            TerminalFacts::both_terminal(),
        )),
        Ok(LaunchTarget::Tui)
    );
}

#[test]
fn input_driven_modes_require_their_declared_input_shape() {
    let piped = TerminalFacts {
        stdin_is_terminal: false,
        stdout_is_terminal: false,
        stdin_has_consumable_input: true,
    };
    let empty_pipe = TerminalFacts::non_terminal();

    assert_eq!(
        resolve_launch(LaunchFacts::from_terminal(LaunchIntent::Ask, piped)),
        Ok(LaunchTarget::OneShot)
    );
    assert_eq!(
        resolve_launch(LaunchFacts::from_terminal(LaunchIntent::EachLine, piped)),
        Ok(LaunchTarget::Batch)
    );
    assert_eq!(
        resolve_launch(LaunchFacts::from_terminal_with_message(
            LaunchIntent::Ask,
            empty_pipe,
            true,
        )),
        Ok(LaunchTarget::OneShot)
    );
    assert_eq!(
        resolve_launch(LaunchFacts::from_terminal(LaunchIntent::Ask, empty_pipe))
            .unwrap_err()
            .code,
        "INPUT_REQUIRED"
    );
    assert_eq!(
        resolve_launch(LaunchFacts::from_terminal(
            LaunchIntent::EachLine,
            empty_pipe,
        ))
        .unwrap_err()
        .code,
        "EACH_LINE_REQUIRES_PIPE"
    );
}

#[test]
fn root_and_interactive_chat_require_both_terminals() {
    for intent in [LaunchIntent::Root, LaunchIntent::ChatInteractive] {
        for terminal in [
            TerminalFacts {
                stdin_is_terminal: true,
                stdout_is_terminal: false,
                stdin_has_consumable_input: false,
            },
            TerminalFacts::non_terminal(),
        ] {
            assert_eq!(
                resolve_launch(LaunchFacts::from_terminal(intent, terminal))
                    .unwrap_err()
                    .code,
                "TERMINAL_REQUIRED"
            );
        }
    }
}

#[test]
fn other_commands_preserve_their_existing_targets() {
    assert_eq!(
        resolve_launch(LaunchFacts::from_terminal_with_message(
            LaunchIntent::ChatMessage,
            TerminalFacts::non_terminal(),
            true,
        )),
        Ok(LaunchTarget::OneShot)
    );
    assert_eq!(
        resolve_launch(LaunchFacts::from_terminal(
            LaunchIntent::Other,
            TerminalFacts::non_terminal(),
        )),
        Ok(LaunchTarget::Dispatch)
    );
}

#[test]
fn plain_repl_requires_terminal_stdin_but_allows_redirected_stdout() {
    for stdout_is_terminal in [true, false] {
        let terminal = TerminalFacts {
            stdin_is_terminal: true,
            stdout_is_terminal,
            stdin_has_consumable_input: false,
        };
        assert_eq!(
            resolve_launch(LaunchFacts::from_terminal(
                LaunchIntent::ChatPlain,
                terminal,
            )),
            Ok(LaunchTarget::PlainRepl)
        );
    }
    assert_eq!(
        resolve_launch(LaunchFacts::from_terminal(
            LaunchIntent::ChatPlain,
            TerminalFacts::non_terminal(),
        ))
        .unwrap_err()
        .code,
        "TERMINAL_REQUIRED"
    );
}
